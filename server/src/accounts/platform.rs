//! Project-key administration only. No generic upstream endpoint and no
//! client-supplied project ID, key ID, Admin Key, scopes or raw upstream JSON.
use super::*;
use crate::openai_admin::{ProjectClient, RemoteKey};
use axum::extract::Path;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use zeroize::Zeroizing;

const TTL: Duration = Duration::from_secs(300);
const MAX_TICKETS: usize = 128;
const MAX_CENTS: i64 = 100_000_000;

#[derive(Default)]
pub(crate) struct Manager {
    client: Option<ProjectClient>,
    tickets: Mutex<HashMap<String, Preview>>,
    locks: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    #[cfg(test)]
    simulated: Mutex<HashMap<String, RemoteKey>>,
}

struct Preview {
    at: Instant,
    member_id: String,
    revision: i64,
    session: String,
    remote: RemoteKey,
}

fn conflict() -> crate::ApiError {
    error(409, "账号、平台信息或确认凭据已变化，请重新读取后核对")
}

fn unavailable() -> crate::ApiError {
    error(503, "服务端未启用 OpenAI 密钥管理")
}

impl Manager {
    // Called by the standalone server only. Never load secrets for a local
    // desktop instance or a test, even if the parent process has an env file.
    pub(crate) async fn configured(
        db: &SqlitePool,
        vault: &crate::vault::Vault,
    ) -> anyhow::Result<Self> {
        if cfg!(test) {
            return Ok(Self::default());
        }
        let project = std::env::var_os("GPT_API_OPENAI_PROJECT_ID").filter(|s| !s.is_empty());
        let path = std::env::var_os("GPT_API_OPENAI_ADMIN_KEY_FILE").filter(|s| !s.is_empty());
        if project.is_none() && path.is_none() {
            return Ok(Self::default());
        }
        let (Some(project), Some(path)) = (project.and_then(|p| p.into_string().ok()), path) else {
            anyhow::bail!("请同时配置 OpenAI 项目 ID 和 Admin Key 文件路径")
        };
        if !vault.enabled() || !matches!(crate::Site::from_env(), crate::Site::Https(_)) {
            anyhow::bail!("OpenAI 管理功能需要配置可信 HTTPS 地址和员工凭据主密钥")
        }
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users WHERE role='admin' AND enabled=1 AND must_change=0)",
        )
        .fetch_one(db)
        .await?;
        if !ready {
            anyhow::bail!("请先完成工作台管理员初始化，再启用 OpenAI 管理功能")
        }
        let key = crate::vault::read_admin(std::path::Path::new(&path)).ok_or_else(|| {
            anyhow::anyhow!("请检查 OpenAI Admin Key 的文件格式、绝对路径和访问权限")
        })?;
        Ok(Self {
            client: Some(ProjectClient::new(project, key)?),
            ..Self::default()
        })
    }

    pub(crate) fn enabled(&self) -> bool {
        cfg!(test) || self.client.is_some()
    }

    // One running server holds the exclusive service.lock. Serialize only
    // competing edits to this employee, never hold a DB lock over HTTP.
    pub(crate) fn lock_member(&self, id: &str) -> ApiResult<Option<OwnedMutexGuard<()>>> {
        if !self.enabled() {
            return Ok(None);
        }
        let mut locks = self.locks.lock().map_err(|_| internal())?;
        locks.retain(|_, v| v.strong_count() > 0);
        let lock = locks.get(id).and_then(Weak::upgrade).unwrap_or_else(|| {
            let lock = Arc::new(AsyncMutex::new(()));
            locks.insert(id.to_owned(), Arc::downgrade(&lock));
            lock
        });
        lock.try_lock_owned()
            .map(Some)
            .map_err(|_| error(409, "该员工的操作还在进行中，请稍后重新读取"))
    }

    async fn lookup(&self, secret: &str, username: &str) -> ApiResult<RemoteKey> {
        let expected = format!("GPT-API-{username}");
        let remote = if let Some(client) = &self.client {
            tokio::time::timeout(Duration::from_secs(25), client.lookup(secret))
                .await
                .map_err(|_| error(504, "读取平台信息超时，未提交修改"))??
        } else {
            #[cfg(not(test))]
            return Err(unavailable());
            #[cfg(test)]
            {
                let id = format!("key_mock_{}", &digest(secret)[..16]);
                self.simulated
                    .lock()
                    .map_err(|_| internal())?
                    .entry(id.clone())
                    .or_insert_with(|| RemoteKey {
                        id,
                        name: expected.clone(),
                        active: true,
                        limit_cents: None,
                        enforcing: false,
                        expires_at: None,
                    })
                    .clone()
            }
        };
        if remote.name != expected {
            return Err(error(
                409,
                "仅可管理在 OpenAI 中命名为 GPT-API-员工账号 的专属 Key，请核对名称和绑定",
            ));
        }
        Ok(remote)
    }

    async fn send(&self, current: &RemoteKey, secret: &str, body: &Value) -> ApiResult<RemoteKey> {
        if let Some(client) = &self.client {
            return tokio::time::timeout(
                Duration::from_secs(25),
                client.update(current, secret, body),
            )
            .await
            .map_err(|_| unknown())?;
        }
        #[cfg(not(test))]
        return Err(unavailable());
        #[cfg(test)]
        {
            let mut mock = self.simulated.lock().map_err(|_| internal())?;
            let data = mock.get_mut(&current.id).ok_or_else(conflict)?;
            if let Some(value) = body.get("spend_limit") {
                data.limit_cents = value["threshold_amount"].as_i64();
            }
            Ok(data.clone())
        }
    }

    fn preview(&self, item: Preview) -> ApiResult<String> {
        let mut tickets = self.tickets.lock().map_err(|_| internal())?;
        tickets.retain(|_, p| p.at.elapsed() < TTL);
        if tickets.len() >= MAX_TICKETS {
            return Err(error(429, "待确认操作过多，请稍后再试"));
        }
        let ticket = Uuid::new_v4().to_string();
        tickets.insert(ticket.clone(), item);
        Ok(ticket)
    }

    fn consume(&self, data: &Apply, id: &str, session: &str) -> ApiResult<RemoteKey> {
        let mut tickets = self.tickets.lock().map_err(|_| internal())?;
        let item = tickets.get(&data.ticket).ok_or_else(conflict)?;
        if item.member_id != id
            || item.revision != data.revision
            || item.session != session
            || item.at.elapsed() >= TTL
        {
            return Err(conflict());
        }
        let remote = item.remote.clone();
        // A second tab must not overwrite a concurrent permissions-only
        // update. The upstream response omits the current scopes.
        tickets.retain(|_, p| p.member_id != id && p.remote.id != remote.id);
        Ok(remote)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Inspect {
    revision: i64,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Permissions {
    Responses,
    ModelRequests,
    ReadOnly,
}

impl Permissions {
    fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ModelRequests => "model_requests",
            Self::ReadOnly => "read_only",
        }
    }
}

// Distinguish a missing property from an explicit null (remove limit).
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Apply {
    revision: i64,
    ticket: String,
    #[serde(default, deserialize_with = "present")]
    permissions: Option<Permissions>,
    #[serde(default, deserialize_with = "present")]
    limit_cents: Option<Option<i64>>,
}

impl Apply {
    fn payload(&self) -> ApiResult<Value> {
        let mut body = json!({});
        if let Some(p) = self.permissions {
            // Empty scopes grant ALL permissions. Never serialize an empty array.
            body["scopes"] = match p {
                Permissions::Responses => json!(["api.responses.write"]),
                Permissions::ModelRequests => json!(["api.responses.write", "api.model.request"]),
                Permissions::ReadOnly => json!(["api.all.read"]),
            };
        }
        if let Some(limit) = self.limit_cents {
            body["spend_limit"] = match limit {
                Some(cents) if (1..=MAX_CENTS).contains(&cents) => {
                    json!({"currency":"USD", "interval":"month", "threshold_amount":cents})
                }
                None => Value::Null,
                _ => return Err(error(400, "平台月限额须为 0.01 至 1,000,000.00 美元")),
            }
        }
        if self.permissions.is_none() && self.limit_cents.is_none() {
            return Err(error(400, "请选择要修改的权限或限额"));
        }
        Ok(body)
    }
}

async fn member(state: &AppState, id: &str, revision: i64) -> ApiResult<User> {
    if !state.gateway.platform.enabled() || !state.gateway.vault.enabled() {
        return Err(unavailable());
    }
    let user = users::user(&mut *state.db.acquire().await?, id)
        .await?
        .ok_or_else(|| error(404, "员工不存在"))?;
    if user.role != "member" || user.budget_mode != "platform" || !user.key_bound {
        return Err(error(400, "仅支持已绑定 OpenAI 平台专属 Key 的员工"));
    }
    if user.revision != revision {
        return Err(conflict());
    }
    Ok(user)
}

async fn secret(state: &AppState, id: &str) -> ApiResult<Zeroizing<String>> {
    state
        .gateway
        .vault
        .get(&state.db, id)
        .await?
        .map(Zeroizing::new)
        .ok_or_else(conflict)
}

fn session_id(state: &AppState, headers: &HeaderMap) -> ApiResult<String> {
    token(state, headers).map(digest).ok_or_else(conflict)
}

pub(super) async fn inspect(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Body(data): Body<Inspect>,
) -> ApiResult<Json<Value>> {
    users::admin(&state, &headers, true).await?;
    let manager = &state.gateway.platform;
    let _guard = manager.lock_member(&id)?;
    let user = member(&state, &id, data.revision).await?;
    let key = secret(&state, &id).await?;
    let remote = manager.lookup(&key, &user.username).await?;
    drop(key);
    users::admin(&state, &headers, true).await?;
    let ticket = manager.preview(Preview {
        at: Instant::now(),
        member_id: id,
        revision: data.revision,
        session: session_id(&state, &headers)?,
        remote: remote.clone(),
    })?;
    Ok(Json(json!({
        "ticket": ticket, "name": remote.name, "key_id": remote.id, "active": remote.active,
        "limit_cents": remote.limit_cents, "enforcing":remote.enforcing, "expires_at":remote.expires_at
    })))
}

fn unknown() -> crate::ApiError {
    error(
        502,
        "平台修改结果未确认，请到 OpenAI 核对权限和月限额，切勿直接重试",
    )
}

pub(super) async fn apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Body(data): Body<Apply>,
) -> ApiResult<Json<Value>> {
    let actor = users::admin(&state, &headers, true).await?;
    let body = data.payload()?;
    let manager = state.gateway.platform.clone();
    let guard = manager.lock_member(&id)?;
    let user = member(&state, &id, data.revision).await?;
    let expected = manager.consume(&data, &id, &session_id(&state, &headers)?)?;
    if !expected.active {
        return Err(error(409, "该 Key 或其所属账号当前不可用"));
    }
    let key = secret(&state, &id).await?;
    if manager.lookup(&key, &user.username).await? != expected {
        return Err(conflict());
    }
    users::admin(&state, &headers, true).await?;
    member(&state, &id, data.revision).await?;

    // Audit intent before sending. If the caller disconnects while waiting,
    // finish this single write and audit update without ever resubmitting.
    let audit_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO openai_key_audit
        (id,admin_id,member_id,member_revision,key_id,permissions,limit_changed,limit_cents)
        VALUES(?,?,?,?,?,?,?,?)",
    )
    .bind(&audit_id)
    .bind(actor.id)
    .bind(&id)
    .bind(data.revision)
    .bind(&expected.id)
    .bind(data.permissions.map(Permissions::as_str))
    .bind(data.limit_cents.is_some())
    .bind(data.limit_cents.flatten())
    .execute(&state.db)
    .await?;
    tokio::spawn(async move {
        let _guard = guard;
        let response = manager.send(&expected, &key, &body).await?;
        if response.id != expected.id
            || response.name != expected.name
            || response.limit_cents != data.limit_cents.unwrap_or(expected.limit_cents)
        {
            return Err(unknown());
        }
        sqlx::query("UPDATE openai_key_audit SET outcome='accepted' WHERE id=?")
            .bind(audit_id)
            .execute(&state.db)
            .await
            .map_err(|_| unknown())?;
        Ok(ok())
    })
    .await
    .map_err(|_| unknown())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn expired_preview_and_name_mismatch_cannot_be_used() {
        let manager = Manager::default();
        let key = "mock-employee-case-1";
        let remote = manager.lookup(key, "sample").await.unwrap();
        assert!(manager.lookup(key, "another").await.is_err());
        let ticket = manager
            .preview(Preview {
                at: Instant::now() - TTL,
                member_id: "member".to_owned(),
                revision: 1,
                session: "session".to_owned(),
                remote,
            })
            .unwrap();
        let data = Apply {
            revision: 1,
            ticket,
            permissions: Some(Permissions::Responses),
            limit_cents: None,
        };
        assert!(manager.consume(&data, "member", "session").is_err());
        let _guard = manager.lock_member("member").unwrap();
        assert!(manager.lock_member("member").is_err());
        assert!(manager.lock_member("another").is_ok());
    }

    #[test]
    fn strict_permissions_and_explicit_spend_changes_only() {
        let payload = |mut v: Value| {
            v["ticket"] = json!("opaque");
            v["revision"] = json!(1);
            serde_json::from_value::<Apply>(v)
                .ok()
                .and_then(|v| v.payload().ok())
        };
        for invalid in [
            json!({}),
            json!({"permissions":"all"}),
            json!({"scopes":[]}),
            json!({"permissions":null,"limit_cents":100}),
            json!({"limit_cents":0}),
            json!({"limit_cents":1.1}),
            json!({"limit_cents":100000001}),
            json!({"limit_cents":"0"}),
            json!({"permissions":"responses","project_id":"other"}),
        ] {
            assert!(payload(invalid).is_none());
        }
        assert_eq!(
            payload(json!({"limit_cents":1})),
            Some(json!({
                "spend_limit":{"currency":"USD","interval":"month","threshold_amount":1}
            }))
        );
        assert_eq!(
            payload(json!({"limit_cents":null})),
            Some(json!({"spend_limit":null}))
        );
        assert_eq!(
            payload(json!({"permissions":"responses"})),
            Some(json!({"scopes":["api.responses.write"]}))
        );
        assert_eq!(
            payload(json!({"permissions":"read_only"})),
            Some(json!({"scopes":["api.all.read"]}))
        );
        assert_eq!(
            payload(json!({"permissions":"model_requests","limit_cents":100000000})),
            Some(json!({
                "scopes":["api.responses.write","api.model.request"],
                "spend_limit":{"currency":"USD","interval":"month","threshold_amount":100000000}
            }))
        );
    }
}
