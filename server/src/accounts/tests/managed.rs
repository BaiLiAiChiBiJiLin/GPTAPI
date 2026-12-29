use super::*;

const KEY: &str = "mock-test-employee-unique-01";
const NEW_KEY: &str = "mock-test-employee-unique-02";

#[tokio::test]
async fn employee_key_is_write_only_and_changes_atomically() -> anyhow::Result<()> {
    let s = memory().await;
    let (admin, owner) = admin(&s).await;
    let login = json!({"username":"editor","password":"temporary-employee"});
    let mut input = json!({
        "username":"editor","password":"temporary-employee",
        "budget_mode":"platform","models":[owner.models[0]],"search":false,"images":false
    });
    call(&s, &admin, "users", input.clone(), 400).await;
    input["member_key"] = json!("mock-bad");
    call(&s, &admin, "users", input.clone(), 400).await;
    input["member_key"] = json!(KEY);
    let mut no_csrf = admin.clone();
    no_csrf.remove("x-csrf-token");
    call(&s, &no_csrf, "users", input.clone(), 403).await;
    let (_, reply) = call(&s, &admin, "users", input.clone(), 200).await;
    assert_eq!(reply, json!({"ok":true}));
    input["username"] = json!("other");
    let (_, conflict) = call(&s, &admin, "users", input, 409).await;
    assert!(!conflict.to_string().contains(KEY));
    let (_, roster) = call(&s, &admin, "users", Value::Null, 200).await;
    assert_eq!(roster.as_array().unwrap().len(), 2);
    assert!(!roster.to_string().contains(KEY));
    assert!(roster[1].get("member_key").is_none());
    assert_eq!(roster[1]["key_bound"], true);
    let (temp, first) = call(&s, &HeaderMap::new(), "login", login, 200).await;
    assert!(!first.to_string().contains(KEY));
    assert!(first["user"]["must_change"] == true);
    assert_eq!(authorize(&s, &temp).await.unwrap_err().0, 403);
    let (member, data) = call(
        &s,
        &temp,
        "password",
        json!({
            "old_password":"temporary-employee","new_password":"changed-by-member"
        }),
        200,
    )
    .await;
    assert_eq!(data["team_available"], true);
    assert_eq!(data["key_management"], false);
    assert!(!data.to_string().contains(KEY));
    let user = authorize(&s, &member).await?;
    let path = format!("users/{}", user.id);
    let mut patch = json!({
        "revision":user.revision,"enabled":true,
        "models":user.models,"search":false,"images":false,"member_key":NEW_KEY
    });
    call(&s, &member, &path, patch.clone(), 403).await;
    call(&s, &no_csrf, &path, patch.clone(), 403).await;
    patch["revision"] = json!(user.revision - 1);
    call(&s, &admin, &path, patch.clone(), 409).await;
    assert!(s.gateway.vault.get(&s.db, &user.id).await?.as_deref() == Some(KEY));
    patch["revision"] = json!(user.revision);
    call(&s, &admin, &path, patch.clone(), 200).await;
    // An old client omitting billing fields and the key cannot undo a rotation.
    patch.as_object_mut().unwrap().remove("member_key");
    patch["revision"] = json!(user.revision + 1);
    call(&s, &admin, &path, patch, 200).await;
    assert!(s.gateway.vault.get(&s.db, &user.id).await?.as_deref() == Some(NEW_KEY));
    let (_, snapshot) = call(&s, &member, "session", Value::Null, 200).await;
    assert_eq!(snapshot["user"]["budget_mode"], "platform");
    assert!(!snapshot.to_string().contains(NEW_KEY));
    let (_, roster) = call(&s, &admin, "users", Value::Null, 200).await;
    assert!(!roster.to_string().contains(NEW_KEY));
    Ok(())
}

#[tokio::test]
async fn only_admin_can_reconcile_unknown_usage_once() -> anyhow::Result<()> {
    let s = memory().await;
    let (admin, owner) = admin(&s).await;
    call(
        &s,
        &admin,
        "users",
        json!({
            "username":"stats","password":"temporary-stats",
            "budget_mode":"platform","models":[owner.models[0]],"search":false,"images":false,
            "member_key":KEY
        }),
        200,
    )
    .await;
    let (temp, _) = call(
        &s,
        &HeaderMap::new(),
        "login",
        json!({"username":"stats","password":"temporary-stats"}),
        200,
    )
    .await;
    let (member, _) = call(
        &s,
        &temp,
        "password",
        json!({
            "old_password":"temporary-stats","new_password":"employee-new-password"
        }),
        200,
    )
    .await;
    let user = authorize(&s, &member).await?;
    let rid = id();
    reserve_priced(&s.db, &user, &rid, &user.models[0], "team", false, 0).await?;
    forwarded(&s.db, &user.id, &rid).await?;
    finish(&s.db, &user.id, &rid, "interrupted", Meter::default()).await?;
    let (_, snapshot) = call(&s, &member, "session", Value::Null, 200).await;
    assert_eq!(snapshot["user"]["pending_count"], 1);
    call(&s, &member, "billing/pending", Value::Null, 403).await;
    let (_, pending) = call(&s, &admin, "billing/pending", Value::Null, 200).await;
    assert_eq!(pending[0]["request_id"], rid);
    assert_eq!(pending[0]["budget_mode"], "platform");
    assert_eq!(pending[0]["hold_micros"], 0);
    assert!(!pending.to_string().contains(KEY));
    let mut no_csrf = admin.clone();
    no_csrf.remove("x-csrf-token");
    let mut charge = json!({"user_id":user.id,"request_id":rid,"cost_micros":237});
    let endpoint = "billing/reconcile";
    call(&s, &member, endpoint, charge.clone(), 403).await;
    call(&s, &no_csrf, endpoint, charge.clone(), 403).await;
    charge["cost_micros"] = json!(-1);
    call(&s, &admin, endpoint, charge.clone(), 400).await;
    charge["cost_micros"] = json!(237);
    call(&s, &admin, endpoint, charge.clone(), 200).await;
    call(&s, &admin, endpoint, charge, 409).await;
    let (_, pending) = call(&s, &admin, "billing/pending", Value::Null, 200).await;
    assert_eq!(pending, json!([]));
    let fresh = authorize(&s, &member).await?;
    assert_eq!(
        (fresh.pending_count, fresh.spent_micros, fresh.used),
        (0, 237, 1)
    );
    Ok(())
}
