use axum::{
    extract::{DefaultBodyLimit, Request},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{path::PathBuf, time::Duration};

pub mod accounts;
pub mod gateway;
mod openai_admin;
pub mod startup;
mod vault;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub gateway: gateway::Gateway,
    pub instance_id: String,
}

#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);
pub type ApiResult<T> = Result<T, ApiError>;
pub fn error(status: u16, msg: impl Into<String>) -> ApiError {
    ApiError(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        msg.into(),
    )
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"error":self.1}))).into_response()
    }
}
impl From<sqlx::Error> for ApiError {
    fn from(_: sqlx::Error) -> Self {
        error(500, "无法访问本机数据库，请检查存储空间或稍后重试")
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for ApiError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub vision: bool,
    pub files: bool,
    pub search: bool,
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub revision: i64,
    pub username: String,
    pub role: String,
    pub enabled: bool,
    pub must_change: bool,
    pub used: i64,
    pub image_used: i64,
    pub budget_mode: String,
    pub monthly_micros: i64,
    pub spent_micros: i64,
    pub held_micros: i64,
    pub pending_micros: i64,
    pub pending_count: i64,
    pub available_micros: i64,
    pub key_bound: bool,
    pub models: Vec<String>,
    #[serde(default)]
    pub operations: Vec<String>,
    pub search: bool,
    pub images: bool,
}
#[derive(Default, Clone, Debug)]
pub struct Meter {
    pub input_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub searches: i64,
    pub images: i64,
    pub cost_micros: Option<i64>,
    pub price_version: String,
    pub actual_model: Option<String>,
}

#[derive(rust_embed::RustEmbed)]
#[folder = "../client/dist/"]
struct Public;

async fn assets(uri: axum::http::Uri) -> Response {
    let path = match uri.path() {
        "/" => "index.html",
        other => other.trim_start_matches('/'),
    };
    match Public::get(path) {
        Some(file) => (
            [(
                header::CONTENT_TYPE,
                mime_guess::from_path(path).first_or_octet_stream().as_ref(),
            )],
            file.data,
        )
            .into_response(),
        None if path == "index.html" => (
            StatusCode::SERVICE_UNAVAILABLE,
            "请先在 client 中执行 npm run build 后重新编译 Rust 服务。",
        )
            .into_response(),
        None => error(404, "找不到该资源").into_response(),
    }
}

#[derive(Clone)]
enum Site {
    Loopback,
    Https(String),
    Invalid,
}

impl Site {
    fn from_env() -> Self {
        match std::env::var("BAILI_ORIGIN") {
            Err(std::env::VarError::NotPresent) => Self::Loopback,
            Ok(value) => Self::parse(&value),
            Err(std::env::VarError::NotUnicode(_)) => Self::Invalid,
        }
    }

    fn parse(value: &str) -> Self {
        if value.is_empty() {
            return Self::Loopback;
        }
        let value = value.strip_suffix('/').unwrap_or(value);
        let Ok(parsed) = url::Url::parse(value) else {
            return Self::Invalid;
        };
        if !value.starts_with("https://") || !parsed.has_host() || parsed.port() == Some(0) {
            return Self::Invalid;
        }
        // A deployment config names exactly one origin, with no credentials,
        // paths, queries, fragments, whitespace or ambiguous host encodings.
        let origin = parsed.origin().ascii_serialization();
        if value.eq_ignore_ascii_case(&origin)
            || (parsed.port().is_none() && value.eq_ignore_ascii_case(&format!("{origin}:443")))
        {
            Self::Https(origin)
        } else {
            Self::Invalid
        }
    }
}

fn allowed(req: &Request, site: &Site, setup_code_required: bool) -> bool {
    let headers = req.headers();
    let mut hosts = headers.get_all(header::HOST).iter();
    let Some(host) = hosts.next().and_then(|s| s.to_str().ok()) else {
        return false;
    };
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    if hosts.next().is_some()
        || host.contains('@')
        || req.uri().authority().is_some_and(|a| a != &authority)
        || authority.port_u16() == Some(0)
        || (authority.port_u16().is_none() && host != authority.host())
    {
        return false;
    }

    let origin = match site {
        Site::Invalid => return false,
        Site::Loopback => {
            if !matches!(authority.host(), "127.0.0.1" | "localhost" | "[::1]") {
                return false;
            }
            format!("http://{}", host.strip_suffix(":80").unwrap_or(host))
        }
        Site::Https(expected) => {
            // Require the proxy to preserve the public Host including custom
            // ports. Never accept a forwarded host as a substitute for it.
            let origin = format!("https://{}", host.strip_suffix(":443").unwrap_or(host));
            if !expected.eq_ignore_ascii_case(&origin)
                || (!setup_code_required && req.uri().path() == "/api/setup")
                || headers
                    .get_all("x-forwarded-proto")
                    .iter()
                    .any(|p| p != "https")
            {
                return false;
            }
            expected.clone()
        }
    };
    let mut origins = headers.get_all(header::ORIGIN).iter();
    match origins.next() {
        Some(value) if value.as_bytes() != origin.as_bytes() || origins.next().is_some() => {
            return false
        }
        // Only the native redemption endpoint authenticates with a single-use
        // proof instead of browser credentials. Host checks still apply.
        None if matches!(site, Site::Https(_))
            && req.method() == axum::http::Method::POST
            && req.uri().path() != "/api/operations/redeem" =>
        {
            return false
        }
        _ => {}
    }
    if req.uri().path().starts_with("/api/") {
        if headers
            .get("sec-fetch-site")
            .is_some_and(|h| h != "same-origin" && h != "none")
        {
            return false;
        }
        if req.method() == axum::http::Method::POST
            && !headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.split(';').next() == Some("application/json"))
        {
            return false;
        }
    }
    true
}

pub fn router(state: AppState) -> Router {
    let site = Site::from_env();
    let code = accounts::SetupCode::from_env();
    let setup_code_required = code.required();
    Router::new().merge(accounts::routes_with_setup(code)).merge(gateway::routes()).fallback(assets)
        .layer(DefaultBodyLimit::max(16*1024*1024))
        .layer(middleware::from_fn(move |req:Request,next:Next|{
            let ok=allowed(&req,&site,setup_code_required);
            async move {
                if !ok{return error(403,"请通过受信任的同源地址访问").into_response()}
                let mut res=next.run(req).await;
                let h=res.headers_mut();
                h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                h.insert(header::X_CONTENT_TYPE_OPTIONS,HeaderValue::from_static("nosniff"));
                h.insert(header::REFERRER_POLICY,HeaderValue::from_static("no-referrer"));
                h.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data: blob:; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
                h.insert("x-accel-buffering", HeaderValue::from_static("no"));
                res
            }
        })).with_state(state)
}

pub async fn database(path: PathBuf) -> anyhow::Result<SqlitePool> {
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10));
    Ok(SqlitePoolOptions::new()
        .max_connections(6)
        .connect_with(options)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn req(host: &str, origin: &str, path: &str) -> Request {
        Request::builder()
            .uri(path)
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .body(axum::body::Body::empty())
            .unwrap()
    }
    #[test]
    fn reject_cross_origin_and_remote_setup() {
        let public = Site::parse("https://team.example");
        assert!(!allowed(
            &req("127.0.0.1:9151", "https://other.example", "/api/session"),
            &Site::Loopback,
            false
        ));
        assert!(!allowed(
            &req("other.example", "https://other.example", "/"),
            &public,
            false
        ));
        assert!(!allowed(
            &req("team.example", "https://team.example", "/api/setup"),
            &public,
            false
        ));
        assert!(allowed(
            &req("team.example", "https://team.example", "/api/login"),
            &public,
            false
        ));
        assert!(allowed(
            &req("127.0.0.1:9151", "http://127.0.0.1:9151", "/api/setup"),
            &Site::Loopback,
            false
        ));
    }

    #[test]
    fn trusted_proxy_must_preserve_exact_https_origin() {
        let origin = "https://192.0.2.27:8443";
        let site = Site::parse(origin);
        let mut setup = req("192.0.2.27:8443", origin, "/api/setup");
        *setup.method_mut() = axum::http::Method::POST;
        setup.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        assert!(allowed(&setup, &site, true));
        assert!(!allowed(&setup, &site, false));
        assert!(!allowed(&setup, &Site::Loopback, true));
        assert!(!allowed(
            &req("127.0.0.1:9151", "http://127.0.0.1:9151", "/api/session"),
            &site,
            true
        ));
        assert!(!allowed(
            &req("192.0.2.27", origin, "/api/session"),
            &site,
            true
        ));
        assert!(!allowed(
            &req("192.0.2.27:8443", "http://192.0.2.27:8443", "/api/session"),
            &site,
            true
        ));
        setup
            .headers_mut()
            .insert("x-forwarded-proto", HeaderValue::from_static("http"));
        assert!(!allowed(&setup, &site, true));
        setup
            .headers_mut()
            .insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(allowed(&setup, &site, true));
        setup
            .headers_mut()
            .append(header::ORIGIN, HeaderValue::from_static(origin));
        assert!(!allowed(&setup, &site, true));
        setup.headers_mut().remove(header::ORIGIN);
        assert!(!allowed(&setup, &site, true));
        setup
            .headers_mut()
            .insert(header::ORIGIN, HeaderValue::from_static(origin));
        setup
            .headers_mut()
            .append(header::HOST, HeaderValue::from_static("other.example"));
        assert!(!allowed(&setup, &site, true));
        let canonical = Site::parse("https://TEAM.example:443/");
        assert!(allowed(
            &req("team.example:443", "https://team.example", "/api/login"),
            &canonical,
            true
        ));
        assert!(allowed(
            &req("team.example", "https://team.example", "/api/login"),
            &canonical,
            true
        ));
    }

    #[test]
    fn only_native_redemption_allows_https_post_without_origin() {
        let site = Site::parse("https://team.example");
        for (path, native) in [
            ("/api/operations/redeem", true),
            ("/api/operations/redeem/", false),
            ("/api/operations/authorize", false),
            ("/api/users", false),
        ] {
            let mut post = Request::builder()
                .method("POST")
                .uri(path)
                .header(header::HOST, "team.example")
                .header(header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(allowed(&post, &site, false), native);
            post.headers_mut()
                .insert(header::HOST, HeaderValue::from_static("other.example"));
            assert!(!allowed(&post, &site, false));
        }
    }

    #[test]
    fn malformed_site_never_falls_back_to_local() {
        let local = req("localhost:9151", "http://localhost:9151", "/api/setup");
        for origin in [
            " ",
            "http://team.example",
            "https://team.example:0",
            "https://team.example:65536",
            "https://team.example/path",
            "https://team.example#fragment",
            "https://user@team.example",
            "https://team.example/?query",
            "https://team.example:9151:443",
        ] {
            let site = Site::parse(origin);
            assert!(matches!(site, Site::Invalid));
            assert!(!allowed(&local, &site, true));
        }
        assert!(allowed(&local, &Site::parse(""), false));
    }
}
