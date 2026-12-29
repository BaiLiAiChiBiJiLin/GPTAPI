use super::*;

pub(super) const ALL: [&str; 7] = [
    "browser",
    "desktop",
    "screenshot",
    "files",
    "terminal",
    "install",
    "delete",
];
const AUTHORIZE: &str = "operations/authorize";
const REDEEM: &str = "operations/redeem";

fn request(s: &AppState, user: &str, operations: &[&str]) -> Value {
    json!({
        "instance":s.instance_id, "user":user, "operations":operations, "action_hash":"ad".repeat(32)
    })
}

async fn issue_proof(s: &AppState, headers: &HeaderMap, mut action: Value) -> Value {
    let (_, reply) = call(s, headers, AUTHORIZE, action.clone(), 200).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply.as_object().unwrap().len(), 2);
    let proof = reply["proof"].as_str().unwrap();
    assert_eq!(proof.len(), 64);
    assert!(proof
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    action["proof"] = reply["proof"].clone();
    action
}

#[tokio::test]
async fn extension_same_origin_contract_and_single_native_consumption() {
    let s = memory().await;
    let (mut cookie, _) = admin(&s).await;
    cookie.remove("x-csrf-token");
    let (_, session) = call(&s, &cookie, "session", Value::Null, 200).await;
    assert!(session["user"]["operations"]
        .as_array()
        .unwrap()
        .contains(&json!("browser")));
    let mut action = json!({
        "instance": session["instance_id"], "user": session["user"]["id"],
        "operations":["browser"], "action_hash":"b5".repeat(32)
    });
    let site = crate::Site::parse("https://203.0.113.10:8443");
    let send = |path: &str, payload: &Value, browser: bool| {
        let mut request = Request::builder()
            .uri(format!("/api/{path}"))
            .method("POST")
            .header("host", "203.0.113.10:8443")
            .header("content-type", "application/json")
            .header("x-forwarded-proto", "https");
        if browser {
            request = request
                .header("origin", "https://203.0.113.10:8443")
                .header("sec-fetch-site", "same-origin")
                .header(COOKIE, cookie.get(COOKIE).unwrap())
                .header("x-csrf-token", session["csrf"].as_str().unwrap());
        }
        let req = request.body(HttpBody::from(payload.to_string())).unwrap();
        assert!(crate::allowed(&req, &site, false));
        routes().with_state(s.clone()).oneshot(req)
    };
    let res = send(AUTHORIZE, &action, true).await.unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let data = res.into_body().collect().await.unwrap().to_bytes();
    let reply: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["proof"].as_str().unwrap().len(), 64);
    action["proof"] = reply["proof"].clone();
    let (a, b) = tokio::join!(send(REDEEM, &action, false), send(REDEEM, &action, false));
    let mut statuses = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 403]);
}

#[tokio::test]
async fn account_operations_require_live_own_session_and_exact_permissions() {
    let s = memory().await;
    let (admin, owner) = admin(&s).await;
    assert_eq!(owner.operations, ALL);
    let mut create = json!({
        "username":"staff","password":"temporary-code","models":owner.models,
        "images":false,"search":false,"member_key":"mock-employee-operations"
    });
    for invalid in [
        json!(null),
        json!("browser"),
        json!(["root"]),
        json!(["files", "files"]),
    ] {
        create["operations"] = invalid;
        call(&s, &admin, "users", create.clone(), 400).await;
    }
    create.as_object_mut().unwrap().remove("operations");
    call(&s, &admin, "users", create, 200).await;
    let anon = HeaderMap::new();
    let (temporary, session) = call(
        &s,
        &anon,
        "login",
        json!({"username":"staff","password":"temporary-code"}),
        200,
    )
    .await;
    let id = session["user"]["id"].as_str().unwrap();
    let action = request(&s, id, &["browser", "files"]);
    call(&s, &anon, AUTHORIZE, action.clone(), 401).await;
    call(&s, &temporary, AUTHORIZE, action.clone(), 403).await;
    call(&s, &admin, AUTHORIZE, action.clone(), 403).await;
    let (member, login) = call(
        &s,
        &temporary,
        "password",
        json!({"old_password":"temporary-code","new_password":"new-employee-code"}),
        200,
    )
    .await;
    assert_eq!(login["user"]["operations"], json!(ALL));
    let mut no_csrf = member.clone();
    no_csrf.remove("x-csrf-token");
    call(&s, &no_csrf, AUTHORIZE, action.clone(), 403).await;
    let mut wrong = action.clone();
    wrong["instance"] = json!("another");
    call(&s, &member, AUTHORIZE, wrong, 403).await;
    let ticket = issue_proof(&s, &member, action.clone()).await;
    let path = format!("users/{id}");
    let revision = login["user"]["revision"].as_i64().unwrap();
    let mut edit = json!({
        "enabled":true,"models":owner.models,"images":false,"search":false,
        "revision":revision,"operations":["browser"]
    });
    call(&s, &member, &path, edit.clone(), 403).await;
    call(&s, &admin, &path, edit.clone(), 200).await;
    call(&s, &anon, REDEEM, ticket, 403).await;
    call(&s, &member, AUTHORIZE, action.clone(), 403).await;
    // An older client can edit other fields without restoring removed grants.
    edit.as_object_mut().unwrap().remove("operations");
    edit["revision"] = json!(revision + 1);
    edit["search"] = json!(true);
    call(&s, &admin, &path, edit.clone(), 200).await;
    let (_, roster) = call(&s, &admin, "users", Value::Null, 200).await;
    assert_eq!(roster[1]["operations"], json!(["browser"]));
    let (_, current) = call(&s, &member, "session", Value::Null, 200).await;
    assert_eq!(current["user"]["operations"], json!(["browser"]));
    let single = request(&s, id, &["browser"]);
    let old = issue_proof(&s, &member, single.clone()).await;
    edit["revision"] = json!(revision + 2);
    for invalid in [json!(null), json!(["FILES"]), json!(["delete", "delete"])] {
        edit["operations"] = invalid;
        call(&s, &admin, &path, edit.clone(), 400).await;
    }
    edit["operations"] = json!([]);
    call(&s, &admin, &path, edit.clone(), 200).await;
    call(&s, &member, AUTHORIZE, single, 403).await;
    edit["revision"] = json!(revision + 3);
    edit["operations"] = json!(ALL);
    call(&s, &admin, &path, edit.clone(), 200).await;
    call(&s, &anon, REDEEM, old, 403).await;
    let new = issue_proof(&s, &member, action.clone()).await;
    edit["revision"] = json!(revision + 4);
    edit["enabled"] = json!(false);
    call(&s, &admin, &path, edit, 200).await;
    call(&s, &member, AUTHORIZE, action, 401).await;
    call(&s, &anon, REDEEM, new, 403).await;
}

#[tokio::test]
async fn one_shot_proof_is_bound_to_action_account_and_issuer() {
    let s = memory().await;
    let (admin, owner) = admin(&s).await;
    let anon = HeaderMap::new();
    let action = request(&s, &owner.id, &ALL);
    for (field, value) in [
        ("operations", json!([])),
        ("operations", json!(["browser", "browser"])),
        ("operations", json!(["other"])),
        ("action_hash", json!("AB".repeat(32))),
        ("action_hash", json!("ab".repeat(31))),
        ("command", json!("extra")),
    ] {
        let mut invalid = action.clone();
        invalid[field] = value;
        call(&s, &admin, AUTHORIZE, invalid, 400).await;
    }
    for (field, value) in [
        ("user", json!("someone")),
        ("instance", json!("another")),
        ("operations", json!(["browser"])),
        ("action_hash", json!("bc".repeat(32))),
    ] {
        let valid = issue_proof(&s, &admin, action.clone()).await;
        let mut wrong = valid.clone();
        wrong[field] = value;
        call(&s, &anon, REDEEM, wrong, 403).await;
        call(&s, &anon, REDEEM, valid, 403).await;
    }
    let one = issue_proof(&s, &admin, action.clone()).await;
    for name in ["cookie", "origin", "authorization", "x-csrf-token"] {
        let mut headers = anon.clone();
        headers.insert(name, HeaderValue::from_static("unexpected"));
        call(&s, &headers, REDEEM, one.clone(), 403).await;
    }
    let (_, answer) = call(&s, &anon, REDEEM, one.clone(), 200).await;
    assert_eq!(answer, json!({"ok":true}));
    call(&s, &anon, REDEEM, one, 403).await;
    let logged_out = issue_proof(&s, &admin, action.clone()).await;
    let (other, _) = call(
        &s,
        &anon,
        "login",
        json!({"username":"管理员","password":"pass-code-test-123"}),
        200,
    )
    .await;
    call(&s, &admin, "logout", json!({}), 200).await;
    call(&s, &anon, REDEEM, logged_out, 403).await;
    let expired = issue_proof(&s, &other, action.clone()).await;
    sqlx::query("UPDATE sessions SET expires=unixepoch()-1")
        .execute(&s.db)
        .await
        .unwrap();
    call(&s, &other, AUTHORIZE, action, 401).await;
    call(&s, &anon, REDEEM, expired, 403).await;
}
