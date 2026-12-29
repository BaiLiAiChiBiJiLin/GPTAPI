use super::*;
use axum::{
    extract::{rejection::QueryRejection, Query},
    http::header::{CONTENT_DISPOSITION, CONTENT_TYPE},
};
use chrono::{Datelike, Months, NaiveDate};
use sqlx::FromRow;

#[cfg(test)]
mod tests;

fn request_key(id: &str) -> ApiResult<String> {
    Uuid::parse_str(id)
        .map(|id| id.to_string())
        .map_err(|_| error(400, "请求 ID 必须为 UUID"))
}

fn month(date: NaiveDate) -> (String, String) {
    let first = date.with_day(1).unwrap();
    (
        first.to_string(),
        (first + Months::new(1)).pred_opt().unwrap().to_string(),
    )
}

pub async fn reserve(
    db: &SqlitePool,
    user: &User,
    request_id: &str,
    model: &str,
    source: &str,
    image: bool,
) -> ApiResult<()> {
    reserve_on(db, user, request_id, model, source, image, None).await
}

pub(super) async fn reserve_on(
    db: &SqlitePool,
    user: &User,
    request_id: &str,
    model: &str,
    source: &str,
    image: bool,
    date: Option<NaiveDate>,
) -> ApiResult<()> {
    let options = ReservationOptions {
        date,
        hold_micros: 0,
    };
    reserve_inner(db, user, request_id, model, source, image, options).await
}

pub async fn reserve_priced(
    db: &SqlitePool,
    user: &User,
    request_id: &str,
    model: &str,
    source: &str,
    image: bool,
    hold_micros: i64,
) -> ApiResult<()> {
    let options = ReservationOptions {
        date: None,
        hold_micros,
    };
    reserve_inner(db, user, request_id, model, source, image, options).await
}

struct ReservationOptions {
    date: Option<NaiveDate>,
    hold_micros: i64,
}

async fn reserve_inner(
    db: &SqlitePool,
    user: &User,
    request_id: &str,
    model: &str,
    source: &str,
    image: bool,
    options: ReservationOptions,
) -> ApiResult<()> {
    let request_id = request_key(request_id)?;
    if source != "team" {
        return Err(error(403, "仅允许使用账号绑定的专属 Key"));
    }
    // Acquire the SQLite writer slot before the read, including across distinct pool connections.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    // A queued request crossing UTC midnight belongs to the month of reservation.
    let date = options.date.unwrap_or_else(|| Utc::now().date_naive());
    let current = users::user_on(&mut tx, &user.id, date)
        .await?
        .ok_or_else(|| error(401, "账号不存在"))?;
    if !current.enabled
        || current.must_change
        || !current.models.iter().any(|m| m == model)
        || (image && !current.images)
        || (user.search && !current.search)
    {
        return Err(error(403, "当前账号无权使用所选模型或工具，请刷新权限"));
    }
    if current.budget_mode != user.budget_mode || current.revision != user.revision {
        return Err(error(409, "账号设置已变更，请刷新后重试"));
    }
    let duplicated: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ledger WHERE user_id=? AND request_id=?)")
            .bind(&user.id)
            .bind(&request_id)
            .fetch_one(&mut *tx)
            .await?;
    if duplicated {
        return Err(error(409, "请求已处理或正在进行，未重复转发"));
    }
    let mode = current.budget_mode.as_str();
    let hold = options.hold_micros;
    if hold < 0 || (mode == "monthly" && hold == 0) {
        return Err(error(400, "无法预估本次费用，未转发请求"));
    }
    // Platform accounts track usage even when no estimate is available.
    if mode == "monthly" && hold > current.available_micros {
        return Err(error(429, "本月可用额度不足，未转发请求"));
    }
    sqlx::query("INSERT INTO ledger (user_id,request_id,date,model,source,is_image,status,budget_mode,hold_micros,billing_state)
        VALUES (?,?,?,?,'team',?,'reserved',?,?,'held')")
        .bind(&user.id).bind(&request_id).bind(date.to_string()).bind(model).bind(image)
        .bind(mode).bind(hold)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Commit the dispatch marker and the last permission check in one write.
/// A concurrent account edit (including Key replacement) committed after
/// reservation but before this statement must invalidate the prepared job.
pub async fn forward_authorized(db: &SqlitePool, user: &User, request_id: &str) -> ApiResult<()> {
    let id = request_key(request_id)?;
    let result = sqlx::query(
        "UPDATE ledger SET status='forwarded'
         WHERE user_id=?1 AND request_id=?2 AND status='reserved'
           AND EXISTS (
             SELECT 1 FROM users u
             WHERE u.id=ledger.user_id AND u.enabled=1 AND u.must_change=0
               AND u.revision=?3 AND u.budget_mode=ledger.budget_mode
               AND (?4=0 OR u.search=1) AND (ledger.is_image=0 OR u.images=1)
               AND EXISTS (SELECT 1 FROM json_each(u.models) WHERE value=ledger.model)
           )",
    )
    .bind(&user.id)
    .bind(&id)
    .bind(user.revision)
    .bind(user.search)
    .execute(db)
    .await?;
    if result.rows_affected() == 0 {
        let reserved: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ledger WHERE user_id=? AND request_id=? AND status='reserved')"
        ).bind(&user.id).bind(id).fetch_one(db).await?;
        if reserved {
            return Err(error(
                403,
                "账号设置或工具权限已变更，未转发请求，请刷新后重试",
            ));
        }
        return Err(error(409, "请求未预留或已转发"));
    }
    Ok(())
}

#[cfg(test)]
pub async fn forwarded(db: &SqlitePool, user_id: &str, request_id: &str) -> ApiResult<()> {
    let user = users::user(&mut *db.acquire().await?, user_id)
        .await?
        .ok_or_else(|| error(401, "账号不存在"))?;
    forward_authorized(db, &user, request_id).await
}

pub async fn finish(
    db: &SqlitePool,
    user_id: &str,
    request_id: &str,
    status: &str,
    meter: crate::Meter,
) -> ApiResult<()> {
    let id = request_key(request_id)?;
    match status {
        // Keep the ID even when no charge is possible, preventing replay.
        "released" => {
            sqlx::query(
                "UPDATE ledger SET status='interrupted',billing_state='released'
                        WHERE user_id=? AND request_id=? AND billing_state='held'",
            )
            .bind(user_id)
            .bind(id)
            .execute(db)
            .await?;
        }
        "success" | "failed" | "interrupted" => {
            // One conditional write replaces the hold with the actual cost,
            // even if the provider billed more than the remaining balance.
            let cost = meter.cost_micros.filter(|cost| *cost >= 0);
            sqlx::query("UPDATE ledger SET status=?,model=coalesce(nullif(?,''),model),
                input_tokens=?,output_tokens=?,cached_tokens=?,searches=?,images=?,cost_micros=?,price_version=coalesce(nullif(?,''),'unknown'),
                billing_state=CASE WHEN ? IS NULL THEN 'pending' ELSE 'settled' END
                WHERE user_id=? AND request_id=? AND status='forwarded'")
                .bind(status).bind(meter.actual_model).bind(meter.input_tokens).bind(meter.output_tokens)
                .bind(meter.cached_tokens).bind(meter.searches).bind(meter.images).bind(cost)
                .bind(meter.price_version).bind(cost).bind(user_id).bind(id).execute(db).await?;
        }
        _ => return Err(error(500, "无效的结算状态")),
    }
    Ok(())
}

pub(super) async fn recover(db: &SqlitePool) -> ApiResult<()> {
    // A forward marker is durably committed before any network I/O. Only
    // unforwarded requests are safe to release without administrator review.
    sqlx::query(
        "UPDATE ledger SET status='interrupted',
            billing_state=CASE WHEN status='reserved' THEN 'released' ELSE 'pending' END
            WHERE billing_state='held'",
    )
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn reconcile(
    db: &SqlitePool,
    user_id: &str,
    request_id: &str,
    cost_micros: i64,
    admin_id: &str,
) -> ApiResult<()> {
    let id = request_key(request_id)?;
    if !(0..=billing::MAX_AMOUNT).contains(&cost_micros) {
        return Err(error(400, "核对金额须在 0 至 100 万美元之间"));
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND role='admin' AND enabled=1 AND must_change=0)"
    ).bind(admin_id).fetch_one(&mut *tx).await?;
    if !allowed {
        return Err(error(403, "仅管理员可以核对费用"));
    }
    let result = sqlx::query(
        "UPDATE ledger SET cost_micros=?,billing_state='settled',
            reconciled_by=?,reconciled_at=unixepoch()
            WHERE user_id=? AND request_id=? AND billing_state='pending'",
    )
    .bind(cost_micros)
    .bind(admin_id)
    .bind(user_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        return Err(error(409, "请求不存在或已核对，请刷新待核对列表"));
    }
    tx.commit().await?;
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Filters {
    from: String,
    to: String,
    user_id: String,
    model: String,
    source: String,
}

#[derive(FromRow, Serialize)]
struct UsageRow {
    date: String,
    user_id: String,
    username: String,
    model: String,
    source: String,
    requests: i64,
    failed: i64,
    interrupted: i64,
    input_tokens: i64,
    output_tokens: i64,
    cached_tokens: i64,
    searches: i64,
    images: i64,
    cost_micros: i64,
    unknown: i64,
    missing_usage: i64,
    price_version: String,
    pending_count: i64,
    pending_micros: i64,
}

#[derive(Serialize)]
pub(super) struct Report {
    from: String,
    to: String,
    rows: Vec<UsageRow>,
}

type Params = Result<Query<Filters>, QueryRejection>;

fn date(value: String, default: String) -> ApiResult<String> {
    if value.is_empty() {
        return Ok(default);
    }
    value
        .parse::<NaiveDate>()
        .map(|d| d.to_string())
        .map_err(|_| error(400, "日期格式应为 YYYY-MM-DD"))
}

async fn report(
    state: &AppState,
    headers: &HeaderMap,
    params: Params,
    csv: bool,
) -> ApiResult<Report> {
    let user = identity(state, headers, false, false).await?;
    let Query(mut f) = params.map_err(|_| error(400, "筛选参数不正确"))?;
    if user.role != "admin" {
        if csv || (!f.user_id.is_empty() && f.user_id != user.id) {
            return Err(error(403, "只能查看自己的用量"));
        }
        f.user_id = user.id;
    }
    // Legacy personal usage remains searchable, never dispatchable.
    if !matches!(f.source.as_str(), "" | "team" | "personal") {
        return Err(error(400, "计费来源无效"));
    }
    let (first, last) = month(Utc::now().date_naive());
    let from = date(f.from, first)?;
    let to = date(f.to, last)?;
    if to < from {
        return Err(error(400, "结束日期不能早于开始日期"));
    }
    let rows = sqlx::query_as::<_, UsageRow>("
        SELECT l.date,l.user_id,u.username,l.model,l.source,count(*) AS requests,
            sum(l.status='failed') AS failed,sum(l.status='interrupted') AS interrupted,
            coalesce(sum(l.input_tokens),0) AS input_tokens,coalesce(sum(l.output_tokens),0) AS output_tokens,
            coalesce(sum(l.cached_tokens),0) AS cached_tokens,sum(l.searches) AS searches,sum(l.images) AS images,
            coalesce(sum(l.cost_micros),0) AS cost_micros,sum(l.cost_micros IS NULL) AS unknown,
            sum(l.input_tokens IS NULL AND l.output_tokens IS NULL) AS missing_usage,l.price_version,
            sum(l.billing_state='pending') AS pending_count,
            sum(CASE WHEN l.billing_state='pending' THEN l.hold_micros ELSE 0 END) AS pending_micros
        FROM ledger l JOIN users u ON u.id=l.user_id
        WHERE l.date BETWEEN ?1 AND ?2 AND l.status!='reserved' AND l.billing_state!='released'
            AND (?3='' OR l.user_id=?3) AND (?4='' OR l.model=?4) AND (?5='' OR l.source=?5)
        GROUP BY l.date,l.user_id,l.model,l.source,l.price_version
        ORDER BY l.date DESC,u.username,l.model,l.source,l.price_version")
        .bind(&from).bind(&to).bind(f.user_id).bind(f.model).bind(f.source)
        .fetch_all(&state.db).await?;
    Ok(Report { from, to, rows })
}

pub(super) async fn usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Params,
) -> ApiResult<Json<Report>> {
    report(&state, &headers, params, false).await.map(Json)
}

fn safe_csv(value: &mut String) {
    if value
        .trim_start()
        .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
        || value.starts_with(['\r', '\n', '\t'])
    {
        value.insert(0, '\'');
    }
}

pub(super) async fn csv_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Params,
) -> ApiResult<Response> {
    let data = report(&state, &headers, params, true).await?;
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(vec![0xef, 0xbb, 0xbf]);
    writer
        .write_record([
            "date",
            "user_id",
            "username",
            "model",
            "source",
            "requests",
            "failed",
            "interrupted",
            "input_tokens",
            "output_tokens",
            "cached_tokens",
            "searches",
            "images",
            "cost_micros",
            "unknown",
            "missing_usage",
            "price_version",
            "pending_count",
            "pending_micros",
        ])
        .map_err(|_| internal())?;
    for mut row in data.rows {
        for field in [&mut row.username, &mut row.model, &mut row.price_version] {
            safe_csv(field);
        }
        let token = |n: i64| {
            if row.requests > row.missing_usage {
                n.to_string()
            } else {
                String::new()
            }
        };
        let cost = if row.requests > row.unknown {
            row.cost_micros.to_string()
        } else {
            String::new()
        };
        writer
            .write_record([
                row.date,
                row.user_id,
                row.username,
                row.model,
                row.source,
                row.requests.to_string(),
                row.failed.to_string(),
                row.interrupted.to_string(),
                token(row.input_tokens),
                token(row.output_tokens),
                token(row.cached_tokens),
                row.searches.to_string(),
                row.images.to_string(),
                cost,
                row.unknown.to_string(),
                row.missing_usage.to_string(),
                row.price_version,
                row.pending_count.to_string(),
                row.pending_micros.to_string(),
            ])
            .map_err(|_| internal())?;
    }
    let content = writer.into_inner().map_err(|_| internal())?;
    Ok((
        [
            (CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"baili-usage.csv\"",
            ),
        ],
        content,
    )
        .into_response())
}
