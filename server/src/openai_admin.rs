//! Server-only OpenAI project key management. Never send an employee secret to
//! the management API, including as a search parameter.
use std::{collections::HashSet, sync::Arc, time::Duration};

use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::{error, ApiError, ApiResult};

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 100;
const MAX_PAGE_BYTES: usize = 1024 * 1024;
const MAX_KEY_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub(crate) struct ProjectClient {
    http: Client,
    project: String,
    secret: Arc<Zeroizing<String>>,
    #[cfg(test)]
    test_port: Option<u16>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RemoteKey {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) limit_cents: Option<i64>,
    pub(crate) enforcing: bool,
    pub(crate) active: bool,
    pub(crate) expires_at: Option<i64>,
}

// Deliberately omit owner contact information and other unnecessary metadata.
#[derive(Deserialize)]
struct Page {
    object: String,
    data: Vec<WireKey>,
    first_id: Option<String>,
    last_id: Option<String>,
    has_more: bool,
}

#[derive(Deserialize)]
struct WireKey {
    object: String,
    id: String,
    name: String,
    redacted_value: String,
    status: String,
    owner_project_access: String,
    deleted_at: Option<i64>,
    expires_at: Option<i64>,
    spend_limit: Option<SpendLimit>,
}

#[derive(Deserialize)]
struct SpendLimit {
    threshold_amount: i64,
    currency: String,
    interval: String,
    enforcement: Enforcement,
}

#[derive(Deserialize)]
struct Enforcement {
    status: String,
}

fn invalid_response() -> ApiError {
    error(502, "无法核对 OpenAI 项目密钥信息，请在平台检查")
}

fn unknown_update() -> ApiError {
    error(502, "OpenAI 密钥更新状态未知，请先在平台核对，勿重复提交")
}

fn token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn valid_id(id: &str, prefix: &str) -> bool {
    id.len() <= 128
        && id.strip_prefix(prefix).is_some_and(|part| {
            !part.is_empty()
                && !part.starts_with("sk-")
                && !part.contains("sk-admin-")
                && part.bytes().all(token_char)
        })
}

fn valid_secret(key: &str, prefix: &str) -> bool {
    (16..=2048).contains(&key.len())
        && key.starts_with(prefix)
        && key.bytes().all(|b| token_char(b) || b == b'.')
}

fn validate_member(member: &str) -> ApiResult<()> {
    if !valid_secret(member, "sk-") || member.starts_with("sk-admin-") {
        return Err(error(400, "需要有效的 OpenAI 项目密钥"));
    }
    Ok(())
}

fn masked_match(mask: &str, member: &str) -> ApiResult<bool> {
    let (prefix, suffix) = mask
        .split_once("...")
        .or_else(|| mask.split_once('…'))
        .ok_or_else(invalid_response)?;
    // Reject missing, repeated and mixed separators, and masks with too few
    // visible characters. An unrecognised row could hide a second match.
    if !prefix.starts_with("sk-")
        || (prefix.len() < 6 && !(prefix == "sk-" && suffix.len() >= 4))
        || suffix.len() < 3
        || prefix.len() + suffix.len() >= 2048
        || !prefix.bytes().all(token_char)
        || !suffix.bytes().all(token_char)
    {
        return Err(invalid_response());
    }
    Ok(member.len() > prefix.len() + suffix.len()
        && member.starts_with(prefix)
        && member.ends_with(suffix))
}

fn safe_name(name: String) -> String {
    // The caller checks exact names. Never trim or rewrite a name into an
    // employee identifier, even when hiding potential credentials.
    let lower = name.to_ascii_lowercase();
    let account = lower.strip_prefix("gpt-api-").unwrap_or(&lower);
    if name.len() > 256 || account.starts_with("sk-") || account.starts_with("mock-")
        || lower.contains("sk-admin-") || lower.contains("sk-proj-")
        || lower.contains("bearer ") || name.chars().any(|c| c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        "已隐藏密钥名称".to_owned()
    } else {
        name
    }
}

impl WireKey {
    fn checked(self, member: &str) -> ApiResult<Option<RemoteKey>> {
        if self.object != "organization.project.api_key"
            || !valid_id(&self.id, "key_")
            || !matches!(self.status.as_str(), "active" | "inactive")
            || !matches!(self.owner_project_access.as_str(), "active" | "inactive")
            || self.expires_at.is_some_and(|t| t < 0)
            || self.deleted_at.is_some_and(|t| t < 0)
        {
            return Err(invalid_response());
        }
        if !masked_match(&self.redacted_value, member)? {
            return Ok(None);
        }
        let (limit_cents, enforcing) = match self.spend_limit {
            None => (None, false),
            Some(limit)
                if limit.currency == "USD"
                    && limit.interval == "month"
                    && limit.threshold_amount > 0 =>
            {
                let enforcing = match limit.enforcement.status.as_str() {
                    "enforcing" => true,
                    "inactive" => false,
                    _ => return Err(invalid_response()),
                };
                (Some(limit.threshold_amount), enforcing)
            }
            _ => return Err(invalid_response()),
        };
        let active = self.status == "active"
            && self.owner_project_access == "active"
            && self.deleted_at.is_none()
            && self
                .expires_at
                .is_none_or(|t| t > chrono::Utc::now().timestamp());
        Ok(Some(RemoteKey {
            id: self.id,
            name: safe_name(self.name),
            limit_cents,
            enforcing,
            active,
            expires_at: self.expires_at,
        }))
    }
}

impl ProjectClient {
    pub(crate) fn new(project: String, secret: Zeroizing<String>) -> anyhow::Result<Self> {
        anyhow::ensure!(valid_id(&project, "proj_"), "OpenAI 项目 ID 格式无效");
        anyhow::ensure!(
            valid_secret(&secret, "sk-admin-"),
            "OpenAI 管理密钥格式无效"
        );
        let http = Client::builder()
            .https_only(!cfg!(test))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| anyhow::anyhow!("无法初始化 OpenAI 管理客户端"))?;
        Ok(Self {
            http,
            project,
            secret: Arc::new(secret),
            #[cfg(test)]
            test_port: None,
        })
    }

    fn collection(&self) -> ApiResult<String> {
        #[cfg(not(test))]
        let host = "https://api.openai.com";
        #[cfg(test)]
        let host = format!(
            "http://127.0.0.1:{}",
            self.test_port
                .ok_or_else(|| error(503, "测试只允许使用本机模拟服务"))?
        );
        Ok(format!(
            "{host}/v1/organization/projects/{}/api_keys",
            self.project
        ))
    }

    async fn send<T: DeserializeOwned>(&self, request: RequestBuilder, max: usize) -> ApiResult<T> {
        let mut response = request
            .bearer_auth(self.secret.as_str())
            .send()
            .await
            .map_err(|_| error(502, "无法连接 OpenAI 项目管理服务"))?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(error(502, "请检查 OpenAI 管理密钥与项目密钥管理权限"))
            }
            StatusCode::NOT_FOUND => return Err(error(404, "OpenAI 项目或密钥不存在，或无权查看")),
            StatusCode::TOO_MANY_REQUESTS => {
                return Err(error(429, "OpenAI 管理接口访问频率受限，请稍后核对"))
            }
            _ => return Err(invalid_response()),
        }
        if response.content_length().is_some_and(|n| n > max as u64) {
            return Err(invalid_response());
        }
        let mut data = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| invalid_response())? {
            if chunk.len() > max - data.len() {
                return Err(invalid_response());
            }
            data.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&data).map_err(|_| invalid_response())
    }

    pub(crate) async fn lookup(&self, member_key: &str) -> ApiResult<RemoteKey> {
        validate_member(member_key)?;
        tokio::time::timeout(Duration::from_secs(30), self.find(member_key))
            .await
            .map_err(|_| error(504, "核对 OpenAI 项目密钥超时"))?
    }

    async fn find(&self, member: &str) -> ApiResult<RemoteKey> {
        let collection = self.collection()?;
        let mut seen = HashSet::new();
        let mut after = None::<String>;
        let mut matched = None;
        for _ in 0..MAX_PAGES {
            let mut request = self
                .http
                .get(&collection)
                .query(&[("status", "all"), ("owner_project_access", "any")])
                .query(&[("limit", PAGE_SIZE)]);
            if let Some(cursor) = &after {
                request = request.query(&[("after", cursor)]);
            }
            let page: Page = self.send(request, MAX_PAGE_BYTES).await?;
            if page.object != "list"
                || page.data.len() > PAGE_SIZE
                || (page.data.is_empty() && (page.has_more || after.is_some()))
                || page
                    .first_id
                    .as_ref()
                    .is_some_and(|id| page.data.first().map(|k| &k.id) != Some(id))
                || page
                    .last_id
                    .as_ref()
                    .is_some_and(|id| page.data.last().map(|k| &k.id) != Some(id))
            {
                return Err(invalid_response());
            }
            for item in page.data {
                if !seen.insert(item.id.clone()) {
                    return Err(invalid_response());
                }
                if let Some(key) = item.checked(member)? {
                    if matched.replace(key).is_some() {
                        return Err(error(409, "多个 OpenAI 密钥的脱敏信息相同，无法唯一确认"));
                    }
                }
            }
            if !page.has_more {
                let found = matched.ok_or_else(|| error(404, "项目中没有匹配的 OpenAI 密钥"))?;
                let request = self
                    .http
                    .get(format!("{collection}/{}", found.id))
                    .query(&[("include_disabled", true)]);
                let detail: WireKey = self.send(request, MAX_KEY_BYTES).await?;
                if detail.checked(member)?.as_ref() != Some(&found) {
                    return Err(error(409, "OpenAI 项目密钥信息已变更，请重新核对"));
                }
                return Ok(found);
            }
            after = Some(page.last_id.ok_or_else(invalid_response)?);
        }
        Err(error(502, "OpenAI 项目密钥分页超出核对范围"))
    }

    /// The caller supplies the result of a fresh lookup for this same member
    /// and checks its exact employee name before authorizing the write.
    pub(crate) async fn update(
        &self,
        current: &RemoteKey,
        member_key: &str,
        body: &Value,
    ) -> ApiResult<RemoteKey> {
        validate_member(member_key)?;
        if !valid_id(&current.id, "key_")
            || !current.active
            || current
                .expires_at
                .is_some_and(|t| t <= chrono::Utc::now().timestamp())
        {
            return Err(error(409, "无法修改失效或未经确认的 OpenAI 项目密钥"));
        }
        let limit = expected_limit(current, body)?;
        let request = self
            .http
            .post(format!("{}/{}", self.collection()?, current.id))
            .json(body);
        // No retries, including for interrupted writes. The API does not echo
        // scopes; only verify fields that the response actually exposes.
        let updated: WireKey = self
            .send(request, MAX_KEY_BYTES)
            .await
            .map_err(|_| unknown_update())?;
        let key = updated
            .checked(member_key)
            .map_err(|_| unknown_update())?
            .ok_or_else(unknown_update)?;
        if key.id != current.id
            || key.name != current.name
            || !key.active
            || key.limit_cents != limit
            || key.expires_at != current.expires_at
        {
            return Err(unknown_update());
        }
        Ok(key)
    }
}

fn expected_limit(current: &RemoteKey, body: &Value) -> ApiResult<Option<i64>> {
    let invalid = || error(400, "OpenAI 项目密钥更新参数无效");
    let fields = body.as_object().ok_or_else(invalid)?;
    if fields.is_empty()
        || fields
            .keys()
            .any(|k| !matches!(k.as_str(), "scopes" | "spend_limit"))
    {
        return Err(invalid());
    }
    if let Some(value) = fields.get("scopes") {
        // [] would remove all restrictions. Only accept the app's named presets.
        let scopes = value.as_array().ok_or_else(invalid)?;
        match scopes.as_slice() {
            [s] if s == "api.responses.write" || s == "api.all.read" => {}
            [s, m] if s == "api.responses.write" && m == "api.model.request" => {}
            _ => return Err(invalid()),
        }
    }
    match fields.get("spend_limit") {
        None => Ok(current.limit_cents),
        Some(Value::Null) => Ok(None),
        Some(Value::Object(o))
            if o.keys()
                .all(|k| matches!(k.as_str(), "threshold_amount" | "currency" | "interval"))
                && o.get("currency").is_none_or(|v| v == "USD")
                && o.get("interval").is_none_or(|v| v == "month") =>
        {
            o.get("threshold_amount")
                .and_then(Value::as_i64)
                .filter(|n| (1..=100_000_000).contains(n))
                .map(Some)
                .ok_or_else(invalid)
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::to_bytes,
        extract::{Request, State},
        http::header,
        response::{IntoResponse, Response},
        Json, Router,
    };
    use serde_json::json;
    use std::{collections::VecDeque, sync::Mutex};

    // Test-only literals with no provider credentials. All HTTP traffic is
    // constrained by collection() to an ephemeral loopback listener.
    const ADMIN: &str = "sk-admin-local-test-only";
    const MEMBER: &str = "sk-abc-local-employee-1234";
    const BASE: &str = "/v1/organization/projects/proj_test/api_keys";
    const MASK: &str = "sk-abc...1234";

    #[derive(Default)]
    struct Mock {
        replies: VecDeque<Response>,
        calls: Vec<(String, Value)>,
    }
    type Server = Arc<Mutex<Mock>>;

    async fn reply(State(server): State<Server>, req: Request) -> Response {
        let valid_auth = req
            .headers()
            .get(header::AUTHORIZATION)
            .is_some_and(|h| h.as_bytes() == format!("Bearer {ADMIN}").as_bytes());
        let call = format!("{} {}", req.method(), req.uri());
        let body = to_bytes(req.into_body(), 8192).await.unwrap();
        let value = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        };
        let mut mock = server.lock().unwrap();
        assert!(valid_auth);
        for secret in [ADMIN, MEMBER] {
            assert!(!call.contains(secret) && !value.to_string().contains(secret));
        }
        mock.calls.push((call, value));
        mock.replies
            .pop_front()
            .unwrap_or_else(|| StatusCode::BAD_GATEWAY.into_response())
    }

    fn client() -> ProjectClient {
        ProjectClient::new("proj_test".into(), Zeroizing::new(ADMIN.to_owned())).unwrap()
    }

    async fn mock(replies: Vec<Response>) -> (ProjectClient, Server) {
        let server = Arc::new(Mutex::new(Mock {
            replies: replies.into(),
            ..Mock::default()
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = client();
        client.test_port = Some(listener.local_addr().unwrap().port());
        let app = Router::new().fallback(reply).with_state(server.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (client, server)
    }

    fn key(id: &str, mask: &str) -> Value {
        json!({
            "object": "organization.project.api_key", "name": "GPT-API-小白", "id": id,
            "redacted_value": mask, "status": "active", "owner_project_access": "active",
            "deleted_at": null, "expires_at": null,
            "owner": {"type": "user", "user": {"email": "hidden@example.invalid"}}
        })
    }

    fn page(key: &Value, more: bool) -> Value {
        json!({"object":"list", "data":[key], "has_more":more, "first_id":key["id"], "last_id":key["id"]})
    }

    fn ok(value: Value) -> Response {
        Json(value).into_response()
    }

    fn remote(value: Value) -> RemoteKey {
        serde_json::from_value::<WireKey>(value)
            .unwrap()
            .checked(MEMBER)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn accepts_only_safe_identifiers_and_recognized_masks() {
        assert!(valid_id("key_task-01", "key_"));
        assert_eq!(safe_name("GPT-API-desk-a".into()), "GPT-API-desk-a");
        for project in [
            "proj_",
            "proj_../etc",
            "proj_%2F",
            "proj_a?x",
            "p_other",
            "proj_a#b",
        ] {
            assert!(ProjectClient::new(project.into(), Zeroizing::new(ADMIN.to_owned())).is_err());
        }
        assert!(ProjectClient::new("proj_test".into(), Zeroizing::new(MEMBER.to_owned())).is_err());
        assert!(client().collection().is_err());
        assert!(validate_member(ADMIN).is_err());
        for mask in [MASK, "sk-abc…234", "sk-...1234", "sk-…1234"] {
            assert!(masked_match(mask, MEMBER).unwrap());
        }
        for mask in ["sk-xyz...1234", "sk-abc...5678"] {
            assert!(!masked_match(mask, MEMBER).unwrap());
        }
        for mask in [
            "sk-...234",
            "sk-abc***1234",
            "sk-abc…...1234",
            "sk-abc....1234",
            "sk-abc...",
            MEMBER,
        ] {
            assert!(masked_match(mask, MEMBER).is_err());
        }
        for label in [ADMIN, MEMBER, "GPT-API-sk-somekey", "GPT-API-\n恶意名称"] {
            assert_eq!(safe_name(label.into()), "已隐藏密钥名称");
        }
    }

    #[tokio::test]
    async fn scans_all_pages_retrieves_then_updates_once_with_minimal_body() {
        let other = key("key_other", "sk-xyz...1234");
        let target = key("key_target", "sk-…1234");
        let mut updated = target.clone();
        updated["spend_limit"] = json!({"currency":"USD", "interval":"month", "threshold_amount":375,
            "enforcement":{"status":"enforcing"}});
        let (client, server) = mock(vec![
            ok(page(&target, true)),
            ok(page(&other, false)),
            ok(target),
            ok(updated),
        ])
        .await;
        let found = client.lookup(MEMBER).await.unwrap();
        assert!(found.active && !found.enforcing && found.limit_cents.is_none());
        assert_eq!(found.name, "GPT-API-小白");
        let body = json!({"scopes":["api.responses.write","api.model.request"],
            "spend_limit":{"threshold_amount":375,"currency":"USD","interval":"month"}});
        let result = client.update(&found, MEMBER, &body).await.unwrap();
        assert!(result.active && result.enforcing && result.limit_cents == Some(375));
        let query = format!("GET {BASE}?status=all&owner_project_access=any&limit=100");
        assert_eq!(
            server.lock().unwrap().calls,
            vec![
                (query.clone(), Value::Null),
                (format!("{query}&after=key_target"), Value::Null),
                (
                    format!("GET {BASE}/key_target?include_disabled=true"),
                    Value::Null
                ),
                (format!("POST {BASE}/key_target"), body),
            ]
        );
    }

    #[tokio::test]
    async fn rejects_ambiguous_duplicate_malformed_and_inconsistent_results() {
        let target = key("key_target", MASK);
        let mut wrong_cursor = page(&target, true);
        wrong_cursor["last_id"] = json!("key_other");
        let mut missing_cursor = page(&target, true);
        missing_cursor["last_id"] = Value::Null;
        let mut inactive = key("key_old", "sk-...1234");
        inactive["status"] = json!("inactive");
        for replies in [
            vec![page(&target, true), page(&inactive, false)],
            vec![page(&target, true), page(&target, false)],
            vec![wrong_cursor],
            vec![missing_cursor],
            vec![json!({"object":"list", "data":[], "has_more":true})],
            vec![page(&key("key_other", "sk-xyz***1234"), false)],
            vec![page(&key("key_bad/../x", MASK), false)],
            vec![page(&target, false), key("key_other", MASK)],
            vec![page(&target, false), key("key_target", "sk-xyz...1234")],
        ] {
            let count = replies.len();
            let (client, server) = mock(replies.into_iter().map(ok).collect()).await;
            assert!(client.lookup(MEMBER).await.is_err());
            assert_eq!(server.lock().unwrap().calls.len(), count);
        }
    }

    #[tokio::test]
    async fn refuses_inactive_keys_and_unsafe_writes_before_post() {
        let (client, server) = mock(vec![]).await;
        let target = key("key_target", MASK);
        let body = json!({"scopes":["api.all.read"]});
        for (field, value) in [
            ("status", json!("inactive")),
            ("owner_project_access", json!("inactive")),
            ("expires_at", json!(1)),
            ("deleted_at", json!(1)),
        ] {
            let mut value_key = target.clone();
            value_key[field] = value;
            let current = remote(value_key);
            assert!(!current.active);
            assert!(client.update(&current, MEMBER, &body).await.is_err());
        }
        let mut current = remote(target);
        for invalid in [
            json!({}),
            json!({"scopes":[]}),
            json!({"scopes":["api.all.write"]}),
            json!({"expires_in_seconds":86400}),
            json!({"spend_limit":{"threshold_amount":0}}),
            json!({"spend_limit":{"threshold_amount":100_000_001}}),
            json!({"spend_limit":{"threshold_amount":5,"currency":"EUR"}}),
        ] {
            assert!(client.update(&current, MEMBER, &invalid).await.is_err());
        }
        current.id = "key_a?bad".into();
        assert!(client.update(&current, MEMBER, &body).await.is_err());
        assert!(server.lock().unwrap().calls.is_empty());
    }

    #[tokio::test]
    async fn handles_limit_removal_and_scope_only_changes() {
        let target = key("key_target", MASK);
        let mut current = remote(target.clone());
        current.limit_cents = Some(100);
        let (client, server) = mock(vec![ok(target.clone()), ok(target)]).await;
        let removed = client
            .update(&current, MEMBER, &json!({"spend_limit":null}))
            .await
            .unwrap();
        assert_eq!(removed.limit_cents, None);
        let result = client
            .update(&removed, MEMBER, &json!({"scopes":["api.all.read"]}))
            .await
            .unwrap();
        assert!(result == removed);
        assert_eq!(server.lock().unwrap().calls.len(), 2);
    }

    #[tokio::test]
    async fn never_echoes_failure_bodies_follows_redirects_or_retries_writes() {
        let leak = format!("{ADMIN} {MEMBER} hidden@example.invalid");
        for status in [
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::TOO_MANY_REQUESTS,
        ] {
            let (client, server) = mock(vec![(status, leak.clone()).into_response()]).await;
            let err = client.lookup(MEMBER).await.err().unwrap();
            assert!(!err.1.contains("sk-") && !err.1.contains("hidden"));
            assert_eq!(server.lock().unwrap().calls.len(), 1);
        }
        let current = remote(key("key_target", MASK));
        let body = json!({"scopes":["api.responses.write"]});
        let mut changed = key("key_target", MASK);
        changed["name"] = json!(leak);
        for response in [
            (
                StatusCode::TEMPORARY_REDIRECT,
                [(header::LOCATION, "/redirect")],
            )
                .into_response(),
            (StatusCode::FORBIDDEN, leak.clone()).into_response(),
            (StatusCode::SERVICE_UNAVAILABLE, leak.clone()).into_response(),
            leak.into_response(),
            "x".repeat(MAX_KEY_BYTES + 1).into_response(),
            ok(key("key_other", MASK)),
            ok(key("key_target", "sk-xyz...1234")),
            ok(changed),
        ] {
            let (client, server) = mock(vec![response]).await;
            let err = client.update(&current, MEMBER, &body).await.err().unwrap();
            assert!(
                err.1.contains("状态未知") && !err.1.contains("sk-") && !err.1.contains("hidden")
            );
            assert_eq!(server.lock().unwrap().calls.len(), 1);
        }
    }
}
