use super::*;
use axum::http::StatusCode;

const ALICE: &str = "mock-platform-private-alice-001";
const BOB: &str = "mock-platform-private-bob-002";
const NEW_KEY: &str = "mock-platform-private-replacement-003";

fn no_secrets(data: &Value) {
    let text = data.to_string();
    for key in [ALICE, BOB, NEW_KEY] {
        assert!(!text.contains(key), "raw employee credential in response");
    }
}

async fn employee(s: &AppState, admin: &HeaderMap, name: &str, key: &str) -> User {
    let input = json!({
        "username":name,"password":"temporary-employee",
        "budget_mode":"platform","member_key":key,"models":[],"search":false,"images":false
    });
    let (_, created) = call(s, admin, "users", input, 200).await;
    no_secrets(&created);
    let (_, users) = call(s, admin, "users", Value::Null, 200).await;
    no_secrets(&users);
    let row = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == name)
        .unwrap();
    serde_json::from_value(row.clone()).unwrap()
}

async fn second_admin(s: &AppState) -> HeaderMap {
    let body = json!({"username":"管理员","password":"pass-code-test-123"});
    call(s, &HeaderMap::new(), "login", body, 200).await.0
}

// Only a successful JSON response or a client error is acceptable. A missing
// route or a server failure must not masquerade as an authorization denial.
async fn post(
    s: &AppState,
    headers: &HeaderMap,
    user: &User,
    action: &str,
    body: Value,
) -> Option<Value> {
    let mut request = Request::builder()
        .uri(format!("/api/users/{}/openai-key/{action}", user.id))
        .method("POST")
        .header("content-type", "application/json")
        .body(HttpBody::from(body.to_string()))
        .unwrap();
    request.headers_mut().extend(headers.clone());
    let response = routes()
        .with_state(s.clone())
        .oneshot(request)
        .await
        .unwrap();
    let (parts, body_bytes) = response.into_parts();
    let bytes = body_bytes.collect().await.unwrap().to_bytes();
    let data: Value = serde_json::from_slice(&bytes).expect("expected JSON from key management");
    no_secrets(&data);
    if let Some(ticket) = body["ticket"].as_str() {
        assert!(
            !data.to_string().contains(ticket),
            "ticket echoed in response"
        );
    }
    if parts.status == StatusCode::OK {
        return Some(data);
    }
    assert!(
        parts.status.is_client_error(),
        "{action} returned {}",
        parts.status
    );
    None
}

async fn inspect(s: &AppState, admin: &HeaderMap, user: &User, expected: Option<i64>) -> Value {
    let query = json!({"revision":user.revision});
    let result = post(s, admin, user, "inspect", query)
        .await
        .expect("inspection failed");
    assert!(result["name"].is_string() && result["key_id"].is_string());
    assert!(result["active"] == true && result["enforcing"] == false);
    assert_eq!(result.get("expires_at"), Some(&Value::Null));
    assert_eq!(result.get("limit_cents"), Some(&json!(expected)));
    assert!(result["ticket"].as_str().is_some_and(|s| !s.is_empty()));
    result["ticket"].clone()
}

async fn apply(
    s: &AppState,
    headers: &HeaderMap,
    user: &User,
    ticket: &Value,
    mut patch: Value,
) -> bool {
    patch["ticket"] = ticket.clone();
    patch["revision"] = json!(user.revision);
    let Some(reply) = post(s, headers, user, "apply", patch).await else {
        return false;
    };
    assert!(reply == json!({"ok":true}));
    true
}

#[tokio::test]
async fn concurrent_apply_is_single_use_and_invalidates_other_sessions_old_tickets() {
    let s = memory().await;
    let (admin, _) = admin(&s).await;
    let user = employee(&s, &admin, "alice", ALICE).await;
    let other = second_admin(&s).await;
    let stale = inspect(&s, &other, &user, None).await;
    let ticket = inspect(&s, &admin, &user, None).await;
    assert!(ticket != stale);
    let (a, b) = tokio::join!(
        apply(&s, &admin, &user, &ticket, json!({"limit_cents":2500})),
        apply(&s, &admin, &user, &ticket, json!({"limit_cents":5000})),
    );
    assert_ne!(a, b);
    let limit = if a { 2500 } else { 5000 };
    let audit: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),sum(limit_cents),sum(outcome='accepted') FROM openai_key_audit WHERE member_id=?"
    ).bind(&user.id).fetch_one(&s.db).await.unwrap();
    assert_eq!(audit, (1, limit, 1));
    let clear = json!({"limit_cents":null});
    assert!(!apply(&s, &admin, &user, &ticket, clear.clone()).await);
    assert!(!apply(&s, &other, &user, &stale, clear.clone()).await);
    // Fresh reads keep using the original account revision. Omitting the
    // limit changes permissions only, while an explicit null removes it.
    for preset in ["responses", "model_requests", "read_only"] {
        let next = inspect(&s, &other, &user, Some(limit)).await;
        assert!(apply(&s, &other, &user, &next, json!({"permissions":preset})).await);
    }
    let next = inspect(&s, &admin, &user, Some(limit)).await;
    assert!(apply(&s, &admin, &user, &next, clear).await);
    inspect(&s, &other, &user, None).await;
    let (_, roster) = call(&s, &admin, "users", Value::Null, 200).await;
    assert_eq!(roster[1]["revision"], user.revision);
}

#[tokio::test]
async fn only_the_issuing_admin_session_can_apply_to_the_inspected_member() {
    let s = memory().await;
    let (admin, _) = admin(&s).await;
    let alice = employee(&s, &admin, "alice", ALICE).await;
    let bob = employee(&s, &admin, "bob", BOB).await;
    let edit = json!({"limit_cents":123});
    assert_eq!(alice.revision, bob.revision);
    let ticket = inspect(&s, &admin, &alice, None).await;
    assert!(!apply(&s, &admin, &bob, &ticket, edit.clone()).await);
    inspect(&s, &admin, &bob, None).await;
    let other = second_admin(&s).await;
    let ticket = inspect(&s, &admin, &alice, None).await;
    assert!(!apply(&s, &other, &alice, &ticket, edit.clone()).await);

    let login = json!({"username":"bob","password":"temporary-employee"});
    let (temp, _) = call(&s, &HeaderMap::new(), "login", login, 200).await;
    let change =
        json!({"old_password":"temporary-employee","new_password":"new-employee-password"});
    let (member, _) = call(&s, &temp, "password", change, 200).await;
    for (session, expected) in [(&admin, true), (&member, false)] {
        let (_, meta) = call(&s, session, "session", Value::Null, 200).await;
        no_secrets(&meta);
        assert_eq!(meta["openai_admin"], expected);
    }
    let mut no_csrf = admin.clone();
    no_csrf.remove("x-csrf-token");
    for unauthorized in [HeaderMap::new(), no_csrf, member] {
        let q = json!({"revision":alice.revision});
        assert!(post(&s, &unauthorized, &alice, "inspect", q)
            .await
            .is_none());
        let ticket = inspect(&s, &admin, &alice, None).await;
        assert!(!apply(&s, &unauthorized, &alice, &ticket, edit.clone()).await);
    }
    inspect(&s, &admin, &alice, None).await;
}

#[tokio::test]
async fn patches_require_explicit_safe_fields_and_whole_cents() {
    let s = memory().await;
    let (admin, _) = admin(&s).await;
    let user = employee(&s, &admin, "alice", ALICE).await;
    let forged = json!({"revision":user.revision,"key_id":"other-id"});
    assert!(post(&s, &admin, &user, "inspect", forged).await.is_none());
    assert!(post(&s, &admin, &user, "apply", json!({})).await.is_none());
    let missing_ticket = json!({"revision":user.revision,"limit_cents":10});
    assert!(post(&s, &admin, &user, "apply", missing_ticket)
        .await
        .is_none());
    assert!(!apply(&s, &admin, &user, &json!(id()), json!({"limit_cents":10})).await);
    for patch in [
        json!({}),
        json!({"permissions":["responses"]}),
        json!({"permissions":"all"}),
        json!({"limit_cents":0}),
        json!({"limit_cents":-1}),
        json!({"limit_cents":100_000_001}),
        json!({"limit_cents":0.5}),
        json!({"limit_cents":"15"}),
        json!({"limit_cents":10,"key_id":"other-id"}),
    ] {
        let ticket = inspect(&s, &admin, &user, None).await;
        assert!(!apply(&s, &admin, &user, &ticket, patch).await);
    }
    let ticket = inspect(&s, &admin, &user, None).await;
    assert!(
        apply(
            &s,
            &admin,
            &user,
            &ticket,
            json!({"limit_cents":1,"permissions":"responses"})
        )
        .await
    );
    let ticket = inspect(&s, &admin, &user, Some(1)).await;
    assert!(
        apply(
            &s,
            &admin,
            &user,
            &ticket,
            json!({"limit_cents":100_000_000})
        )
        .await
    );
    inspect(&s, &admin, &user, Some(100_000_000)).await;
}

#[tokio::test]
async fn key_replacement_invalidates_ticket_even_with_new_revision() {
    let s = memory().await;
    let (admin, mut owner) = admin(&s).await;
    let mut user = employee(&s, &admin, "alice", ALICE).await;
    let ticket = inspect(&s, &admin, &user, None).await;
    let other = second_admin(&s).await;
    let second_ticket = inspect(&s, &other, &user, None).await;
    let path = format!("users/{}", user.id);
    let mut update = json!({
        "revision":user.revision,"enabled":true,
        "models":[],"search":false,"images":false,"member_key":NEW_KEY
    });
    let (_, reply) = call(&s, &admin, &path, update.clone(), 200).await;
    no_secrets(&reply);
    let edit = json!({"limit_cents":50});
    assert!(!apply(&s, &admin, &user, &ticket, edit.clone()).await);
    user.revision += 1;
    assert!(!apply(&s, &other, &user, &second_ticket, edit).await);
    inspect(&s, &admin, &user, None).await;
    update["revision"] = json!(user.revision);
    update["member_key"] = Value::Null;
    update["budget_mode"] = json!("monthly");
    call(&s, &admin, &path, update.clone(), 200).await;
    user.revision += 1;
    // The owner has a real mock binding and the right mode, but is not a member.
    update["revision"] = json!(owner.revision);
    update["member_key"] = json!(BOB);
    update["budget_mode"] = json!("platform");
    call(&s, &admin, &format!("users/{}", owner.id), update, 200).await;
    owner.revision += 1;
    for target in [&user, &owner] {
        let query = json!({"revision":target.revision});
        assert!(post(&s, &admin, target, "inspect", query).await.is_none());
    }
    // Simulate an imported platform member with a missing vault entry.
    sqlx::query("UPDATE users SET budget_mode='platform' WHERE id=?")
        .bind(&user.id)
        .execute(&s.db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM member_keys WHERE user_id=?")
        .bind(&user.id)
        .execute(&s.db)
        .await
        .unwrap();
    let query = json!({"revision": user.revision});
    assert!(post(&s, &admin, &user, "inspect", query).await.is_none());
}
