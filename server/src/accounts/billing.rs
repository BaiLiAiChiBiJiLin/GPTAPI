use super::*;

pub(super) const MAX_AMOUNT: i64 = 1_000_000_000_000;

pub(super) async fn pending(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<Value>>> {
    users::admin(&state, &headers, false).await?;
    // Include previous months and previous billing modes until explicitly resolved.
    let rows = sqlx::query(
        "SELECT l.user_id,l.request_id,u.username,l.model,l.date,l.budget_mode,l.hold_micros
         FROM ledger l JOIN users u ON u.id=l.user_id WHERE l.billing_state='pending'
         ORDER BY l.date,u.username,l.request_id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut charges = Vec::with_capacity(rows.len());
    for row in rows {
        charges.push(json!({
            "user_id": row.try_get::<String,_>("user_id")?,
            "request_id": row.try_get::<String,_>("request_id")?,
            "username": row.try_get::<String,_>("username")?,
            "model": row.try_get::<String,_>("model")?,
            "date": row.try_get::<String,_>("date")?,
            "budget_mode": row.try_get::<String,_>("budget_mode")?,
            "hold_micros": row.try_get::<i64,_>("hold_micros")?,
        }));
    }
    Ok(Json(charges))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reconcile {
    user_id: String,
    request_id: String,
    cost_micros: i64,
}

pub(super) async fn reconcile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(input): Body<Reconcile>,
) -> ApiResult<Json<Value>> {
    let admin = users::admin(&state, &headers, true).await?;
    if !(0..=MAX_AMOUNT).contains(&input.cost_micros) {
        return Err(error(400, "核对金额须在 0 至 100 万美元之间"));
    }
    ledger::reconcile(
        &state.db,
        &input.user_id,
        &input.request_id,
        input.cost_micros,
        &admin.id,
    )
    .await?;
    Ok(ok())
}
