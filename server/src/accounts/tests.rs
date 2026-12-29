use super::*;
use crate::{gateway::Gateway, Meter};
use axum::body::Body as HttpBody;
use http_body_util::BodyExt;
use tower::ServiceExt;

mod managed;
mod openai_keys;
mod operation_grants;

async fn app(db: SqlitePool) -> AppState {
    let instance_id = init(&db).await.unwrap();
    AppState {
        db,
        instance_id,
        gateway: Gateway::new().unwrap(),
    }
}

async fn memory() -> AppState {
    app(sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap())
    .await
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

async fn call(
    s: &AppState,
    h: &HeaderMap,
    path: &str,
    payload: Value,
    status: u16,
) -> (HeaderMap, Value) {
    let mut req = Request::builder()
        .uri(format!("/api/{path}"))
        .method(if payload.is_null() { "GET" } else { "POST" })
        .header("content-type", "application/json")
        .body(HttpBody::from(payload.to_string()))
        .unwrap();
    req.headers_mut().extend(h.clone());
    let res = routes().with_state(s.clone()).oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    let data = body.collect().await.unwrap().to_bytes();
    assert_eq!(
        parts.status.as_u16(),
        status,
        "unexpected status for {path}, error: {:?}",
        serde_json::from_slice::<Value>(&data)
            .ok()
            .and_then(|v| v.get("error").cloned())
    );
    let value = if path.starts_with("usage.csv") && status == 200 {
        Value::String(String::from_utf8(data.to_vec()).unwrap())
    } else {
        serde_json::from_slice::<Value>(&data).unwrap()
    };
    let mut headers = HeaderMap::new();
    if let Some(csrf) = value.get("csrf").and_then(|v| v.as_str()) {
        if let Some(cookie) = parts.headers.get(SET_COOKIE) {
            let cookie = cookie.to_str().unwrap();
            assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
            headers.insert(COOKIE, cookie.split(';').next().unwrap().parse().unwrap());
            headers.insert("x-csrf-token", csrf.parse().unwrap());
        }
    }
    (headers, value)
}

async fn admin(s: &AppState) -> (HeaderMap, User) {
    let creds = json!({"username":"管理员","password":"pass-code-test-123"});
    let (h, data) = call(s, &HeaderMap::new(), "setup", creds, 200).await;
    let user = serde_json::from_value(data["user"].clone()).unwrap();
    (h, user)
}

#[test]
fn setup_code_rejects_malformed_configuration_and_duplicate_headers() {
    let code = "f0".repeat(24);
    let mut headers = HeaderMap::new();
    headers.insert("x-setup-code", code.parse().unwrap());
    assert!(!SetupCode::parse("").required());
    for invalid in [
        " ".to_string(),
        code.to_uppercase(),
        code[..47].to_string(),
        "y".repeat(48),
        format!("{code} "),
        format!("{code}f"),
    ] {
        let guard = SetupCode::parse(&invalid);
        assert!(guard.required());
        assert_eq!(guard.verify(&headers).unwrap_err().0, 503);
    }
    let guard = SetupCode::parse(&code);
    assert!(guard.verify(&headers).is_ok());
    assert_eq!(guard.verify(&HeaderMap::new()).unwrap_err().0, 403);
    headers.append("x-setup-code", code.parse().unwrap());
    assert_eq!(guard.verify(&headers).unwrap_err().0, 403);
}

#[tokio::test]
async fn upgrade_keeps_existing_accounts_and_instance() {
    use sqlx::migrate::Migrate;
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    {
        let mut conn = db.acquire().await.unwrap();
        conn.ensure_migrations_table().await.unwrap();
        conn.apply(sqlx::migrate!("./migrations").iter().next().unwrap())
            .await
            .unwrap();
        sqlx::query("INSERT INTO instance VALUES(1,'existing-instance')")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO users (id, username, password_hash, role, must_change, quota, image_quota, models, search, images)
          VALUES ('original-id','原管理员','test-only','admin',0,67,2,'[]',1,0)")
          .execute(&mut *conn).await.unwrap();
    }
    assert_eq!(init(&db).await.unwrap(), "existing-instance");
    let user = users::user(&mut db.acquire().await.unwrap(), "original-id")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user.username, "原管理员");
    assert_eq!(user.operations, operation_grants::ALL);
    assert_eq!(user.budget_mode, "platform");
    assert_eq!(user.revision, 2);
}

#[tokio::test]
async fn simultaneous_admin_sessions_cannot_overwrite_changes() {
    let temp = tempfile::tempdir().unwrap();
    let s = app(crate::database(temp.path().join("members.sqlite"))
        .await
        .unwrap())
    .await;
    let (left, owner) = admin(&s).await;
    let (right, _) = call(
        &s,
        &HeaderMap::new(),
        "login",
        json!({"username":"管理员","password":"pass-code-test-123"}),
        200,
    )
    .await;
    call(
        &s,
        &left,
        "users",
        json!({
            "username":"member","password":"test-only-pass","member_key":"mock-concurrent-member","budget_mode":"monthly","monthly_micros":10,
            "models":owner.models,"search":false,"images":false
        }),
        200,
    )
    .await;
    let (_, first) = call(&s, &right, "users", Value::Null, 200).await;
    let member = &first[1];
    let uri = format!("users/{}", member["id"].as_str().unwrap());
    let mut edit = json!({
        "monthly_micros":11,"enabled":true,"search":true,"images":false,"models":owner.models
    });
    call(&s, &left, &uri, edit.clone(), 400).await;
    edit["revision"] = member["revision"].clone();
    let submit = |header: &HeaderMap, amount| {
        let mut body = edit.clone();
        body["monthly_micros"] = json!(amount);
        let mut request = Request::builder()
            .uri(format!("/api/{uri}"))
            .method("POST")
            .header("content-type", "application/json")
            .body(HttpBody::from(body.to_string()))
            .unwrap();
        request.headers_mut().extend(header.clone());
        routes().with_state(s.clone()).oneshot(request)
    };
    let (a, b) = tokio::join!(submit(&left, 11), submit(&right, 13));
    let winner = match (a.unwrap().status().as_u16(), b.unwrap().status().as_u16()) {
        (200, 409) => 11,
        (409, 200) => 13,
        statuses => panic!("unexpected concurrent revisions: {statuses:?}"),
    };
    let (_, after) = call(&s, &right, "users", Value::Null, 200).await;
    assert_eq!(after[1]["monthly_micros"], winner);
    assert_eq!(after[1]["revision"], 2);
    edit["revision"] = after[1]["revision"].clone();
    edit["monthly_micros"] = json!(23);
    call(&s, &right, &uri, edit, 200).await;
    let (_, final_state) = call(&s, &left, "users", Value::Null, 200).await;
    assert_eq!(final_state[1]["revision"], 3);
    assert_eq!(final_state[1]["monthly_micros"], 23);
    s.db.close().await;
}

#[tokio::test]
async fn unbound_owner_can_manage_permissions_and_count_fields_are_rejected() {
    let s = memory().await;
    let (admin, owner) = admin(&s).await;
    assert_eq!(owner.budget_mode, "platform");
    assert!(!owner.key_bound);
    let uri = format!("users/{}", owner.id);
    let mut settings = json!({
        "enabled":true, "revision":owner.revision, "models":owner.models,
        "images":true, "search":false, "budget_mode":"platform"
    });
    let mut employee = json!({
        "username":"new-user","password":"test-only-credential","models":owner.models,
        "images":true,"search":true,"member_key":"mock-dedicated-user-01"
    });
    for (field, value) in [
        ("budget_mode", json!("count")),
        ("quota", json!(1000)),
        ("image_quota", json!(20)),
    ] {
        let mut invalid = settings.clone();
        invalid[field] = value.clone();
        call(&s, &admin, &uri, invalid, 400).await;
        employee[field] = value;
        call(&s, &admin, "users", employee.clone(), 400).await;
        employee.as_object_mut().unwrap().remove(field);
    }
    call(&s, &admin, &uri, settings.clone(), 200).await;
    let (_, updated) = call(&s, &admin, "session", Value::Null, 200).await;
    assert_eq!(updated["user"]["search"], false);
    assert_eq!(updated["team_available"], false);
    assert_eq!(updated["user"]["budget_mode"], "platform");
    assert!(updated["user"].get("quota").is_none());
    assert!(updated["user"].get("image_quota").is_none());
    call(&s, &admin, "users", employee, 200).await;
    let (_, roster) = call(&s, &admin, "users", Value::Null, 200).await;
    assert_eq!(roster[1]["budget_mode"], "platform");
    settings["revision"] = updated["user"]["revision"].clone();
    settings["member_key"] = json!("mock-dedicated-owner-02");
    call(&s, &admin, &uri, settings, 200).await;
    let (_, bound) = call(&s, &admin, "session", Value::Null, 200).await;
    assert_eq!(bound["team_available"], true);
    assert_eq!(bound["user"]["key_bound"], true);
}

#[tokio::test]
async fn concurrent_setup_can_only_create_one_admin() {
    let s = memory().await;
    let setup = |name: &'static str| {
        let router = routes().with_state(s.clone());
        let req = Request::builder()
            .uri("/api/setup")
            .method("POST")
            .header("content-type", "application/json")
            .body(HttpBody::from(
                json!({"username":name,"password":"new-test-password"}).to_string(),
            ))
            .unwrap();
        router.oneshot(req)
    };
    let (a, b) = tokio::join!(setup("Alpha"), setup("Beta"));
    let mut statuses = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role='admin'")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn setup_session_csrf_revocation_expiry() {
    let s = memory().await;
    let empty = HeaderMap::new();
    let (_, before) = call(&s, &empty, "session", Value::Null, 200).await;
    assert_eq!(before["initialized"], false);
    let creds = json!({"username":"户主","password":"one-test-password"});
    let (h, session) = call(&s, &empty, "setup", creds.clone(), 200).await;
    call(&s, &empty, "setup", creds.clone(), 409).await;
    assert_eq!(session["user"]["role"], "admin");
    assert!(session["user"].get("password_hash").is_none());
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$"));
    let mut wrong = h.clone();
    wrong.remove("x-csrf-token");
    assert_eq!(authorize(&s, &wrong).await.unwrap_err().0, 403);
    assert!(authorize(&s, &h).await.is_ok());
    call(&s, &wrong, "logout", json!({}), 403).await;
    call(&s, &h, "logout", json!({}), 200).await;
    assert_eq!(authorize(&s, &h).await.unwrap_err().0, 401);
    let (second, _) = call(&s, &empty, "login", creds, 200).await;
    sqlx::query("UPDATE sessions SET expires=unixepoch()-1")
        .execute(&s.db)
        .await
        .unwrap();
    assert_eq!(authorize(&s, &second).await.unwrap_err().0, 401);
}

#[tokio::test]
async fn isolated_test_installations_enforce_the_same_login_limits() {
    let first = memory().await;
    let second = memory().await;
    for _ in 0..8 {
        throttle(&first, "member").unwrap();
    }
    assert_eq!(throttle(&first, "MEMBER").unwrap_err().0, 429);
    for i in 0..52 {
        throttle(&first, &format!("staff{i}")).unwrap();
    }
    assert_eq!(throttle(&first, "other").unwrap_err().0, 429);
    throttle(&second, "member").unwrap();
}

#[tokio::test]
async fn member_password_role_and_disable() {
    let s = memory().await;
    let (admin, owner) = admin(&s).await;
    let create = json!({"username":"member01", "password":"temporary-123", "member_key":"mock-admin-member-01",
        "models":owner.models,"search":false,"images":false});
    let mut escalation = create.clone();
    escalation["role"] = json!("admin");
    call(&s, &admin, "users", escalation, 400).await;
    call(&s, &admin, "users", create.clone(), 200).await;
    let (temp, data) = call(
        &s,
        &HeaderMap::new(),
        "login",
        json!({"username":"MeMbEr01","password":"temporary-123"}),
        200,
    )
    .await;
    let uri = format!("users/{}", data["user"]["id"].as_str().unwrap());
    assert_eq!(data["user"]["must_change"], true);
    assert_eq!(data["user"]["revision"], 1);
    assert_eq!(authorize(&s, &temp).await.unwrap_err().0, 403);
    call(&s, &temp, "usage", Value::Null, 403).await;
    let (member, data) = call(
        &s,
        &temp,
        "password",
        json!({"old_password":"temporary-123","new_password":"my-new-test-password"}),
        200,
    )
    .await;
    assert_eq!(data["user"]["must_change"], false);
    assert_eq!(data["user"]["revision"], 2);
    assert_eq!(authorize(&s, &temp).await.unwrap_err().0, 401);
    assert_eq!(authorize(&s, &member).await.unwrap().role, "member");
    call(&s, &member, "users", Value::Null, 403).await;
    call(&s, &member, "users", create, 403).await;
    call(&s, &member, "usage.csv", Value::Null, 403).await;
    call(
        &s,
        &member,
        &format!("usage?user_id={}", owner.id),
        Value::Null,
        403,
    )
    .await;
    let rid = id();
    reserve(&s.db, &owner, &rid, &owner.models[0], "team", false)
        .await
        .unwrap();
    forwarded(&s.db, &owner.id, &rid).await.unwrap();
    let (_, usage) = call(&s, &member, "usage", Value::Null, 200).await;
    assert_eq!(usage["rows"], json!([]));
    // Request IDs are unique per user. A collision across accounts is harmless.
    let actor = authorize(&s, &member).await.unwrap();
    reserve(&s.db, &actor, &rid, &actor.models[0], "team", false)
        .await
        .unwrap();
    forwarded(&s.db, &actor.id, &rid).await.unwrap();
    finish(&s.db, &actor.id, &rid, "failed", Meter::default())
        .await
        .unwrap();
    let (_, usage) = call(&s, &member, "usage", Value::Null, 200).await;
    assert_eq!(usage["rows"].as_array().unwrap().len(), 1);
    assert_eq!(usage["rows"][0]["user_id"], actor.id);
    assert_eq!(usage["rows"][0]["source"], "team");
    let (_, all) = call(&s, &admin, "usage", Value::Null, 200).await;
    assert_eq!(all["rows"].as_array().unwrap().len(), 2);
    // A member may have just replaced the temporary password on another device.
    // A stale reset must not revoke that member's fresh session or replace its password.
    call(
        &s,
        &admin,
        &format!("{uri}/reset"),
        json!({"password":"stale-temporary-456", "revision":1}),
        409,
    )
    .await;
    assert_eq!(authorize(&s, &member).await.unwrap().revision, 2);
    call(
        &s,
        &admin,
        &format!("{uri}/reset"),
        json!({"password":"next-temporary-456","revision":data["user"]["revision"]}),
        200,
    )
    .await;
    assert_eq!(authorize(&s, &member).await.unwrap_err().0, 401);
    let creds = json!({"username":"member01","password":"next-temporary-456"});
    let (reset, info) = call(&s, &HeaderMap::new(), "login", creds.clone(), 200).await;
    assert_eq!(info["user"]["must_change"], true);
    assert_eq!(info["user"]["revision"], 3);
    let mut edit = json!({"enabled":false,
        "models":[],"search":false,"images":false,"revision":info["user"]["revision"]});
    call(&s, &admin, &uri, edit.clone(), 200).await;
    call(&s, &HeaderMap::new(), "login", creds, 401).await;
    edit["enabled"] = json!(true);
    edit["revision"] = json!(4);
    call(&s, &admin, &uri, edit, 200).await;
    assert_eq!(authorize(&s, &reset).await.unwrap_err().0, 401);
}

#[tokio::test]
async fn platform_requests_ignore_counts_and_block_replay_across_months() {
    let temp = tempfile::tempdir().unwrap();
    let s = app(crate::database(temp.path().join("accounts.sqlite"))
        .await
        .unwrap())
    .await;
    let (_, u) = admin(&s).await;
    let (db, m) = (&s.db, &u.models[0]);
    let (a, b) = (id(), id());
    let end = Some("2024-12-31".parse().unwrap());
    let start = Some("2025-01-01".parse().unwrap());
    let (x, y) = tokio::join!(
        ledger::reserve_on(db, &u, &a, m, "team", false, end),
        ledger::reserve_on(db, &u, &b, m, "team", true, end)
    );
    x.unwrap();
    y.unwrap();
    forwarded(db, &u.id, &a).await.unwrap();
    finish(db, &u.id, &a, "interrupted", Meter::default())
        .await
        .unwrap();
    assert_eq!(
        ledger::reserve_on(db, &u, &a.to_uppercase(), m, "team", false, start)
            .await
            .unwrap_err()
            .0,
        409
    );
    ledger::reserve_on(db, &u, &id(), m, "team", false, start)
        .await
        .unwrap();
    s.db.close().await;
}

#[tokio::test]
async fn immutable_cost_csv_recovery_and_missing_usage() {
    let s = memory().await;
    let (h, u) = admin(&s).await;
    let (db, m) = (&s.db, &u.models[0]);
    let (a, b, c, d) = (id(), id(), id(), id());
    for req in [&a, &b, &c, &d] {
        reserve(db, &u, req, m, "team", false).await.unwrap();
        if req != &d {
            forwarded(db, &u.id, req).await.unwrap();
        }
    }
    let meter = Meter {
        input_tokens: Some(10),
        cached_tokens: Some(2),
        output_tokens: Some(4),
        searches: 1,
        images: 0,
        cost_micros: Some(200),
        price_version: "v1".into(),
        actual_model: Some("=unsafe".into()),
    };
    finish(db, &u.id, &a, "success", meter.clone())
        .await
        .unwrap();
    finish(
        db,
        &u.id,
        &a,
        "failed",
        Meter {
            cost_micros: Some(900),
            price_version: "v2".into(),
            ..meter
        },
    )
    .await
    .unwrap();
    finish(db, &u.id, &b, "failed", Meter::default())
        .await
        .unwrap();
    assert_eq!(init(db).await.unwrap(), s.instance_id);
    let (_, info) = call(&s, &h, "session", Value::Null, 200).await;
    assert_eq!(info["user"]["used"], 3);
    let (_, report) = call(&s, &h, "usage?source=team", Value::Null, 200).await;
    let rows = report["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let known = rows
        .iter()
        .find(|row| row["price_version"] == "v1")
        .unwrap();
    assert_eq!(known["cost_micros"], 200);
    assert_eq!(known["failed"], 0);
    assert_eq!(known["input_tokens"], 10);
    let unknown = rows
        .iter()
        .find(|row| row["price_version"] == "unknown")
        .unwrap();
    assert_eq!(unknown["unknown"], 2);
    assert_eq!(unknown["missing_usage"], 2);
    assert_eq!(unknown["failed"], 1);
    assert_eq!(unknown["interrupted"], 1);
    let (_, empty) = call(&s, &h, "usage?source=personal", Value::Null, 200).await;
    assert_eq!(empty["rows"], json!([]));
    let (_, csv) = call(&s, &h, "usage.csv", Value::Null, 200).await;
    assert!(csv.as_str().unwrap().contains("'=unsafe"));
    let mut reader = csv::Reader::from_reader(csv.as_str().unwrap().as_bytes());
    let missing = reader
        .records()
        .map(Result::unwrap)
        .find(|r| &r[15] == "2")
        .unwrap();
    assert!(missing[8].is_empty() && missing[13].is_empty());
    call(
        &s,
        &h,
        "usage?from=2024-01-02&to=2024-01-01",
        Value::Null,
        400,
    )
    .await;
    call(&s, &h, "usage?source=not-a-charge", Value::Null, 400).await;
    assert_eq!(
        reserve(db, &u, &d, m, "team", false).await.unwrap_err().0,
        409
    );
    let d = id();
    reserve(db, &u, &d, m, "team", false).await.unwrap();
    forwarded(db, &u.id, &d).await.unwrap();
    finish(db, &u.id, &d, "released", Meter::default())
        .await
        .unwrap();
    let (_, info) = call(&s, &h, "session", Value::Null, 200).await;
    assert_eq!(info["user"]["used"], 3);
}
