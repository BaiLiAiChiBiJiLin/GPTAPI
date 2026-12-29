mod billing;
mod ledger;
mod operations;
mod passwords;
pub(crate) mod platform;
#[cfg(test)]
mod tests;
mod users;

use crate::{error, ApiResult, AppState, Model, User};
use axum::{
    extract::{DefaultBodyLimit, FromRequest, Request, State},
    http::{
        header::{COOKIE, SET_COOKIE},
        HeaderMap, HeaderValue,
    },
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::Utc;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::{sync::Mutex, time::Instant};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[cfg(test)]
use ledger::forwarded;
pub use ledger::{finish, forward_authorized, reserve, reserve_priced};

const SESSION_SECONDS: i64 = 12 * 60 * 60;

// Store a fixed-length digest in the router, never return or persist the code.
#[derive(Clone)]
pub(crate) enum SetupCode {
    LocalOnly,
    Invalid,
    Required([u8; 32]),
}

impl SetupCode {
    pub(crate) fn from_env() -> Self {
        match std::env::var("GPT_API_SETUP_CODE") {
            Err(std::env::VarError::NotPresent) => Self::LocalOnly,
            Ok(value) => Self::parse(&value),
            Err(std::env::VarError::NotUnicode(_)) => Self::Invalid,
        }
    }

    fn parse(value: &str) -> Self {
        if value.is_empty() {
            return Self::LocalOnly;
        }
        if value.len() != 48
            || !value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Self::Invalid;
        }
        Self::Required(Sha256::digest(value.as_bytes()).into())
    }

    pub(crate) fn required(&self) -> bool {
        !matches!(self, Self::LocalOnly)
    }

    fn verify(&self, headers: &HeaderMap) -> ApiResult<()> {
        let expected = match self {
            Self::LocalOnly => return Ok(()),
            Self::Invalid => return Err(error(503, "服务端初始化码配置无效，请检查部署配置")),
            Self::Required(digest) => digest,
        };
        let mut values = headers.get_all("x-setup-code").iter();
        let supplied = values.next().map_or(&[][..], HeaderValue::as_bytes);
        let digest: [u8; 32] = Sha256::digest(supplied).into();
        if !bool::from(expected.ct_eq(&digest)) || values.next().is_some() {
            return Err(error(403, "初始化码缺失或不正确，请核对后重试"));
        }
        Ok(())
    }
}

pub async fn init(db: &SqlitePool) -> anyhow::Result<String> {
    sqlx::migrate!("./migrations").run(db).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("INSERT OR IGNORE INTO instance (singleton, id) VALUES (1, ?)")
        .bind(Uuid::new_v4().to_string())
        .execute(&mut *tx)
        .await?;
    let id = sqlx::query_scalar("SELECT id FROM instance WHERE singleton=1")
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE expires <= unixepoch()")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    ledger::recover(db).await?;
    Ok(id)
}

pub fn routes() -> Router<AppState> {
    routes_with_setup(SetupCode::from_env())
}

pub(crate) fn routes_with_setup(code: SetupCode) -> Router<AppState> {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/setup", post(setup))
        .layer(Extension(code))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", post(password))
        .route("/api/operations/authorize", post(operations::check))
        .route("/api/operations/redeem", post(operations::redeem))
        .route("/api/users", get(users::list).post(users::create))
        .route("/api/users/{id}", post(users::update))
        .route("/api/users/{id}/reset", post(users::reset))
        .route(
            "/api/users/{id}/openai-key/inspect",
            post(platform::inspect),
        )
        .route("/api/users/{id}/openai-key/apply", post(platform::apply))
        .route("/api/billing/pending", get(billing::pending))
        .route("/api/billing/reconcile", post(billing::reconcile))
        .route("/api/usage", get(ledger::usage))
        .route("/api/usage.csv", get(ledger::csv_export))
        .layer(DefaultBodyLimit::max(64 * 1024))
}

struct Body<T>(T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = crate::ApiError;

    async fn from_request(request: Request, state: &S) -> ApiResult<Self> {
        Json::<T>::from_request(request, state)
            .await
            .map(|Json(body)| Self(body))
            .map_err(|_| error(400, "请按接口约定提交 JSON，检查字段名称与类型"))
    }
}

#[derive(Serialize)]
struct Session {
    instance_id: String,
    initialized: bool,
    setup_code_required: bool,
    team_available: bool,
    mock: bool,
    key_management: bool,
    openai_admin: bool,
    csrf: Option<String>,
    user: Option<User>,
    models: Vec<Model>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    old_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

fn ok() -> Json<Value> {
    Json(json!({"ok": true}))
}

fn internal() -> crate::ApiError {
    error(500, "账号服务暂不可用")
}

fn validate_name(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    if !(1..=32).contains(&name.chars().count())
        || !name.chars().next().is_some_and(char::is_alphanumeric)
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(error(
            400,
            "用户名限 1 至 32 位，以字母、汉字或数字开头，可含点、横线和下划线",
        ));
    }
    Ok(name)
}

fn validate_password(password: &str) -> ApiResult<()> {
    if !(8..=128).contains(&password.chars().count()) || password.trim().is_empty() {
        return Err(error(400, "密码需要 8 至 128 个字符，且不能全为空格"));
    }
    Ok(())
}

fn throttle(state: &AppState, username: &str) -> ApiResult<()> {
    let name = format!("{}:{}", state.instance_id, username);
    #[cfg(not(test))]
    let allowed = {
        static WINDOW: Mutex<Option<passwords::LoginWindow>> = Mutex::new(None);
        WINDOW
            .lock()
            .map_err(|_| internal())?
            .get_or_insert_with(Default::default)
            .allow(&name, Instant::now())
    };
    // The test binary hosts many independent installations in one process.
    // Each simulated installation gets the same limits as a production process.
    #[cfg(test)]
    let allowed = {
        use std::{collections::HashMap, sync::LazyLock};
        static WINDOWS: LazyLock<Mutex<HashMap<String, passwords::LoginWindow>>> =
            LazyLock::new(|| Mutex::new(HashMap::new()));
        WINDOWS
            .lock()
            .map_err(|_| internal())?
            .entry(state.instance_id.clone())
            .or_default()
            .allow(&name, Instant::now())
    };
    if !allowed {
        return Err(error(429, "登录尝试过多，请稍等一分钟再试"));
    }
    Ok(())
}

fn cookie_name(state: &AppState) -> String {
    format!("baili_{}", state.instance_id)
}

fn cookie_value(state: &AppState, token: &str, seconds: i64) -> ApiResult<HeaderValue> {
    let secure = if std::env::var("BAILI_ORIGIN").is_ok_and(|v| v.starts_with("https://")) {
        "; Secure"
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "{}={token}; Path=/api; HttpOnly; SameSite=Strict; Max-Age={seconds}{secure}",
        cookie_name(state)
    ))
    .map_err(|_| internal())
}

fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

// Separate domains so a disclosed CSRF value cannot serve as a session credential.
fn csrf(token: &str) -> String {
    digest(&format!("csrf:{token}"))
}

fn token<'a>(state: &AppState, headers: &'a HeaderMap) -> Option<&'a str> {
    let expected = cookie_name(state);
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find_map(|(k, v)| (k == expected && v.len() == 64).then_some(v))
}

async fn resolve(conn: &mut SqliteConnection, token: &str) -> ApiResult<Option<User>> {
    let id: Option<String> =
        sqlx::query_scalar("SELECT user_id FROM sessions WHERE digest=? AND expires>unixepoch()")
            .bind(digest(token))
            .fetch_optional(&mut *conn)
            .await?;
    match id {
        Some(id) => Ok(users::user(conn, &id).await?.filter(|u| u.enabled)),
        None => Ok(None),
    }
}

async fn identity(
    state: &AppState,
    headers: &HeaderMap,
    write: bool,
    temporary: bool,
) -> ApiResult<User> {
    let expired = || error(401, "登录已过期或账号已停用，请重新登录");
    let token = token(state, headers).ok_or_else(expired)?;
    // Read the session and its current grants from one SQLite snapshot.
    let mut tx = state.db.begin().await?;
    let user = resolve(&mut tx, token).await?.ok_or_else(expired)?;
    tx.commit().await?;
    if write {
        let mut values = headers.get_all("x-csrf-token").iter();
        let supplied = values.next().map_or(&[][..], HeaderValue::as_bytes);
        if !bool::from(csrf(token).as_bytes().ct_eq(supplied)) || values.next().is_some() {
            return Err(error(403, "请求校验失败，请刷新后重试"));
        }
    }
    if !temporary && user.must_change {
        return Err(error(403, "请先更改临时密码"));
    }
    Ok(user)
}

pub async fn authorize(state: &AppState, headers: &HeaderMap) -> ApiResult<User> {
    identity(state, headers, true, false).await
}

fn snapshot(
    state: &AppState,
    initialized: bool,
    setup_code_required: bool,
    auth: Option<(User, &str)>,
) -> Session {
    let (user, csrf) = auth
        .map(|(mut user, t)| {
            user.key_bound |= user.role == "admin" && state.gateway.has_member_key(&user.id);
            (user, csrf(t))
        })
        .unzip();
    let key_management = user
        .as_ref()
        .is_some_and(|u| u.role == "admin" && !u.must_change)
        && state.gateway.vault.enabled();
    Session {
        instance_id: state.instance_id.clone(),
        initialized,
        setup_code_required: !initialized && setup_code_required,
        team_available: user.as_ref().is_some_and(|u| u.key_bound) && state.gateway.vault.enabled(),
        mock: state.gateway.is_mock(),
        key_management,
        openai_admin: key_management && state.gateway.platform.enabled(),
        csrf,
        user,
        models: state.gateway.models(),
    }
}

async fn session(
    State(state): State<AppState>,
    Extension(code): Extension<SetupCode>,
    headers: HeaderMap,
) -> ApiResult<Json<Session>> {
    let mut conn = state.db.acquire().await?;
    let auth = if let Some(token) = token(&state, &headers) {
        resolve(&mut conn, token).await?.map(|u| (u, token))
    } else {
        None
    };
    let initialized = auth.is_some() || initialized(&mut conn).await?;
    Ok(Json(snapshot(&state, initialized, code.required(), auth)))
}

async fn initialized(conn: &mut SqliteConnection) -> ApiResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users)")
        .fetch_one(conn)
        .await?)
}

async fn issue(
    state: &AppState,
    mut tx: sqlx::Transaction<'_, sqlx::Sqlite>,
    user_id: &str,
) -> ApiResult<Response> {
    let user = users::user(&mut tx, user_id).await?.ok_or_else(internal)?;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let cookie = cookie_value(state, &token, SESSION_SECONDS)?;
    sqlx::query("DELETE FROM sessions WHERE expires <= unixepoch()")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO sessions (digest,user_id,expires) VALUES (?,?,?)")
        .bind(digest(&token))
        .bind(user_id)
        .bind(Utc::now().timestamp() + SESSION_SECONDS)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        [(SET_COOKIE, cookie)],
        Json(snapshot(state, true, false, Some((user, &token)))),
    )
        .into_response())
}

async fn setup(
    State(state): State<AppState>,
    Extension(code): Extension<SetupCode>,
    headers: HeaderMap,
    Body(input): Body<Credentials>,
) -> ApiResult<Response> {
    code.verify(&headers)?;
    let already = || error(409, "管理员已经初始化，请直接登录");
    if initialized(&mut *state.db.acquire().await?).await? {
        return Err(already());
    }
    let username = validate_name(&input.username)?;
    validate_password(&input.password)?;
    throttle(&state, username)?;
    let hash = passwords::hash(input.password).await.ok_or_else(internal)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    if initialized(&mut tx).await? {
        return Err(already());
    }
    let id = Uuid::new_v4().to_string();
    let models: Vec<_> = state.gateway.models().into_iter().map(|m| m.id).collect();
    sqlx::query("INSERT INTO users (id,username,password_hash,role,must_change,models,search,images,budget_mode)
        VALUES (?,?,?,'admin',0,?,1,1,'platform')")
        .bind(&id).bind(username).bind(hash).bind(serde_json::to_string(&models).map_err(|_| internal())?)
        .execute(&mut *tx).await?;
    issue(&state, tx, &id).await
}

async fn login(
    State(state): State<AppState>,
    Body(input): Body<Credentials>,
) -> ApiResult<Response> {
    let denied = || error(401, "用户名或密码错误，或账号已停用");
    let username = validate_name(&input.username)?;
    throttle(&state, username)?;
    if input.password.len() > 512 {
        return Err(denied());
    }
    let row = sqlx::query("SELECT id,password_hash FROM users WHERE username=? AND enabled=1")
        .bind(username)
        .fetch_optional(&state.db)
        .await?;
    let Some(row) = row else {
        // Do equivalent password work for absent and disabled accounts.
        let _ = passwords::hash(input.password).await;
        return Err(denied());
    };
    let id: String = row.try_get("id")?;
    let hash: String = row.try_get("password_hash")?;
    if !passwords::verify(input.password, hash.clone()).await {
        return Err(denied());
    }
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    assert_current(&mut tx, &id, &hash).await?;
    issue(&state, tx, &id).await
}

async fn assert_current(conn: &mut SqliteConnection, id: &str, hash: &str) -> ApiResult<()> {
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND password_hash=? AND enabled=1)",
    )
    .bind(id)
    .bind(hash)
    .fetch_one(conn)
    .await?;
    if !valid {
        return Err(error(401, "账号状态已变更，请重新登录"));
    }
    Ok(())
}

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(_): Body<Empty>,
) -> ApiResult<Response> {
    identity(&state, &headers, true, true).await?;
    let session = token(&state, &headers).ok_or_else(internal)?;
    sqlx::query("DELETE FROM sessions WHERE digest=?")
        .bind(digest(session))
        .execute(&state.db)
        .await?;
    Ok(([(SET_COOKIE, cookie_value(&state, "", 0)?)], ok()).into_response())
}

async fn password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(input): Body<Change>,
) -> ApiResult<Response> {
    let user = identity(&state, &headers, true, true).await?;
    validate_password(&input.new_password)?;
    if input.old_password == input.new_password {
        return Err(error(400, "新密码不能与原密码相同"));
    }
    throttle(&state, &user.username)?;
    let old: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=?")
        .bind(&user.id)
        .fetch_one(&state.db)
        .await?;
    if !passwords::verify(input.old_password, old.clone()).await {
        return Err(error(400, "原密码错误"));
    }
    let hash = passwords::hash(input.new_password)
        .await
        .ok_or_else(internal)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    assert_current(&mut tx, &user.id, &old).await?;
    let current = token(&state, &headers).ok_or_else(internal)?;
    let fresh = resolve(&mut tx, current)
        .await?
        .ok_or_else(|| error(401, "请重新登录"))?;
    users::replace_password(&mut tx, &user.id, &hash, false, fresh.revision).await?;
    issue(&state, tx, &user.id).await
}
