use super::*;
use axum::{
    body::Body,
    extract::DefaultBodyLimit,
    http::{HeaderMap, Request, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use http_body_util::BodyExt;
use sqlx::SqlitePool;
use tokio::net::TcpListener;
use tower::ServiceExt;

#[path = "pricing_tests.rs"]
mod pricing;
#[path = "reasoning_tests.rs"]
mod reasoning;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const REJECTED_KEY: &str = "mock-invalid-member";
const SECRET: &str = "PRIVATE_LEDGER_MARKER";
const CHAT: &str = "gpt-6-luna";
const IMAGE: &str = "gpt-image-2.6-flare";
const FIRST_KEY: &str = "mock-unusable-member-A";
const SECOND_KEY: &str = "mock-unusable-member-B";

async fn upstream_chat(
    State(ui): State<bool>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if headers["authorization"] == format!("Bearer {REJECTED_KEY}") {
        return (StatusCode::UNAUTHORIZED, format!("{SECRET} {REJECTED_KEY}")).into_response();
    }
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    assert_eq!(body["service_tier"], "default");
    assert_eq!(body["max_output_tokens"], 8192);
    assert!(body.get("reasoning_effort").is_none());
    assert!(body.get("include").is_none());
    let model = &body["model"];
    let question = body["input"].as_array().unwrap().last().unwrap()["content"][0]["text"]
        .as_str()
        .unwrap_or("");
    if question == "平台限额" {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            format!("{SECRET} {SECOND_KEY}"),
        )
            .into_response();
    }
    let limit = match question {
        "Key限额" => json!({"code":"api_key_spend_limit_exceeded"}),
        "项目限额" => json!({"code":"project_spend_limit_exceeded"}),
        "组织限额" => json!({"type":"organization_spend_limit_exceeded"}),
        "不明限流" => json!({"code":"rate_limit_exceeded"}),
        "矛盾限流" => {
            json!({"code":"api_key_spend_limit_exceeded","usage":{"output_tokens":10}})
        }
        _ => Value::Null,
    };
    if !limit.is_null() {
        let mut body = json!({"error":limit});
        body["error"]["message"] = json!(format!("{SECRET} {SECOND_KEY}"));
        return (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
    }
    if !ui {
        match question {
            "验证默认推理" => assert!(body.get("reasoning").is_none()),
            "验证最大推理" | "推理达到上限" => {
                assert_eq!(body["reasoning"], json!({"effort":"max"}))
            }
            "验证关闭推理" => assert_eq!(body["reasoning"], json!({"effort":"none"})),
            _ => {}
        }
        let expected = match question {
            "验证专属甲" => Some(FIRST_KEY),
            "验证专属乙" => Some(SECOND_KEY),
            _ => None,
        };
        if expected.is_some_and(|key| headers["authorization"] != format!("Bearer {key}")) {
            return (StatusCode::UNAUTHORIZED, SECRET).into_response();
        }
        if question == "上游拒绝" {
            return (StatusCode::FORBIDDEN, format!("{SECRET} {FIRST_KEY}")).into_response();
        }
    }
    if matches!(question, SECRET | "专属附件") && !ui {
        assert_eq!(headers["authorization"], format!("Bearer {FIRST_KEY}"));
        let parts = &body["input"][0]["content"];
        assert!(body["instructions"].as_str().unwrap().contains(SECRET));
        assert!(parts[1]["text"].as_str().unwrap().contains(SECRET));
        assert_eq!(parts[2]["type"], "input_image");
        assert_eq!(
            parts[2]["image_url"],
            format!("data:image/png;base64,{PNG}")
        );
        assert_eq!(parts[3]["type"], "input_file");
        assert_eq!(parts[3]["filename"], "document.pdf");
        assert!(!body.to_string().contains("PRIVATE_LEDGER_MARKER.txt"));
    }
    let search = body.get("tools").is_some() && question != "未检索";
    let mut events = vec![json!({"type":"response.created","response":{"model":model}})];
    let mut output = vec![];
    let mut annotations = vec![];
    if matches!(question, "验证最大推理" | "推理达到上限") {
        // Deliberate privacy markers. None of these events or output items
        // should be present in the downstream stream or in the database.
        events.push(json!({"type":"response.reasoning_text.delta","delta":SECRET}));
        events.push(json!({"type":"response.reasoning_summary_text.delta","delta":SECRET}));
        output.push(json!({"type":"reasoning","summary":[{"type":"summary_text","text":SECRET}]}));
    }
    if search {
        assert_eq!(body["tools"][0]["type"], "web_search");
        assert_eq!(body["max_tool_calls"], 3);
        let item = json!({"type":"web_search_call","id":"ws_1","status":"completed"});
        events.push(json!({"type":"response.web_search_call.completed","item_id":"ws_1"}));
        events.push(json!({"type":"response.output_item.done","item":item}));
        output.push(item);
        annotations.push(json!({"type":"url_citation","title":"OpenAI","url":"https://openai.com/","start_index":0,"end_index":4}));
        annotations
            .push(json!({"type":"url_citation","title":"非法链接","url":"javascript:alert(1)"}));
    }
    let mut parts = vec![
        "本地测试",
        "流已连接。",
        "以下内容",
        "来自隔离的",
        "模拟上游。",
        "\n\n",
        "| 项目 | 结果 |\n",
        "|---|---|\n",
        "| 中文 | 正常 |\n",
        "\n",
        "```rust\n",
        "let n = 1;\n",
        "```",
    ];
    let model_text = format!("当前模型：{}\n\n", model.as_str().unwrap_or_default());
    let effort_text = body["reasoning"]["effort"]
        .as_str()
        .map(|e| format!("推理强度：{e}\n\n"));
    if ui {
        if let Some(label) = &effort_text {
            parts.insert(0, label);
        }
        parts.insert(0, &model_text);
    }
    if question == "推理达到上限" {
        parts.clear();
    }
    for text in &parts {
        events.push(json!({"type":"response.output_text.delta","delta":text}));
    }
    let mut usage = if question == "缺少统计" {
        Value::Null
    } else {
        // The Pro aliases do not advertise a cache-read price. Exercise their
        // normal uncached path without assuming a discount.
        let cached = if matches!(model.as_str(), Some("gpt-5.4-pro" | "gpt-5.2-pro")) {
            0
        } else {
            20
        };
        json!({"input_tokens":120,"output_tokens":40,"input_tokens_details":{"cached_tokens":cached}})
    };
    if question == "验证最大推理" {
        usage["output_tokens_details"] = json!({"reasoning_tokens":32});
    }
    output.push(json!({"type":"message","content":[
        {"type":"output_text","text":parts.join(""),"annotations":annotations}
    ]}));
    match question {
        "断线" => {}
        "推理达到上限" => events.push(json!({"type":"response.incomplete","response":{
            "model":model,"incomplete_details":{"reason":"max_output_tokens"},
            "usage":{"input_tokens":120,"input_tokens_details":{"cached_tokens":20},
                "output_tokens":8192,"output_tokens_details":{"reasoning_tokens":8192},"total_tokens":8312}
        }})),
        "测试错误" => events.push(json!({"type":"error","message":SECRET})),
        "已计量中断" => events.push(json!({"type":"response.incomplete","response":{
            "model":model,"usage":usage
        }})),
        "异常模型" => events.push(json!({"type":"response.completed","response":{
            "model":SECRET,"output":output,"usage":usage
        }})),
        "非标准计费" => events.push(json!({"type":"response.completed","response":{
            "model":model,"output":output,"usage":usage,"service_tier":"priority"
        }})),
        _ => events.push(json!({"type":"response.completed","response":{
            "model":model,"output":output,"usage":usage,"service_tier":"default"
        }})),
    }
    let delay = match question {
        "慢" => 650,
        _ if ui => 110,
        _ => 0,
    };
    let chunks = async_stream::stream! {
        for event in events {
            let data = format!(": keepalive\r\nevent: message\r\ndata: {event}\r\n\r\n").into_bytes();
            // Split inside a Chinese UTF-8 codepoint.
            let i = data.iter().position(|b| *b > 127).unwrap_or(0) + 1;
            yield Ok::<_, Infallible>(Bytes::copy_from_slice(&data[..i]));
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            yield Ok(Bytes::copy_from_slice(&data[i..]));
        }
    };
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(chunks),
    )
        .into_response()
}

async fn upstream_images(
    State(ui): State<bool>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert_eq!(body["n"], 1);
    assert_eq!(body["output_format"], "png");
    assert!(body.get("reasoning").is_none() && body.get("reasoning_effort").is_none());
    if !ui {
        assert_eq!(headers["authorization"], format!("Bearer {FIRST_KEY}"));
    }
    // The UI fixture shows a visible bundled sample instead of a single test pixel.
    let sample = if ui {
        STANDARD.encode(include_bytes!("../../../client/public/miku-chat.png"))
    } else {
        PNG.to_string()
    };
    if body["prompt"] == "缺少统计" {
        return Json(json!({"data":[{"b64_json":sample}]}));
    }
    Json(json!({"data":[{"b64_json":sample}],"usage":{
        "input_tokens":10,"input_tokens_details":{"text_tokens":10,"image_tokens":0},"output_tokens":100
    }}))
}

async fn mock_state(ui: bool) -> AppState {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock = Router::new()
        .route("/v1/responses", post(upstream_chat))
        .route("/v1/images/generations", post(upstream_images))
        .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
        .with_state(ui);
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let instance_id = accounts::init(&db).await.unwrap();
    let gateway = Gateway {
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap(),
        catalog: Arc::new(Catalog::load(include_str!("../../models.json")).unwrap()),
        vault: Arc::new(crate::vault::Vault::simulated()),
        platform: Arc::default(),
        test_port: Some(port),
        simulate_admin: ui,
    };
    AppState {
        db,
        gateway,
        instance_id,
    }
}

async fn assign(state: &AppState, id: &str, key: &str) {
    let mut connection = state.db.acquire().await.unwrap();
    state
        .gateway
        .vault
        .bind(&mut connection, id, key)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "手动启动隔离的本地联调服务"]
async fn mock_ui() {
    let app = crate::router(mock_state(true).await);
    let port = std::env::var("GPT_API_MOCK_PORT")
        .map_or(19151, |v| v.parse::<u16>().expect("无效的模拟端口"));
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    eprintln!(
        "GPT-API 测试环境 http://{}/ 仅用于本机测试，请勿使用真实凭据",
        listener.local_addr().unwrap()
    );
    axum::serve(listener, app).await.unwrap();
}

struct TestApp {
    app: Router,
    db: SqlitePool,
    cookie: String,
    csrf: String,
}

async fn read(response: Response) -> String {
    String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap()
}

impl TestApp {
    async fn new() -> Self {
        Self::with_bound_admin(mock_state(false).await, FIRST_KEY).await
    }

    async fn with_bound_admin(state: AppState, key: &str) -> Self {
        let app = Self::from_state(state.clone()).await;
        let id: String = sqlx::query_scalar(
            "SELECT id FROM users WHERE role='admin' AND budget_mode='platform'",
        )
        .fetch_one(&app.db)
        .await
        .unwrap();
        assign(&state, &id, key).await;
        app
    }

    async fn from_state(state: AppState) -> Self {
        let db = state.db.clone();
        let app = crate::router(state);
        let req = Request::post("/api/setup")
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"username":"mock","password":"mock_test_only"}).to_string(),
            ))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        Self::with_session(app, db, resp).await
    }

    async fn with_session(app: Router, db: SqlitePool, resp: Response) -> Self {
        assert_eq!(resp.status(), 200);
        let cookie = resp.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let session: Value = serde_json::from_str(&read(resp).await).unwrap();
        let csrf = session["csrf"].as_str().unwrap().to_string();
        Self {
            app,
            db,
            cookie,
            csrf,
        }
    }

    async fn call(&self, path: &str, data: Value, key: Option<&str>, expected: u16) -> Response {
        let mut req = Request::post(path)
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .header("cookie", &self.cookie)
            .header("x-csrf-token", &self.csrf);
        if let Some(key) = key {
            req = req.header("x-openai-key", key);
        }
        let resp = self
            .app
            .clone()
            .oneshot(req.body(Body::from(data.to_string())).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), expected);
        resp
    }
}

fn chat(text: &str) -> Value {
    json!({
        "request_id":uuid::Uuid::new_v4().to_string(),"source":"team","model":CHAT,
        "messages":[{"role":"user","content":text}],"search":false,
        "instructions":SECRET,"attachments":[]
    })
}

#[tokio::test]
async fn chat_stream_citations_cost_privacy_and_dedup() {
    let app = TestApp::new().await;
    let mut payload = chat(SECRET);
    payload["search"] = json!(true);
    payload["attachments"] = json!([
        {"name":"PRIVATE_LEDGER_MARKER.txt","mime":"text/plain","data":STANDARD.encode(SECRET)},
        {"name":"1.png","mime":"image/png","data":PNG},
        {"name":"2.pdf","mime":"application/pdf","data":STANDARD.encode("%PDF-test")}
    ]);
    let body = read(app.call("/api/chat", payload.clone(), None, 200).await).await;
    assert!(body.contains("本地测试") && body.contains("https://openai.com/"));
    assert!(!body.contains("javascript:") && !body.contains(SECRET));
    assert!(body.contains(r#""searches":1"#) && body.contains(r#""type":"done""#));
    app.call("/api/chat", payload, None, 409).await;
    let cost: (i64, i64, i64, String) =
        sqlx::query_as("SELECT searches, cached_tokens, cost_micros, source FROM ledger")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(cost, (1, 20, 10030, "team".into()));
    let data: String =
        sqlx::query_scalar("SELECT group_concat(sql) FROM sqlite_schema WHERE type='table'")
            .fetch_one(&app.db)
            .await
            .unwrap();
    for bad in [
        "prompt",
        "attachment",
        "filename",
        "api_key",
        "authorization",
        "content",
    ] {
        assert!(!data.to_lowercase().contains(bad));
    }
    let bytes = app
        .db
        .acquire()
        .await
        .unwrap()
        .serialize(None)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"SQLite format 3"));
    for private in [
        SECRET,
        &STANDARD.encode(SECRET),
        PNG,
        FIRST_KEY,
        "mock_test_only",
        "本地测试",
        "https://openai.com/",
        &app.csrf,
        app.cookie.split_once('=').unwrap().1,
    ] {
        assert!(!bytes
            .windows(private.len())
            .any(|chunk| chunk == private.as_bytes()));
    }
}

#[tokio::test]
async fn platform_connection_failure_releases_and_prevents_duplicate_dispatch() {
    let state = mock_state(false).await;
    let mut unreachable = state.clone();
    // Port zero cannot connect to any service. Do not probe a fixed port.
    unreachable.gateway.test_port = Some(0);
    let mut app = TestApp::with_bound_admin(unreachable, FIRST_KEY).await;
    let payload = chat("验证专属甲");
    app.call("/api/chat", payload.clone(), None, 502).await;
    let row: (String, i64, Option<i64>) =
        sqlx::query_as("SELECT billing_state,hold_micros,cost_micros FROM ledger")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(row, ("released".into(), 0, None));
    app.app = crate::router(state);
    app.call("/api/chat", payload, None, 409).await;
    let answer = read(app.call("/api/chat", chat("验证专属甲"), None, 200).await).await;
    assert!(answer.contains("本地测试"));
}

#[tokio::test]
async fn rate_update_only_changes_future_settlements() {
    let mut state = mock_state(false).await;
    let mut app = TestApp::with_bound_admin(state.clone(), FIRST_KEY).await;
    let old_version = state.gateway.catalog.version.clone();
    read(app.call("/api/chat", chat("第一次"), None, 200).await).await;
    let mut amended: Value = serde_json::from_str(include_str!("../../models.json")).unwrap();
    amended["version"] = json!("replacement");
    let entry = amended["models"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == CHAT)
        .unwrap();
    entry["rates"]["output"] = json!(1000);
    state.gateway.catalog = Arc::new(Catalog::load(&amended.to_string()).unwrap());
    app.app = crate::router(state);
    read(app.call("/api/chat", chat("第二次"), None, 200).await).await;
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT price_version,cost_micros FROM ledger ORDER BY rowid")
            .fetch_all(&app.db)
            .await
            .unwrap();
    assert_eq!(rows, vec![(old_version, 30), ("replacement".into(), 50)]);
}

#[tokio::test]
async fn revoked_bound_key_never_falls_back_or_returns_raw_errors() {
    let app = TestApp::with_bound_admin(mock_state(false).await, REJECTED_KEY).await;
    let payload = chat("验证专属甲");
    let error = read(app.call("/api/chat", payload.clone(), None, 502).await).await;
    assert!(error.contains("专属 Key") && error.contains("待核对"));
    assert!(!error.contains(SECRET) && !error.contains(REJECTED_KEY));
    app.call("/api/chat", payload, None, 409).await;
    let row: (i64, String, String, String, Option<i64>) =
        sqlx::query_as("SELECT count(*), source, status, billing_state, cost_micros FROM ledger")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(
        row,
        (1, "team".into(), "failed".into(), "pending".into(), None)
    );
}

#[tokio::test]
async fn generation_rejects_client_credentials_and_non_team_sources_before_reservation() {
    let app = TestApp::new().await;
    let image = json!({
        "request_id":uuid::Uuid::new_v4().to_string(),"source":"team","model":IMAGE,
        "prompt":"一张图片","size":"1024x1024","quality":"medium"
    });
    for (path, payload) in [("/api/chat", chat("验证专属甲")), ("/api/images", image)] {
        for source in ["personal", "shared", "TEAM", ""] {
            let mut invalid = payload.clone();
            invalid["source"] = json!(source);
            app.call(path, invalid, None, 403).await;
        }
        let mut missing = payload.clone();
        missing.as_object_mut().unwrap().remove("source");
        app.call(path, missing, None, 400).await;
        let mut embedded_key = payload.clone();
        embedded_key["member_key"] = json!(SECOND_KEY);
        app.call(path, embedded_key, None, 400).await;
        for header in [
            "X-OpenAI-Key",
            "X-OpenAI-API-Key",
            "X-API-Key",
            "Authorization",
        ] {
            let request = Request::post(path)
                .header("host", "127.0.0.1")
                .header("content-type", "application/json")
                .header("cookie", &app.cookie)
                .header("x-csrf-token", &app.csrf)
                .header(header, SECOND_KEY)
                .body(Body::from(payload.to_string()))
                .unwrap();
            let response = app.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), 403);
            let message = read(response).await;
            assert!(!message.contains(SECOND_KEY) && !message.contains(FIRST_KEY));
        }
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn unknown_usage_search_off_and_truncated_stream() {
    let app = TestApp::new().await;
    for text in ["断线", "测试错误", "缺少统计", "未检索"] {
        let mut payload = chat(text);
        payload["search"] = json!(text == "未检索");
        let body = read(app.call("/api/chat", payload, None, 200).await).await;
        assert!(body.contains("本地测试") && !body.contains(SECRET));
        assert_eq!(body.contains(r#""type":"done""#), text == "未检索");
        assert_eq!(body.contains(r#""type":"error""#), text != "未检索");
        assert_eq!(body.contains("待核对"), text != "未检索");
        assert!(!body.contains(r#""searches":1"#));
    }
    let rows: Vec<(String, Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT status, input_tokens, cost_micros FROM ledger ORDER BY rowid")
            .fetch_all(&app.db)
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![
            ("interrupted".into(), None, None),
            ("failed".into(), None, None),
            ("success".into(), None, None),
            ("success".into(), Some(120), Some(30)),
        ]
    );
}

#[tokio::test]
async fn dropping_stream_cancels_and_settles_once() {
    let app = TestApp::new().await;
    let payload = chat("慢");
    let mut stream = app
        .call("/api/chat", payload.clone(), None, 200)
        .await
        .into_body();
    assert!(stream.frame().await.unwrap().is_ok());
    drop(stream);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let interrupted: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM ledger WHERE status='interrupted' AND cost_micros IS NULL",
            )
            .fetch_one(&app.db)
            .await
            .unwrap();
            if interrupted == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    app.call("/api/chat", payload, None, 409).await;
}

#[tokio::test]
async fn image_output_and_price_are_server_controlled() {
    let app = TestApp::new().await;
    let mut image = json!({
        "request_id":uuid::Uuid::new_v4().to_string(),"source":"team","model":IMAGE,
        "prompt":"一张图片","size":"1024x1024","quality":"invalid"
    });
    app.call("/api/images", image.clone(), None, 400).await;
    image["quality"] = json!("medium");
    let data: Value =
        serde_json::from_str(&read(app.call("/api/images", image, None, 200).await).await).unwrap();
    assert_eq!(data["data"], PNG);
    assert_eq!(data["mime"], "image/png");
    let row: (i64, i64, i64, String) =
        sqlx::query_as("SELECT count(*), images, cost_micros, source FROM ledger")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(row, (1, 1, 3050, "team".into()));
}

#[tokio::test]
async fn denied_tool_model_and_attachment_requests_create_no_ledger_entries() {
    let app = TestApp::new().await;
    sqlx::query("UPDATE users SET search=0, images=0, models=?")
        .bind(json!([CHAT, IMAGE]).to_string())
        .execute(&app.db)
        .await
        .unwrap();
    let mut payload = chat("问题");
    payload["search"] = json!(true);
    app.call("/api/chat", payload.clone(), None, 403).await;
    app.call(
        "/api/images",
        json!({"request_id":payload["request_id"],
            "source":"team","model":IMAGE,"prompt":"测试","size":"1024x1024","quality":"high"
        }),
        None,
        403,
    )
    .await;
    payload["search"] = json!(false);
    payload["model"] = json!("gpt-5.4-mini");
    app.call("/api/chat", payload.clone(), None, 403).await;
    payload["model"] = json!(CHAT);
    for (name, mime, data) in [
        ("fake.png", "image/png", STANDARD.encode("wrong")),
        (
            "path/wrong.pdf",
            "application/pdf",
            STANDARD.encode("%PDF-file"),
        ),
        ("doc.txt", "text/plain", STANDARD.encode([0xff, 0xf0])),
        ("fake.txt", "text/csv", STANDARD.encode("1,2")),
        ("empty.txt", "text/plain", String::new()),
    ] {
        payload["attachments"] = json!([{"name":name,"mime":mime,"data":data}]);
        app.call("/api/chat", payload.clone(), None, 400).await;
    }
    payload["attachments"] = json!(vec![
        json!({"name":"1.png","mime":"image/png","data":PNG});
        5
    ]);
    app.call("/api/chat", payload.clone(), None, 400).await;
    payload["attachments"] = json!([]);
    payload["cost_micros"] = json!(0);
    app.call("/api/chat", payload, None, 400).await;
    let mut oversized = chat("测试");
    oversized["attachments"] = json!([{
        "name":"1.txt","mime":"text/plain","data":STANDARD.encode(vec![b'a';8*1024*1024+1])
    }]);
    app.call("/api/chat", oversized, None, 413).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn cost_tiers_and_missing_usage() {
    let catalog = Catalog::load(include_str!("../../models.json")).unwrap();
    let lunar = catalog
        .models
        .iter()
        .find(|entry| entry.model.id == CHAT)
        .unwrap();
    let mut meter = Meter::default();
    let mut usage = json!({
        "input_tokens": 272000, "input_tokens_details":{"cached_tokens": 2000,"cache_write_tokens":2000},
        "output_tokens": 10000
    });
    lunar.settle(&usage, &mut meter, 10000);
    assert_eq!(meter.cost_micros, Some(32070));
    meter.actual_model = Some(format!("{CHAT}-unknown"));
    lunar.settle(&usage, &mut meter, 10000);
    assert_eq!(meter.cost_micros, None);
    meter.actual_model = Some(format!("{CHAT}-2026-09-22"));
    usage["input_tokens"] = json!(272001);
    lunar.settle(&usage, &mut meter, 10000);
    assert_eq!(meter.cost_micros, Some(61640));
    usage["input_tokens"] = json!(1);
    lunar.settle(&usage, &mut meter, 10000);
    assert_eq!(meter.cost_micros, None);
    lunar.settle(&Value::Null, &mut meter, 10000);
    assert_eq!(meter.cost_micros, None);
    assert_eq!(meter.input_tokens, None);
}
