use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    extract::{rejection::JsonRejection, FromRequestParts, State},
    http::request::Parts,
    response::{
        sse::{Event, KeepAlive},
        IntoResponse, Response, Sse,
    },
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;
use zeroize::Zeroizing;

use crate::{accounts, error, ApiResult, AppState, Meter, Model, User};
use catalog::{Catalog, Entry};
use input::{Chat, Image, Payload};

mod catalog;
mod input;
mod stream;

#[cfg(test)]
mod tests;

const SOURCE: &str = "team";

#[derive(Clone)]
pub struct Gateway {
    client: reqwest::Client,
    catalog: Arc<Catalog>,
    pub(crate) vault: Arc<crate::vault::Vault>,
    pub(crate) platform: Arc<accounts::platform::Manager>,
    #[cfg(test)]
    test_port: Option<u16>,
    #[cfg(test)]
    simulate_admin: bool,
}

impl Gateway {
    pub fn new() -> anyhow::Result<Self> {
        let json = match std::env::var_os("BAILI_MODELS") {
            Some(path) => std::fs::read_to_string(path)?,
            None => include_str!("../models.json").to_owned(),
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(360))
            .https_only(true)
            .build()?;
        Ok(Self {
            client,
            catalog: Arc::new(Catalog::load(&json)?),
            vault: Arc::new(crate::vault::Vault::from_env()?),
            platform: Arc::default(),
            #[cfg(test)]
            test_port: None,
            #[cfg(test)]
            simulate_admin: false,
        })
    }

    pub fn models(&self) -> Vec<Model> {
        self.catalog
            .models
            .iter()
            .map(|e| e.model.clone())
            .collect()
    }

    pub fn is_mock(&self) -> bool {
        #[cfg(not(test))]
        {
            false
        }
        #[cfg(test)]
        {
            self.test_port.is_some()
        }
    }

    // Only the local UI test fixture can synthesize a key for the bootstrap
    // administrator. For real bindings, consult the vault via the account row.
    pub fn has_member_key(&self, _user_id: &str) -> bool {
        #[cfg(test)]
        {
            self.is_mock() && self.simulate_admin && uuid::Uuid::parse_str(_user_id).is_ok()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    async fn dedicated_key(
        &self,
        db: &sqlx::SqlitePool,
        user: &User,
    ) -> ApiResult<Zeroizing<String>> {
        let key = self.vault.get(db, &user.id).await?;
        #[cfg(test)]
        let key = key.or_else(|| {
            (user.role == "admin" && self.has_member_key(&user.id))
                .then(|| format!("mock-ui-admin-{}", user.id))
        });
        let key = Zeroizing::new(key.ok_or_else(|| {
            if user.role == "admin" {
                error(
                    403,
                    "管理员账号未绑定专属 Key，请前往「成员与权限」为自己的账号绑定 OpenAI Key",
                )
            } else {
                error(403, "账号未绑定专属 Key，请联系管理员绑定")
            }
        })?);
        // The vault checks the key format and excludes Admin Keys. Keep test
        // credentials isolated from production even if a fixture is miswired.
        if key.starts_with("mock-") != self.is_mock() {
            return Err(error(403, "专属 Key 与当前服务环境不匹配，请联系管理员"));
        }
        Ok(key)
    }

    fn endpoint(&self, path: &str) -> String {
        #[cfg(not(test))]
        {
            format!("https://api.openai.com/v1/{path}")
        }
        // Even a misconfigured test cannot direct an upstream job to the provider.
        #[cfg(test)]
        {
            format!("http://127.0.0.1:{}/v1/{path}", self.test_port.unwrap_or(0))
        }
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/chat", post(start::<Chat>))
        .route("/api/images", post(start::<Image>))
}

struct Job {
    db: sqlx::SqlitePool,
    gateway: Gateway,
    user: User,
    id: String,
    entry: Entry,
    hold_micros: i64,
    request: reqwest::Request,
}

type Reply = oneshot::Sender<ApiResult<Response>>;
type Events = mpsc::Sender<Result<Event, Infallible>>;

// Authenticate before buffering potentially large attachment bodies.
struct Identity(User);

impl FromRequestParts<AppState> for Identity {
    type Rejection = crate::ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let user = accounts::authorize(state, &parts.headers).await?;
        if !matches!(user.budget_mode.as_str(), "monthly" | "platform") {
            return Err(error(403, "账号计费方式无效，请联系管理员"));
        }
        if [
            "x-openai-key",
            "x-openai-api-key",
            "x-api-key",
            "authorization",
        ]
        .iter()
        .any(|&name| parts.headers.contains_key(name))
        {
            return Err(error(
                403,
                "仅可使用账号绑定的专属 Key，请移除请求头中的密钥",
            ));
        }
        Ok(Self(user))
    }
}

async fn start<T: Payload>(
    State(state): State<AppState>,
    Identity(user): Identity,
    payload: Result<Json<T>, JsonRejection>,
) -> ApiResult<Response> {
    let Json(payload) = payload.map_err(|e| {
        if e.status().as_u16() == 413 {
            error(413, "请求过大，请缩小附件或上下文")
        } else {
            error(400, "请检查字段格式和请求大小")
        }
    })?;
    let common = payload.common();
    if common.source != SOURCE {
        return Err(error(403, "仅可使用账号绑定的专属 Key"));
    }
    let id = uuid::Uuid::parse_str(&common.request_id)
        .map_err(|_| error(400, "请求 ID 必须为 UUID"))?
        .to_string();
    let entry = state
        .gateway
        .catalog
        .models
        .iter()
        .find(|e| e.model.id == common.model && e.model.kind == T::KIND)
        .ok_or_else(|| error(400, "该模型不在当前模式的可用列表中"))?
        .clone();
    if !user.models.contains(&common.model) {
        return Err(error(403, "账号没有该模型的使用权限"));
    }
    let key = state.gateway.dedicated_key(&state.db, &user).await?;
    let body = payload.prepare(&entry.model, &user)?;
    let request = state
        .gateway
        .client
        .post(state.gateway.endpoint(T::PATH))
        .bearer_auth(key.as_str())
        .json(&body)
        .build()
        .map_err(|_| error(400, "无法构建上游请求"))?;
    drop(key);
    // Platform-managed accounts only record usage. Their provider enforces
    // limits, so a missing price must not block a request or create a hold.
    let hold_micros = if user.budget_mode == "monthly" {
        request
            .body()
            .and_then(|b| b.as_bytes())
            .and_then(|bytes| {
                entry.hold_micros(&body, bytes.len(), state.gateway.catalog.search_micros)
            })
            .filter(|hold| *hold > 0)
            .ok_or_else(|| error(400, "无法确定模型价格，未发送请求"))?
    } else {
        0
    };
    drop(body);
    let job = Job {
        db: state.db,
        gateway: state.gateway,
        user,
        id,
        entry,
        hold_micros,
        request,
    };
    // Own the reservation in a task independent of the HTTP handler. A dropped
    // handler or SSE body closes its receiver, cancelling the upstream future.
    let (tx, rx) = oneshot::channel();
    tokio::spawn(job.run(tx));
    rx.await
        .map_err(|_| error(500, "网关处理异常，请核实用量后再试"))?
}

impl Job {
    async fn run(self, mut reply: Reply) {
        let Self {
            db,
            gateway,
            user,
            id,
            entry,
            hold_micros,
            request,
        } = self;
        let pending_notice = if user.budget_mode == "monthly" {
            "本次费用待核对，预留金额暂时保留，请勿重复发送"
        } else {
            "本次用量待核对，请查看平台账单，请勿重复发送"
        };
        let image = entry.model.kind == "image";
        let mut meter = Meter {
            price_version: gateway.catalog.version.clone(),
            ..Default::default()
        };
        if let Err(err) =
            accounts::reserve_priced(&db, &user, &id, &entry.model.id, SOURCE, image, hold_micros)
                .await
        {
            let _ = reply.send(Err(err));
            return;
        }
        if reply.is_closed() {
            let _ = accounts::finish(&db, &user.id, &id, "released", meter).await;
            return;
        }
        if let Err(err) = accounts::forward_authorized(&db, &user, &id).await {
            let _ = accounts::finish(&db, &user.id, &id, "released", meter).await;
            let _ = reply.send(Err(err));
            return;
        }
        if reply.is_closed() {
            let _ = accounts::finish(&db, &user.id, &id, "released", meter).await;
            return;
        }
        let response = tokio::select! {
            biased;
            r = gateway.client.execute(request) => Some(r),
            _ = reply.closed() => None,
        };
        let upstream = match response {
            Some(Ok(r)) if r.status().is_success() => r,
            result => {
                let (status, mut err) = match result {
                    None => ("interrupted", error(499, "请求已取消")),
                    Some(Err(ref e)) if e.is_connect() => {
                        ("released", error(502, "无法连接 OpenAI，请检查服务端网络"))
                    }
                    Some(Err(_)) => ("interrupted", error(502, "上游连接中断或超时，请核实用量")),
                    Some(Ok(r)) if r.status().as_u16() == 429 => {
                        let known = tokio::time::timeout(Duration::from_secs(3), spend_limit(r))
                            .await
                            .ok()
                            .flatten();
                        match known {
                            Some(reason) => ("released", error(429, reason)),
                            None => ("failed", upstream_error(429)),
                        }
                    }
                    Some(Ok(r)) => ("failed", upstream_error(r.status().as_u16())),
                };
                if status != "released" {
                    err.1 = format!("{}。{}", err.1, pending_notice);
                }
                let saved = accounts::finish(&db, &user.id, &id, status, meter).await;
                let _ = reply.send(saved.and(Err(err)));
                return;
            }
        };
        if image {
            let mut result = tokio::select! {
                biased;
                r = stream::image(upstream, &entry, &mut meter) => r,
                _ = reply.closed() => Err(error(499, "已取消生成")),
            };
            let status = match &result {
                Ok(_) => "success",
                Err(e) if e.0.as_u16() == 499 || e.0.as_u16() == 504 => "interrupted",
                Err(_) => "failed",
            };
            if meter.cost_micros.is_none() {
                match &mut result {
                    Ok(value) => value["warning"] = json!(pending_notice),
                    Err(err) => err.1 = format!("{}。{}", err.1, pending_notice),
                }
            }
            let saved = accounts::finish(&db, &user.id, &id, status, meter).await;
            let _ = reply.send(saved.and(result).map(|v| Json(v).into_response()));
            return;
        }

        let (sender, receiver) = mpsc::channel(32);
        let body = Sse::new(ReceiverStream::new(receiver)).keep_alive(KeepAlive::default());
        let _ = reply.send(Ok(body.into_response()));
        let result = tokio::select! {
            biased;
            r = stream::chat(upstream, &entry, &sender, &mut meter, gateway.catalog.search_micros) => r,
            _ = sender.closed() => Err(("interrupted", "请求已取消")),
        };
        let status = result.as_ref().map_or_else(|e| e.0, |_| "success");
        let pending = meter.cost_micros.is_none().then_some(pending_notice);
        let saved = accounts::finish(&db, &user.id, &id, status, meter).await;
        let terminal = match (saved, result, pending) {
            (Err(_), _, _) => json!({"type":"error","error":"用量结算失败，请联系管理员核对"}),
            (Ok(_), Err((_, reason)), Some(notice)) => {
                json!({"type":"error","error":format!("{reason}。{notice}")})
            }
            (Ok(_), Ok(_), Some(notice)) => json!({"type":"error","error":notice}),
            (Ok(_), Err((_, reason)), None) => json!({"type":"error","error":reason}),
            (Ok(_), Ok(done), None) => done,
        };
        let _ = send(&sender, terminal).await;
    }
}

// Only explicit spend-limit denials prove that generation was rejected.
// Unknown, oversized or contradictory responses retain the pending marker.
async fn spend_limit(mut response: reqwest::Response) -> Option<&'static str> {
    #[derive(serde::Deserialize)]
    struct Rejection {
        error: Detail,
        usage: Option<Value>,
    }
    #[derive(serde::Deserialize)]
    struct Detail {
        code: Option<String>,
        #[serde(rename = "type")]
        kind: Option<String>,
        usage: Option<Value>,
    }
    let mut body = Vec::new();
    while let Some(bytes) = response.chunk().await.ok()? {
        if body.len() + bytes.len() > 32 * 1024 {
            return None;
        }
        body.extend_from_slice(&bytes);
    }
    let Rejection { error, usage } = serde_json::from_slice(&body).ok()?;
    if usage.is_some() || error.usage.is_some() {
        return None;
    }
    match error.code.or(error.kind)?.as_str() {
        "api_key_spend_limit_exceeded" => Some("专属 Key 已达 OpenAI 平台限额，本次未计费"),
        "project_spend_limit_exceeded" => Some("OpenAI 项目已达平台限额，本次未计费"),
        "organization_spend_limit_exceeded" => Some("OpenAI 组织已达平台限额，本次未计费"),
        _ => None,
    }
}

async fn send(events: &Events, value: Value) -> bool {
    events
        .send_timeout(
            Ok(Event::default().data(value.to_string())),
            Duration::from_secs(30),
        )
        .await
        .is_ok()
}

fn upstream_error(code: u16) -> crate::ApiError {
    // Never surface raw provider errors: they can include credentials, file
    // names, prompt fragments, request URLs or other sensitive diagnostics.
    let message = match code {
        400 | 422 => "OpenAI 拒绝参数，请检查附件、上下文长度和模型能力",
        401 => "专属 Key 无效或已过期，请联系管理员核对绑定",
        403 | 404 => "OpenAI 项目无权使用此模型或工具，或该模型已下线",
        413 => "上游拒绝了过大的请求，请缩小附件或上下文",
        429 => "OpenAI 暂时拒绝请求，请检查平台限额或请求频率",
        _ => "OpenAI 请求失败",
    };
    error(502, message)
}
