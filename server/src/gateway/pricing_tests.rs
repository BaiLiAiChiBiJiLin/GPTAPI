use super::*;
use uuid::Uuid;

#[test]
fn quote_rounds_up_and_covers_maximum_output_and_highest_configured_input_tier() {
    let catalog = Catalog::load(include_str!("../../models.json")).unwrap();
    let entry = catalog.models.iter().find(|m| m.model.id == CHAT).unwrap();
    let mut body = json!({"max_output_tokens":8192,"input":[{}]});
    assert_eq!(entry.text_hold_micros(&body, 100), Some(4245));
    assert_eq!(entry.text_hold_micros(&body, 272000), Some(74416));
    let mut meter = Meter::default();
    let usage = json!({"input_tokens":273088,"input_tokens_details":{"cached_tokens":0,"cache_write_tokens":273088},"output_tokens":8192});
    entry.settle(&usage, &mut meter, 0);
    assert_eq!(meter.cost_micros, entry.text_hold_micros(&body, 272000));
    body["tools"] = json!([{"type":"web_search"}]);
    assert_eq!(entry.text_hold_micros(&body, 100), None);
}

async fn price_admin(state: &AppState) -> (TestApp, String) {
    let app = TestApp::from_state(state.clone()).await;
    let id: String=sqlx::query_scalar(
        "UPDATE users SET budget_mode='monthly',monthly_micros=1000000 WHERE role='admin' RETURNING id"
    ).fetch_one(&app.db).await.unwrap();
    (app, id)
}

async fn no_leaks(app: &TestApp) {
    let req = Request::get("/api/session")
        .header("host", "127.0.0.1")
        .header("cookie", &app.cookie)
        .body(Body::empty())
        .unwrap();
    let session = read(app.app.clone().oneshot(req).await.unwrap()).await;
    let json: Value = serde_json::from_str(&session).unwrap();
    assert_eq!(json["user"]["key_bound"], true);
    assert_eq!(json["team_available"], true);
    let bytes = app
        .db
        .acquire()
        .await
        .unwrap()
        .serialize(None)
        .await
        .unwrap();
    for value in [
        FIRST_KEY,
        SECOND_KEY,
        REJECTED_KEY,
        SECRET,
        "验证专属甲",
        "验证专属乙",
        "专属生图",
        "专属附件",
        PNG,
        "来自隔离的",
    ] {
        assert!(!session.contains(value));
        assert!(!bytes
            .windows(value.len())
            .any(|chunk| chunk == value.as_bytes()));
    }
}

#[tokio::test]
async fn monthly_admin_and_platform_member_route_distinct_keys_and_settle_actual_cost() {
    let state = mock_state(false).await;
    let (admin, a) = price_admin(&state).await;
    assign(&state, &a, FIRST_KEY).await;
    let account = json!({
        "username":"second","password":"mock_test_only",
        "models":[CHAT],"search":false,"images":false,
        "budget_mode":"platform","member_key":SECOND_KEY
    });
    let created = read(admin.call("/api/users", account, None, 200).await).await;
    assert!(!created.contains(SECOND_KEY));
    let b: String = sqlx::query_scalar("SELECT id FROM users WHERE username='second'")
        .fetch_one(&admin.db)
        .await
        .unwrap();
    let resp = admin
        .call(
            "/api/login",
            json!({"username":"second","password":"mock_test_only"}),
            None,
            200,
        )
        .await;
    let member = TestApp::with_session(admin.app.clone(), admin.db.clone(), resp).await;
    let changed = member
        .call(
            "/api/password",
            json!({"old_password":"mock_test_only","new_password":"changed_test_only"}),
            None,
            200,
        )
        .await;
    let member = TestApp::with_session(admin.app.clone(), admin.db.clone(), changed).await;
    for (app, question, id, mode) in [
        (&admin, "验证专属甲", a, "monthly"),
        (&member, "验证专属乙", b, "platform"),
    ] {
        let payload = chat(question);
        let answer = read(app.call("/api/chat", payload.clone(), None, 200).await).await;
        assert!(answer.contains(r#""type":"done""#));
        app.call("/api/chat", payload, None, 409).await;
        let (hold, cost, billing, stored_mode): (i64, i64, String, String) = sqlx::query_as(
            "SELECT hold_micros,cost_micros,billing_state,budget_mode FROM ledger WHERE user_id=?",
        )
        .bind(&id)
        .fetch_one(&app.db)
        .await
        .unwrap();
        if mode == "monthly" {
            assert!(hold > 4096);
        } else {
            assert_eq!(hold, 0);
        }
        assert_eq!(cost, 30);
        assert_eq!(billing, "settled");
        assert_eq!(stored_mode, mode);
        no_leaks(app).await;
    }
}

#[tokio::test]
async fn platform_only_records_usage_and_never_falls_back_or_exposes_provider_errors() {
    let state = mock_state(false).await;
    let app = TestApp::from_state(state.clone()).await;
    let id: String =
        sqlx::query_scalar("SELECT id FROM users WHERE role='admin' AND budget_mode='platform'")
            .fetch_one(&app.db)
            .await
            .unwrap();
    for (path, payload) in [
        ("/api/chat", chat("测试")),
        ("/api/images", image_request("测试")),
    ] {
        let message = read(app.call(path, payload, None, 403).await).await;
        assert!(message.contains("未绑定") && message.contains("成员与权限"));
    }
    assign(&state, &id, SECOND_KEY).await;
    let mut personal = chat("测试");
    personal["source"] = json!("personal");
    app.call("/api/chat", personal, Some(FIRST_KEY), 403).await;
    sqlx::query("UPDATE users SET search=0")
        .execute(&app.db)
        .await
        .unwrap();
    let mut search = chat("测试");
    search["search"] = json!(true);
    app.call("/api/chat", search, None, 403).await;
    let rejected = read(app.call("/api/chat", chat("平台限额"), None, 502).await).await;
    assert!(rejected.contains("限额") && rejected.contains("频率"));
    assert!(
        !rejected.contains(SECRET) && !rejected.contains(SECOND_KEY) && !rejected.contains("预留")
    );
    for _ in 0..2 {
        let body = read(app.call("/api/chat", chat("验证专属乙"), None, 200).await).await;
        assert!(body.contains(r#""type":"done""#));
    }
    let totals:(i64,i64,i64,i64)=sqlx::query_as(
        "SELECT count(*),sum(hold_micros),sum(cost_micros),sum(billing_state='pending') FROM ledger"
    ).fetch_one(&app.db).await.unwrap();
    assert_eq!(totals, (3, 0, 60, 1));
    no_leaks(&app).await;
}

fn image_request(prompt: &str) -> Value {
    json!({"request_id":Uuid::new_v4().to_string(),"model":IMAGE,"source":"team",
        "prompt":prompt,"quality":"medium","size":"1024x1024"})
}

#[tokio::test]
async fn dedicated_tools_dispatch_once_and_settle_without_persisting_inputs() {
    for mode in ["platform", "monthly"] {
        let state = mock_state(false).await;
        let (app, id) = price_admin(&state).await;
        assign(&state, &id, FIRST_KEY).await;
        sqlx::query("UPDATE users SET budget_mode=?")
            .bind(mode)
            .execute(&app.db)
            .await
            .unwrap();
        let mut p = chat("专属附件");
        p["search"] = json!(true);
        p["attachments"] = json!([
            {"name":"PRIVATE_LEDGER_MARKER.txt","mime":"text/plain","data":STANDARD.encode(SECRET)},
            {"name":"1.png","mime":"image/png","data":PNG},
            {"name":"2.pdf","mime":"application/pdf","data":STANDARD.encode("%PDF-test")}
        ]);
        let answer = read(app.call("/api/chat", p.clone(), None, 200).await).await;
        assert!(answer.contains("https://openai.com/") && answer.contains(r#""searches":1"#));
        assert!(answer.contains(r#""type":"done""#));
        app.call("/api/chat", p, None, 409).await;
        let image = image_request("专属生图");
        let response = read(app.call("/api/images", image.clone(), None, 200).await).await;
        let value: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(value["data"], PNG);
        assert!(value.get("warning").is_none());
        app.call("/api/images", image, None, 409).await;
        let rows:Vec<(i64,i64,i64,i64,String)>=sqlx::query_as(
            "SELECT searches,images,cost_micros,hold_micros,billing_state FROM ledger ORDER BY is_image"
        ).fetch_all(&app.db).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].0, rows[0].1, rows[0].2), (1, 0, 10030));
        assert_eq!((rows[1].0, rows[1].1, rows[1].2), (0, 1, 3050));
        for (_, _, cost, hold, billing) in rows {
            assert_eq!(billing, "settled");
            if mode == "monthly" {
                assert!(hold > cost)
            } else {
                assert_eq!(hold, 0)
            }
        }
        no_leaks(&app).await;
    }
}

#[tokio::test]
async fn unmetered_image_keeps_visible_result_and_reservation_for_review() {
    let state = mock_state(false).await;
    let (app, id) = price_admin(&state).await;
    assign(&state, &id, FIRST_KEY).await;
    let image = image_request("缺少统计");
    let response = read(app.call("/api/images", image.clone(), None, 200).await).await;
    let value: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(value["data"], PNG);
    assert!(value["warning"].as_str().unwrap().contains("待核对"));
    app.call("/api/images", image, None, 409).await;
    let (hold, cost, status): (i64, Option<i64>, String) =
        sqlx::query_as("SELECT hold_micros,cost_micros,billing_state FROM ledger")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert!(hold > 0 && cost.is_none() && status == "pending");
}

#[test]
fn monthly_quotes_include_tool_calls_binary_files_and_image_size() {
    let catalog = Catalog::load(include_str!("../../models.json")).unwrap();
    let entry = catalog.models.iter().find(|m| m.model.id == CHAT).unwrap();
    let mut body = json!({"input":[{"content":[]}],"max_output_tokens":8192});
    let quote = |b: &Value| {
        entry
            .hold_micros(b, b.to_string().len(), catalog.search_micros)
            .unwrap()
    };
    let base = quote(&body);
    body["tools"] = json!([{"type":"web_search"}]);
    body["max_tool_calls"] = json!(3);
    let search = quote(&body);
    assert!(search >= base + 3 * i64::from(catalog.search_micros));
    body["input"][0]["content"] =
        json!([{"type":"input_image","image_url":"data:image/png;base64,AAAA"}]);
    let vision = quote(&body);
    assert!(vision > search);
    body["input"][0]["content"][0]["image_url"] =
        json!(format!("data:image/png;base64,{}", "A".repeat(40_000)));
    assert_eq!(quote(&body), vision);
    body["input"][0]["content"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"input_file","file_data":"data:application/pdf;base64,AAAA"}));
    assert!(quote(&body) > vision);
    let image = catalog.models.iter().find(|m| m.model.id == IMAGE).unwrap();
    let mut p = json!({"n":1,"size":"1024x1024","quality":"low","prompt":"test"});
    let low = image.hold_micros(&p, 100, 0).unwrap();
    p["quality"] = json!("high");
    let high = image.hold_micros(&p, 100, 0).unwrap();
    p["size"] = json!("1536x1024");
    assert!(low < high && image.hold_micros(&p, 100, 0).unwrap() > high);
}

#[tokio::test]
async fn spend_limit_denials_release_once_but_ambiguous_429s_stay_pending() {
    let state = mock_state(false).await;
    let (app, id) = price_admin(&state).await;
    assign(&state, &id, FIRST_KEY).await;
    for (text, scope) in [
        ("Key限额", "专属 Key"),
        ("项目限额", "项目"),
        ("组织限额", "组织"),
        ("不明限流", ""),
        ("矛盾限流", ""),
    ] {
        let p = chat(text);
        let known = !scope.is_empty();
        let reply = read(
            app.call("/api/chat", p.clone(), None, if known { 429 } else { 502 })
                .await,
        )
        .await;
        assert!(!reply.contains(SECRET) && !reply.contains(SECOND_KEY));
        assert_eq!(reply.contains("待核对"), !known);
        assert_eq!(reply.contains("未计费"), known);
        assert!(reply.contains(scope));
        let (billing, cost): (String, Option<i64>) =
            sqlx::query_as("SELECT billing_state,cost_micros FROM ledger WHERE request_id=?")
                .bind(p["request_id"].as_str().unwrap())
                .fetch_one(&app.db)
                .await
                .unwrap();
        assert_eq!(billing, if known { "released" } else { "pending" });
        assert_eq!(cost, None);
        app.call("/api/chat", p, None, 409).await;
    }
    no_leaks(&app).await;
}

#[tokio::test]
async fn no_fallback_unauthorized_tools_and_insufficient_budget_do_not_dispatch() {
    let state = mock_state(false).await;
    let (app, id) = price_admin(&state).await;
    let missing = read(app.call("/api/chat", chat("问题"), None, 403).await).await;
    assert!(missing.contains("未绑定") && missing.contains("成员与权限"));
    assign(&state, &id, FIRST_KEY).await;
    let mut p = chat("问题");
    p["source"] = json!("personal");
    app.call("/api/chat", p, Some(SECOND_KEY), 403).await;
    app.call("/api/chat", chat("问题"), Some(SECOND_KEY), 403)
        .await;
    sqlx::query("UPDATE users SET search=0,images=0")
        .execute(&app.db)
        .await
        .unwrap();
    let mut p = chat("问题");
    p["search"] = json!(true);
    app.call("/api/chat", p, None, 403).await;
    let mut p = chat("问题");
    p["attachments"] = json!([{"mime":"image/png","name":"notes.png","data":"QQ=="}]);
    app.call("/api/chat", p, None, 400).await;
    let image = json!({"request_id":Uuid::new_v4().to_string(),"model":IMAGE,"source":"team",
        "prompt":"测试","quality":"medium","size":"1024x1024"});
    app.call("/api/images", image.clone(), None, 403).await;
    sqlx::query("UPDATE users SET monthly_micros=4096,search=1,images=1")
        .execute(&app.db)
        .await
        .unwrap();
    app.call("/api/chat", chat("验证专属甲"), None, 429).await;
    app.call("/api/images", image, None, 429).await;
    let mut p = chat("联网");
    p["search"] = json!(true);
    app.call("/api/chat", p, None, 429).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn unmetered_requests_hold_budget_but_metered_interruptions_settle() {
    let state = mock_state(false).await;
    let (app, id) = price_admin(&state).await;
    assign(&state, &id, FIRST_KEY).await;
    for (text, http, status) in [
        ("缺少统计", 200, "success"),
        ("断线", 200, "interrupted"),
        ("测试错误", 200, "failed"),
        ("上游拒绝", 502, "failed"),
        ("异常模型", 200, "success"),
        ("非标准计费", 200, "success"),
        ("已计量中断", 200, "interrupted"),
    ] {
        let p = chat(text);
        let reply = read(app.call("/api/chat", p.clone(), None, http).await).await;
        assert!(!reply.contains(SECRET) && !reply.contains(FIRST_KEY));
        assert!(!reply.contains(r#""type":"done""#));
        let (stored, billing, cost, hold): (String, String, Option<i64>, i64) = sqlx::query_as(
            "SELECT status,billing_state,cost_micros,hold_micros FROM ledger WHERE request_id=?",
        )
        .bind(p["request_id"].as_str().unwrap())
        .fetch_one(&app.db)
        .await
        .unwrap();
        assert_eq!(stored, status);
        assert!(hold > 0);
        if text == "已计量中断" {
            assert_eq!(billing, "settled");
            assert_eq!(cost, Some(30));
            assert!(!reply.contains("待核对"));
        } else {
            assert_eq!(billing, "pending");
            assert_eq!(cost, None);
            assert!(reply.contains("待核对"));
        }
        app.call("/api/chat", p, None, 409).await;
    }
    no_leaks(&app).await;
}

#[tokio::test]
async fn monthly_presend_failure_releases_but_dropped_stream_stays_pending() {
    let state = mock_state(false).await;
    let (mut app, id) = price_admin(&state).await;
    assign(&state, &id, FIRST_KEY).await;
    let mut fail = state.clone();
    fail.gateway.test_port = Some(0);
    app.app = crate::router(fail);
    let unsent = chat("未发出");
    app.call("/api/chat", unsent.clone(), None, 502).await;
    app.app = crate::router(state);
    app.call("/api/chat", unsent, None, 409).await;

    let sent = chat("慢");
    let mut stream = app
        .call("/api/chat", sent.clone(), None, 200)
        .await
        .into_body();
    assert!(stream.frame().await.unwrap().is_ok());
    drop(stream);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let states: Vec<String> = sqlx::query_scalar(
                "SELECT billing_state FROM ledger WHERE cost_micros IS NULL ORDER BY rowid",
            )
            .fetch_all(&app.db)
            .await
            .unwrap();
            if states == ["released", "pending"] {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    app.call("/api/chat", sent, None, 409).await;
}

#[tokio::test]
async fn ui_mock_streams_current_model_and_synthesizes_only_admin_key() {
    let state = mock_state(true).await;
    let app = TestApp::from_state(state.clone()).await;
    let id: String =
        sqlx::query_scalar("SELECT id FROM users WHERE role='admin' AND budget_mode='platform'")
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert!(state.gateway.is_mock());
    assert!(state.gateway.has_member_key(&id));
    let member = User {
        id: Uuid::new_v4().to_string(),
        role: "member".into(),
        ..User::default()
    };
    assert!(state
        .gateway
        .dedicated_key(&state.db, &member)
        .await
        .is_err());
    assert!(state
        .gateway
        .endpoint("responses")
        .starts_with("http://127.0.0.1:"));
    let mut p = chat("模拟测试");
    p["model"] = json!("gpt-5.4-mini");
    let reply = read(app.call("/api/chat", p, None, 200).await).await;
    assert!(reply.contains("当前模型：gpt-5.4-mini"));
    assert!(reply.matches(r#""type":"delta""#).count() > 2);
    assert!(reply.contains(r#""type":"done""#));
    no_leaks(&app).await;
}

#[tokio::test]
async fn default_catalog_dispatches_and_prices_each_alias_with_its_own_permissions() {
    // The fixture returns 120 input, 40 output, 20 cached (0 for Pro), and
    // one search where supported. Images consume 10 text and 100 output tokens.
    let expected = [
        ("gpt-6-luna", 10030),
        ("gpt-6.2-sol", 10602),
        ("gpt-6.3-astra", 12408),
        ("gpt-5.4-mini", 10257),
        ("gpt-6.1-terra", 10301),
        ("gpt-6.1-sol", 10602),
        ("gpt-6.2-astra", 12408),
        ("gpt-6-sol", 10604),
        ("gpt-6-astra", 13020),
        ("gpt-5.6-luna", 10068),
        ("gpt-5.6-terra", 10684),
        ("gpt-5.6-sol", 11710),
        ("gpt-5.5", 11710),
        ("gpt-5.4", 10855),
        ("gpt-5.4-pro", 20800),
        ("gpt-5.2", 739),
        ("gpt-5.2-pro", 9240),
        ("gpt-image-2.6-flare", 3050),
        ("gpt-image-2.6-sunburst", 3050),
        ("gpt-image-2.5-flare", 3050),
        ("gpt-image-2.5-sunburst", 3050),
    ];
    let state = mock_state(false).await;
    let models = state.gateway.models();
    assert_eq!(models.len(), expected.len());
    let (app, id) = price_admin(&state).await;
    assign(&state, &id, FIRST_KEY).await;
    sqlx::query("UPDATE users SET monthly_micros=100000000 WHERE role='admin'")
        .execute(&app.db)
        .await
        .unwrap();
    for (alias, expected_cost) in expected {
        let model = models.iter().find(|m| m.id == alias).unwrap();
        let image = alias.starts_with("gpt-image-");
        assert_eq!(model.kind, if image { "image" } else { "chat" });
        assert_eq!(model.files, !image);
        assert_eq!(model.vision, !image);
        assert_eq!(model.search, !image && !alias.starts_with("gpt-5.2"));
        let mut payload = if image {
            image_request("专属生图")
        } else {
            chat("专属附件")
        };
        payload["model"] = json!(alias);
        let request = payload["request_id"].as_str().unwrap().to_string();
        if image {
            let data = read(app.call("/api/images", payload, None, 200).await).await;
            let value: Value = serde_json::from_str(&data).unwrap();
            assert_eq!(value["data"], PNG);
            assert_eq!(value["model"], alias);
            assert!(value.get("warning").is_none());
        } else {
            payload["search"] = json!(true);
            if !model.search {
                app.call("/api/chat", payload.clone(), None, 403).await;
                payload["search"] = json!(false);
            }
            payload["attachments"] = json!([
                {"name":"notes.txt","mime":"text/plain","data":STANDARD.encode(SECRET)},
                {"name":"photo.png","mime":"image/png","data":PNG},
                {"name":"report.pdf","mime":"application/pdf","data":STANDARD.encode("%PDF-test")}
            ]);
            let data = read(app.call("/api/chat", payload, None, 200).await).await;
            assert!(
                data.contains(r#""type":"done""#) && data.contains(alias),
                "{alias}"
            );
            assert_eq!(data.contains("https://openai.com/"), model.search);
        }
        let row: (String, String, i64, i64, i64) = sqlx::query_as(
            "SELECT model,billing_state,hold_micros,cost_micros,searches FROM ledger WHERE request_id=?",
        )
        .bind(request)
        .fetch_one(&app.db)
        .await
        .unwrap();
        assert_eq!(row.0, alias);
        assert_eq!(row.1, "settled");
        assert!(row.2 >= row.3, "{alias}");
        assert_eq!(row.3, expected_cost, "{alias}");
        assert_eq!(row.4, i64::from(model.search));
    }
    no_leaks(&app).await;
}

#[tokio::test]
async fn loading_more_aliases_does_not_grant_them_to_existing_accounts() {
    let app = TestApp::new().await;
    sqlx::query("UPDATE users SET models=?")
        .bind(json!([CHAT, "gpt-6.2-sol", "gpt-6.3-astra", "gpt-5.4-mini", IMAGE]).to_string())
        .execute(&app.db)
        .await
        .unwrap();
    let mut text = chat("测试");
    text["model"] = json!("gpt-6.1-terra");
    app.call("/api/chat", text, None, 403).await;
    let mut image = image_request("测试");
    image["model"] = json!("gpt-image-2.6-sunburst");
    app.call("/api/images", image, None, 403).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let data = read(app.call("/api/chat", chat("验证专属甲"), None, 200).await).await;
    assert!(data.contains(r#""type":"done""#));
}

#[test]
fn expanded_catalog_prices_long_cache_writes_and_never_guesses_missing_rates() {
    let catalog = Catalog::load(include_str!("../../models.json")).unwrap();
    let entry = |id: &str| catalog.models.iter().find(|e| e.model.id == id).unwrap();
    let mut meter = Meter::default();
    let usage = json!({"input_tokens":300000,"output_tokens":2000,
        "input_tokens_details":{"cached_tokens":20000,"cache_write_tokens":100000}});
    entry("gpt-6.1-terra").settle(&usage, &mut meter, 0);
    // 180k ordinary, 20k read and 100k short-cache write, all at long rates.
    assert_eq!(meter.cost_micros, Some(627_000));
    entry("gpt-5.6-luna").settle(&usage, &mut meter, 0);
    assert_eq!(meter.cost_micros, Some(126_400));
    entry("gpt-5.5").settle(&usage, &mut meter, 0);
    assert_eq!(meter.cost_micros, None);
    let cached = json!({"input_tokens":120,"output_tokens":40,
        "input_tokens_details":{"cached_tokens":20}});
    for alias in ["gpt-5.4-pro", "gpt-5.2-pro"] {
        entry(alias).settle(&cached, &mut meter, 0);
        assert_eq!(meter.cost_micros, None);
    }
}
