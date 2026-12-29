use super::*;
use axum::extract::Path;
use sqlx::sqlite::SqliteRow;
use zeroize::Zeroizing;

const USER_QUERY: &str = "
    SELECT u.id,u.revision,u.username,u.role,u.enabled,u.must_change,u.models,u.search,u.images,
      u.budget_mode,u.monthly_micros,u.operation_mask,
      EXISTS(SELECT 1 FROM member_keys k WHERE k.user_id=u.id) AS key_bound,
      sum(CASE WHEN l.billing_state='pending' THEN 1 ELSE 0 END) AS pending_count,
      count(l.request_id) AS used,coalesce(sum(l.is_image),0) AS image_used,
      sum(CASE WHEN l.billing_state='settled' THEN l.cost_micros ELSE 0 END) AS spent,
      sum(CASE WHEN l.billing_state IN ('held','pending') THEN l.hold_micros ELSE 0 END) AS held,
      sum(CASE WHEN l.billing_state='pending' THEN l.hold_micros ELSE 0 END) AS pending
    FROM users u LEFT JOIN ledger l ON u.id=l.user_id
        AND l.budget_mode=u.budget_mode AND l.billing_state<>'released'
        AND l.date >= date(?2,'start of month') AND l.date < date(?2,'start of month','+1 month')
    WHERE (?1 IS NULL OR u.id=?1)
    GROUP BY u.id ORDER BY u.role,u.username";

fn decode(row: SqliteRow) -> ApiResult<User> {
    let budget_mode: String = row.try_get("budget_mode")?;
    let monthly_micros = row.try_get("monthly_micros")?;
    let spent_micros = row.try_get("spent")?;
    let held_micros = row.try_get("held")?;
    let available_micros = match budget_mode.as_str() {
        "monthly" => i64::saturating_sub(monthly_micros, spent_micros).saturating_sub(held_micros),
        _ => 0,
    };
    Ok(User {
        budget_mode,
        monthly_micros,
        spent_micros,
        held_micros,
        pending_micros: row.try_get("pending")?,
        pending_count: row.try_get("pending_count")?,
        available_micros,
        key_bound: row.try_get("key_bound")?,
        id: row.try_get("id")?,
        revision: row.try_get("revision")?,
        username: row.try_get("username")?,
        role: row.try_get("role")?,
        enabled: row.try_get("enabled")?,
        must_change: row.try_get("must_change")?,
        models: serde_json::from_str(row.try_get("models")?).map_err(|_| internal())?,
        operations: operations::names(row.try_get("operation_mask")?),
        search: row.try_get("search")?,
        images: row.try_get("images")?,
        used: row.try_get("used")?,
        image_used: row.try_get("image_used")?,
    })
}

pub(super) async fn user(conn: &mut SqliteConnection, id: &str) -> ApiResult<Option<User>> {
    user_on(conn, id, Utc::now().date_naive()).await
}

pub(super) async fn user_on(
    conn: &mut SqliteConnection,
    id: &str,
    date: chrono::NaiveDate,
) -> ApiResult<Option<User>> {
    sqlx::query(USER_QUERY)
        .bind(id)
        .bind(date.to_string())
        .fetch_optional(conn)
        .await?
        .map(decode)
        .transpose()
}

pub(super) async fn admin(state: &AppState, headers: &HeaderMap, write: bool) -> ApiResult<User> {
    let user = identity(state, headers, write, false).await?;
    if user.role != "admin" {
        return Err(error(403, "仅管理员可以维护账号"));
    }
    Ok(user)
}

pub(super) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<User>>> {
    admin(&state, &headers, false).await?;
    sqlx::query(USER_QUERY)
        .bind(None::<String>)
        .bind(Utc::now().date_naive().to_string())
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .map(|row| {
            let mut user = decode(row)?;
            user.key_bound |= user.role == "admin" && state.gateway.has_member_key(&user.id);
            Ok(user)
        })
        .collect::<ApiResult<Vec<_>>>()
        .map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Create {
    member_key: Option<String>,
    budget_mode: Option<String>,
    monthly_micros: Option<i64>,
    username: String,
    password: String,
    models: Vec<String>,
    #[serde(default, deserialize_with = "operations::read")]
    operations: Option<i64>,
    search: bool,
    images: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    member_key: Option<String>,
    budget_mode: Option<String>,
    monthly_micros: Option<i64>,
    revision: i64,
    enabled: bool,
    models: Vec<String>,
    #[serde(default, deserialize_with = "operations::read")]
    operations: Option<i64>,
    search: bool,
    images: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reset {
    revision: i64,
    password: String,
}

// Called within the same write transaction as the conditional UPDATE.
async fn check_write(conn: &mut SqliteConnection, id: &str, affected: u64) -> ApiResult<()> {
    if affected == 1 {
        return Ok(());
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id=?)")
        .bind(id)
        .fetch_one(conn)
        .await?;
    if !exists {
        return Err(error(404, "账号不存在"));
    }
    Err(error(
        409,
        "该账号已在其他位置修改，请核对最新设置后重新提交",
    ))
}

fn permissions(state: &AppState, mut models: Vec<String>) -> ApiResult<String> {
    let catalog = state.gateway.models();
    if !models.iter().all(|id| catalog.iter().any(|m| &m.id == id)) {
        return Err(error(400, "授权列表包含未配置的模型"));
    }
    models.sort_unstable();
    models.dedup();
    serde_json::to_string(&models).map_err(|_| internal())
}

fn validate_budget(mode: Option<&str>, monthly: Option<i64>) -> ApiResult<()> {
    if !matches!(mode, None | Some("monthly" | "platform")) {
        return Err(error(400, "额度模式无效"));
    }
    if monthly.is_some_and(|v| !(0..=billing::MAX_AMOUNT).contains(&v)) {
        return Err(error(400, "月额度须在 0 至 100 万美元之间"));
    }
    Ok(())
}

// The account change and its binding form a single write. A conflict or a
// vault failure must leave the old account and the old key intact.
async fn bind_key(
    state: &AppState,
    tx: &mut SqliteConnection,
    id: &str,
    supplied: Option<Zeroizing<String>>,
) -> ApiResult<()> {
    if let Some(key) = supplied {
        return state.gateway.vault.bind(tx, id, &key).await;
    }
    // An administrator can manage the workspace before choosing a model Key.
    // Employees still require a binding. The gateway enforces it for all calls.
    let account = user(tx, id).await?.ok_or_else(internal)?;
    if !account.key_bound && account.role != "admin" {
        return Err(error(400, "请填写该账号的专属 Key"));
    }
    Ok(())
}

pub(super) async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(input): Body<Create>,
) -> ApiResult<Json<Value>> {
    let key = input.member_key.map(Zeroizing::new);
    admin(&state, &headers, true).await?;
    let username = validate_name(&input.username)?;
    validate_password(&input.password)?;
    validate_budget(input.budget_mode.as_deref(), input.monthly_micros)?;
    let models = permissions(&state, input.models)?;
    let hash = passwords::hash(input.password).await.ok_or_else(internal)?;
    let id = Uuid::new_v4().to_string();
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query("INSERT INTO users (id,username,password_hash,role,must_change,models,search,images,budget_mode,monthly_micros,operation_mask)
        VALUES (?,?,?,'member',1,?,?,?,?,?,?) ON CONFLICT(username) DO NOTHING")
        .bind(&id).bind(username).bind(hash)
        .bind(models).bind(input.search).bind(input.images)
        .bind(input.budget_mode.as_deref().unwrap_or("platform")).bind(input.monthly_micros.unwrap_or(0))
        .bind(input.operations.unwrap_or(operations::ALL))
        .execute(&mut *tx).await?;
    if result.rows_affected() == 0 {
        return Err(error(409, "用户名已存在"));
    }
    bind_key(&state, &mut tx, &id, key).await?;
    tx.commit().await?;
    Ok(ok())
}

pub(super) async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Body(input): Body<Update>,
) -> ApiResult<Json<Value>> {
    let key = input.member_key.map(Zeroizing::new);
    let me = admin(&state, &headers, true).await?;
    if id == me.id && !input.enabled {
        return Err(error(400, "不能停用唯一管理员"));
    }
    // Never rotate a credential while a platform update is in flight.
    let _guard = state.gateway.platform.lock_member(&id)?;
    validate_budget(input.budget_mode.as_deref(), input.monthly_micros)?;
    let models = permissions(&state, input.models)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE users SET enabled=?,models=?,search=?,images=?,revision=revision+1,
         budget_mode=coalesce(?,budget_mode),monthly_micros=coalesce(?,monthly_micros),
         operation_mask=coalesce(?,operation_mask)
         WHERE id=? AND revision=?",
    )
    .bind(input.enabled)
    .bind(models)
    .bind(input.search)
    .bind(input.images)
    .bind(input.budget_mode)
    .bind(input.monthly_micros)
    .bind(input.operations)
    .bind(&id)
    .bind(input.revision)
    .execute(&mut *tx)
    .await?;
    check_write(&mut tx, &id, result.rows_affected()).await?;
    bind_key(&state, &mut tx, &id, key).await?;
    if !input.enabled {
        revoke(&mut tx, &id).await?;
    }
    tx.commit().await?;
    Ok(ok())
}

pub(super) async fn reset(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Body(input): Body<Reset>,
) -> ApiResult<Json<Value>> {
    let me = admin(&state, &headers, true).await?;
    if id == me.id {
        return Err(error(400, "请在个人设置中修改管理员密码"));
    }
    validate_password(&input.password)?;
    let hash = passwords::hash(input.password).await.ok_or_else(internal)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    replace_password(&mut tx, &id, &hash, true, input.revision).await?;
    tx.commit().await?;
    Ok(ok())
}

pub(super) async fn replace_password(
    conn: &mut SqliteConnection,
    id: &str,
    hash: &str,
    temporary: bool,
    revision: i64,
) -> ApiResult<()> {
    let result = sqlx::query(
        "UPDATE users SET password_hash=?,must_change=?,revision=revision+1 WHERE id=? AND revision=?",
    )
    .bind(hash)
    .bind(temporary)
    .bind(id)
    .bind(revision)
    .execute(&mut *conn)
    .await?;
    check_write(conn, id, result.rows_affected()).await?;
    revoke(conn, id).await
}

async fn revoke(conn: &mut SqliteConnection, id: &str) -> ApiResult<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id=?")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}
