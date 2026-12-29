use super::*;

const ALL: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
const LOW_TO_MAX: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const NONE_TO_XHIGH: &[&str] = &["none", "low", "medium", "high", "xhigh"];
const PRO: &[&str] = &["medium", "high", "xhigh"];

#[tokio::test]
async fn session_and_outbound_payload_agree_on_each_model_effort() {
    let app = TestApp::new().await;
    let req = Request::get("/api/session")
        .header("host", "127.0.0.1")
        .header("cookie", &app.cookie)
        .body(Body::empty())
        .unwrap();
    let session: Value =
        serde_json::from_str(&read(app.app.oneshot(req).await.unwrap()).await).unwrap();
    let models = session["models"].as_array().unwrap();
    assert_eq!(models.len(), 21);
    for wire in models {
        let model: Model = serde_json::from_value(wire.clone()).unwrap();
        let expected: &[&str] = match model.id.as_str() {
            "gpt-6-luna" | "gpt-6.1-terra" | "gpt-6-sol" | "gpt-5.6-luna" | "gpt-5.6-terra"
            | "gpt-5.6-sol" => ALL,
            "gpt-6.3-astra" | "gpt-6.2-sol" | "gpt-6.2-astra" | "gpt-6.1-sol" | "gpt-6-astra" => {
                LOW_TO_MAX
            }
            "gpt-5.5" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5.2" => NONE_TO_XHIGH,
            "gpt-5.4-pro" | "gpt-5.2-pro" => PRO,
            _ if model.kind == "image" => &[],
            _ => panic!("unexpected model"),
        };
        assert_eq!(wire["reasoning_efforts"], json!(expected), "{}", model.id);
        if model.kind == "image" {
            continue;
        }
        let mut input = chat("测试");
        input["model"] = json!(model.id);
        let user = User::default();
        let default: Chat = serde_json::from_value(input.clone()).unwrap();
        let base = default.prepare(&model, &user).unwrap();
        assert!(base.get("reasoning").is_none());
        assert_eq!(base["max_output_tokens"], 8192);
        assert_eq!(base["store"], false);
        for &effort in ALL {
            input["reasoning_effort"] = json!(effort);
            let parsed: Chat = serde_json::from_value(input.clone()).unwrap();
            let prepared = parsed.prepare(&model, &user);
            if expected.contains(&effort) {
                let mut wanted = base.clone();
                wanted["reasoning"] = json!({"effort":effort});
                assert_eq!(prepared.unwrap(), wanted);
            } else {
                assert_eq!(prepared.unwrap_err().0, StatusCode::BAD_REQUEST);
            }
        }
    }
}

#[test]
fn old_catalog_omits_overrides_and_invalid_config_is_rejected() {
    let mut catalog = json!({"version":"v1","models":[{
        "id":"custom","kind":"chat","label":"Custom","files":false,"vision":false,"search":false
    }]});
    let entry = Catalog::load(&catalog.to_string())
        .unwrap()
        .models
        .remove(0);
    assert!(entry.model.reasoning_efforts.is_empty());
    let mut input = chat("测试");
    input["reasoning_effort"] = json!("medium");
    let parsed: Chat = serde_json::from_value(input).unwrap();
    assert!(parsed.prepare(&entry.model, &User::default()).is_err());
    for invalid in [
        json!(["ultra"]),
        json!(["high", "low"]),
        json!(["low", "low"]),
        json!([""]),
    ] {
        catalog["models"][0]["reasoning_efforts"] = invalid;
        assert!(Catalog::load(&catalog.to_string()).is_err());
    }
    catalog["models"][0]["reasoning_efforts"] = json!(["low", "high"]);
    assert!(Catalog::load(&catalog.to_string()).is_ok());
    catalog["models"][0]["kind"] = json!("image");
    assert!(Catalog::load(&catalog.to_string()).is_err());
}

#[tokio::test]
async fn invalid_effort_or_unapproved_model_never_reserves_or_dispatches() {
    let app = TestApp::new().await;
    for (id, value) in [
        ("gpt-6.3-astra", json!("none")),
        ("gpt-6.2-sol", json!("none")),
        ("gpt-5.4-pro", json!("low")),
        ("gpt-5.4-mini", json!("max")),
        (CHAT, json!("ultra")),
        (CHAT, json!("minimal")),
        (CHAT, json!("HIGH")),
        (CHAT, json!("")),
        (CHAT, json!(null)),
        (CHAT, json!(true)),
        (CHAT, json!({"effort":"high"})),
    ] {
        let mut p = chat("测试");
        p["model"] = json!(id);
        p["reasoning_effort"] = value;
        app.call("/api/chat", p, None, 400).await;
    }
    for (name, value) in [
        ("reasoning", json!({"effort":"max","summary":"auto"})),
        ("include", json!(["reasoning.encrypted_content"])),
        ("max_output_tokens", json!(100000)),
    ] {
        let mut p = chat("测试");
        p[name] = value;
        app.call("/api/chat", p, None, 400).await;
    }
    let image = json!({"model":IMAGE,"source":"team","request_id":uuid::Uuid::new_v4().to_string(),
        "prompt":"测试","size":"1024x1024","quality":"medium","reasoning_effort":"low"});
    app.call("/api/images", image, None, 400).await;
    sqlx::query("UPDATE users SET models='[]'")
        .execute(&app.db)
        .await
        .unwrap();
    let mut p = chat("测试");
    p["reasoning_effort"] = json!("low");
    app.call("/api/chat", p, None, 403).await;
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ledger")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn reasoning_stays_private_and_is_billed_once_within_original_output_budget() {
    let app = TestApp::new().await;
    sqlx::query("UPDATE users SET budget_mode='monthly', monthly_micros=1000000")
        .execute(&app.db)
        .await
        .unwrap();
    for (question, effort) in [
        ("验证默认推理", None),
        ("验证关闭推理", Some("none")),
        ("验证最大推理", Some("max")),
        ("推理达到上限", Some("max")),
    ] {
        let mut p = chat(question);
        if let Some(level) = effort {
            p["reasoning_effort"] = json!(level);
        }
        let capped = question == "推理达到上限";
        let data = read(app.call("/api/chat", p.clone(), None, 200).await).await;
        assert!(!data.contains(SECRET) && !data.contains("reasoning"));
        assert_eq!(data.contains(r#""type":"delta""#), !capped);
        assert_eq!(data.contains(r#""type":"done""#), !capped);
        assert_eq!(data.contains("输出上限"), capped);
        assert!(!data.contains("待核对"));
        app.call("/api/chat", p.clone(), None, 409).await;
        let (hold, output, cost, billing): (i64, i64, i64, String) = sqlx::query_as(
            "SELECT hold_micros,output_tokens,cost_micros,billing_state FROM ledger WHERE request_id=?",
        ).bind(p["request_id"].as_str().unwrap()).fetch_one(&app.db).await.unwrap();
        assert_eq!(billing, "settled");
        assert!((4096..4500).contains(&hold));
        assert_eq!((output, cost), if capped { (8192, 4106) } else { (40, 30) });
    }
    let bytes = app
        .db
        .acquire()
        .await
        .unwrap()
        .serialize(None)
        .await
        .unwrap();
    assert!(!bytes.windows(SECRET.len()).any(|b| b == SECRET.as_bytes()));
}

#[test]
fn contradictory_reasoning_usage_requires_review() {
    let catalog = Catalog::load(include_str!("../../models.json")).unwrap();
    let entry = catalog.models.iter().find(|m| m.model.id == CHAT).unwrap();
    let mut meter = Meter::default();
    let usage = json!({"input_tokens":120,"input_tokens_details":{"cached_tokens":20},
        "output_tokens":40,"output_tokens_details":{"reasoning_tokens":41}});
    entry.settle(&usage, &mut meter, 0);
    assert_eq!(meter.cost_micros, None);
}
