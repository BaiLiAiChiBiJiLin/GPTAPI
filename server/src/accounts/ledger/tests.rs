use super::*;
use crate::Meter;

fn id() -> String {
    Uuid::new_v4().to_string()
}

async fn account(db: &SqlitePool, mode: &str) -> anyhow::Result<User> {
    sqlx::query("UPDATE users SET budget_mode=?, revision=revision+1 WHERE id='member'")
        .bind(mode)
        .execute(db)
        .await?;
    Ok(users::user(&mut *db.acquire().await?, "member")
        .await?
        .unwrap())
}

async fn fixture(mode: &str) -> anyhow::Result<(tempfile::TempDir, SqlitePool, User)> {
    let temp = tempfile::tempdir()?;
    let db = crate::database(temp.path().join("test.sqlite")).await?;
    init(&db).await?;
    sqlx::query(
        r#"INSERT INTO users
        (id,username,password_hash,role,must_change,models,search,images,monthly_micros)
        VALUES ('admin','admin','unused','admin',0,'[]',0,0,0),
               ('member','member','unused','member',0,'["chat"]',0,0,100)"#,
    )
    .execute(&db)
    .await?;
    let user = account(&db, mode).await?;
    Ok((temp, db, user))
}

async fn hold(db: &SqlitePool, user: &User, request: &str, amount: i64) -> ApiResult<()> {
    reserve_priced(db, user, request, "chat", "team", false, amount).await
}

async fn platform_tools(db: &SqlitePool) -> anyhow::Result<User> {
    sqlx::query(
        r#"UPDATE users SET monthly_micros=0,search=1,images=1,
           enabled=1,models='["chat","image"]' WHERE id='member'"#,
    )
    .execute(db)
    .await?;
    account(db, "platform").await
}

async fn member_report(db: &SqlitePool) -> anyhow::Result<Vec<UsageRow>> {
    let state = AppState {
        db: db.clone(),
        instance_id: sqlx::query_scalar("SELECT id FROM instance")
            .fetch_one(db)
            .await?,
        gateway: crate::gateway::Gateway::new()?,
    };
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    sqlx::query("INSERT INTO sessions VALUES (?, 'member', unixepoch()+60)")
        .bind(digest(&token))
        .execute(db)
        .await?;
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, format!("{}={token}", cookie_name(&state)).parse()?);
    Ok(
        report(&state, &headers, Ok(Query(Filters::default())), false)
            .await?
            .rows,
    )
}

fn charge(cost: i64) -> Meter {
    Meter {
        cost_micros: Some(cost),
        ..Default::default()
    }
}

fn winner(a: ApiResult<()>, b: ApiResult<()>, expected: u16) -> usize {
    match (a, b) {
        (Ok(()), Err(e)) if e.0 == expected => 0,
        (Err(e), Ok(())) if e.0 == expected => 1,
        results => panic!("expected one winner, got {results:?}"),
    }
}

#[tokio::test]
async fn upgrade_preserves_sessions_keys_permissions_and_read_only_usage() -> anyhow::Result<()> {
    use sqlx::migrate::Migrate;
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await?;
    let vault = crate::vault::Vault::simulated();
    let token = id();
    let request = id();
    {
        let mut conn = db.acquire().await?;
        conn.ensure_migrations_table().await?;
        for old in sqlx::migrate!("./migrations").iter().take(5) {
            conn.apply(old).await?;
        }
        sqlx::query(
            r#"INSERT INTO users
            (id,username,password_hash,role,must_change,quota,image_quota,models,search,images,revision,budget_mode,monthly_micros)
            VALUES ('member','alice','unused','member',0,1,0,'["chat"]',1,0,4,'count',0),
                   ('admin','owner','unused','admin',0,0,0,'["chat"]',0,1,2,'monthly',100)"#,
        )
        .execute(&mut *conn)
        .await?;
        vault
            .bind(&mut conn, "member", "mock-migration-employee")
            .await?;
        sqlx::query("INSERT INTO sessions VALUES (?, 'member', unixepoch()+3600)")
            .bind(digest(&token))
            .execute(&mut *conn)
            .await?;
        sqlx::query(
            "INSERT INTO ledger (user_id,request_id,date,model,source,is_image,status,cost_micros)
            VALUES ('member',?,date('now'),'chat','personal',0,'success',500),
                   ('member',?,date('now'),'chat','team',0,'forwarded',NULL),
                   ('member',?,date('now'),'chat','team',0,'reserved',NULL)",
        )
        .bind(&request)
        .bind(id())
        .bind(id())
        .execute(&mut *conn)
        .await?;
        sqlx::query(
            "INSERT INTO ledger (user_id,request_id,date,model,source,is_image,status,cost_micros,
                budget_mode,hold_micros,billing_state,reconciled_by,reconciled_at)
             VALUES ('admin',?,date('now'),'chat','team',0,'success',22,'monthly',30,'settled','admin',unixepoch()),
                    ('admin',?,date('now'),'chat','team',0,'forwarded',NULL,'monthly',13,'held',NULL,NULL)"
        ).bind(id()).bind(id()).execute(&mut *conn).await?;
    }
    init(&db).await?;
    init(&db).await?;
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&db)
        .await?
        .is_empty());
    let user = resolve(&mut *db.acquire().await?, &token).await?.unwrap();
    assert_eq!(user.id, "member");
    assert_eq!(user.username, "alice");
    assert!(user.key_bound && user.search && !user.images);
    assert_eq!(user.models, ["chat"]);
    assert_eq!((user.budget_mode.as_str(), user.revision), ("platform", 5));
    assert_eq!((user.spent_micros, user.pending_count), (0, 0));
    assert!(vault.get(&db, "member").await?.as_deref() == Some("mock-migration-employee"));
    let admin = users::user(&mut *db.acquire().await?, "admin")
        .await?
        .unwrap();
    assert_eq!((admin.budget_mode.as_str(), admin.revision), ("monthly", 2));
    assert_eq!(
        (
            admin.spent_micros,
            admin.pending_micros,
            admin.available_micros
        ),
        (22, 13, 65)
    );
    let rows = member_report(&db).await?;
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .any(|r| r.source == "personal" && r.requests == 1 && r.cost_micros == 500));
    assert!(rows
        .iter()
        .any(|r| r.source == "team" && r.requests == 1 && r.interrupted == 1 && r.unknown == 1));
    assert_eq!(hold(&db, &user, &request, 0).await.unwrap_err().0, 409);
    let old_columns: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pragma_table_info('users') WHERE name IN ('quota','image_quota')",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(old_columns, 0);
    let default_mode: String = sqlx::query_scalar(
        "INSERT INTO users (id,username,password_hash,role,must_change,models,search,images)
         VALUES ('new','new','unused','member',1,'[]',0,0) RETURNING budget_mode",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(default_mode, "platform");
    for forbidden in [
        "UPDATE users SET budget_mode='count'",
        "UPDATE ledger SET cost_micros=0 WHERE budget_mode='legacy'",
        "INSERT INTO ledger (user_id,request_id,date,model,source,is_image,status,budget_mode,billing_state)
         VALUES ('member','new',date('now'),'chat','team',0,'success','legacy','legacy')",
        "INSERT INTO ledger (user_id,request_id,date,model,source,is_image,status)
         VALUES ('member','new',date('now'),'chat','personal',0,'reserved')",
        "INSERT INTO sessions VALUES ('bad','missing',unixepoch()+60)",
    ] {
        assert!(sqlx::query(forbidden).execute(&db).await.is_err());
    }
    hold(&db, &user, &id(), 0).await?;
    Ok(())
}

#[tokio::test]
async fn monthly_last_hold_and_actual_charge_are_atomic() -> anyhow::Result<()> {
    let (_temp, db, u) = fixture("monthly").await?;
    let ids = [id(), id()];
    let (a, b) = tokio::join!(hold(&db, &u, &ids[0], 100), hold(&db, &u, &ids[1], 100));
    let request = &ids[winner(a, b, 429)];
    forwarded(&db, &u.id, request).await?;
    finish(&db, &u.id, request, "success", charge(30)).await?;
    finish(&db, &u.id, request, "failed", charge(1)).await?;
    assert_eq!(hold(&db, &u, &id(), 71).await.unwrap_err().0, 429);

    let next = id();
    hold(&db, &u, &next, 70).await?;
    forwarded(&db, &u.id, &next).await?;
    finish(&db, &u.id, &next, "success", charge(88)).await?;
    let totals: (i64, i64) = sqlx::query_as(
        "SELECT sum(hold_micros),sum(cost_micros) FROM ledger WHERE billing_state='settled'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(totals, (170, 118));
    let snapshot = users::user(&mut *db.acquire().await?, &u.id)
        .await?
        .unwrap();
    assert_eq!((snapshot.available_micros, snapshot.held_micros), (-18, 0));
    assert_eq!(hold(&db, &u, &id(), 1).await.unwrap_err().0, 429);
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn platform_tracks_spend_and_pending_without_local_limits() -> anyhow::Result<()> {
    let (_temp, db, _) = fixture("platform").await?;
    let u = platform_tools(&db).await?;
    let first = id();
    reserve_priced(&db, &u, &first, "image", "team", true, 0).await?;
    forward_authorized(&db, &u, &first).await?;
    finish(&db, &u.id, &first, "success", charge(300)).await?;
    let second = id();
    hold(&db, &u, &second, 500).await?;
    forwarded(&db, &u.id, &second).await?;
    finish(&db, &u.id, &second, "interrupted", Meter::default()).await?;
    hold(&db, &u, &id(), 0).await?;
    let snapshot = users::user(&mut *db.acquire().await?, &u.id)
        .await?
        .unwrap();
    assert_eq!((snapshot.used, snapshot.image_used), (3, 1));
    assert_eq!((snapshot.spent_micros, snapshot.pending_micros), (300, 500));
    assert_eq!(hold(&db, &u, &second, 0).await.unwrap_err().0, 409);
    let personal = reserve_priced(&db, &u, &id(), "chat", "personal", false, 0).await;
    assert_eq!(personal.unwrap_err().0, 403);
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn tool_revocation_after_reservation_stops_dispatch() -> anyhow::Result<()> {
    let (_temp, db, _) = fixture("platform").await?;
    for (model, edit) in [
        ("chat", "search=0"),
        ("image", "images=0"),
        ("chat", "models='[]'"),
        ("image", "enabled=0"),
        // Replacing the dedicated Key also advances the account revision.
        ("chat", "enabled=1"),
    ] {
        let user = platform_tools(&db).await?;
        let request = id();
        let image = model == "image";
        reserve_priced(&db, &user, &request, model, "team", image, 0).await?;
        let mut admin = db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(&format!(
            "UPDATE users SET {edit}, revision=revision+1 WHERE id='member'"
        ))
        .execute(&mut *admin)
        .await?;
        let (dispatch, edit_saved) =
            tokio::join!(forward_authorized(&db, &user, &request), admin.commit(),);
        edit_saved?;
        assert_eq!(dispatch.unwrap_err().0, 403);
        let queued = reserve_priced(&db, &user, &id(), model, "team", image, 0).await;
        assert_eq!(
            queued.unwrap_err().0,
            if edit == "enabled=1" { 409 } else { 403 }
        );
        finish(&db, &user.id, &request, "released", Meter::default()).await?;
    }
    assert!(member_report(&db).await?.is_empty());
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn platform_report_totals_searches_generated_images_and_actual_cost_once(
) -> anyhow::Result<()> {
    let (_temp, db, _) = fixture("platform").await?;
    let user = platform_tools(&db).await?;
    for (model, searches, images, cost) in [
        ("chat", 2, 0, 32_070),
        ("chat", 1, 0, 17_900),
        ("image", 0, 1, 92_400),
        ("image", 0, 1, 95_000),
    ] {
        let request = id();
        reserve_priced(&db, &user, &request, model, "team", model == "image", 0).await?;
        forward_authorized(&db, &user, &request).await?;
        let meter = Meter {
            searches,
            images,
            input_tokens: Some(500),
            output_tokens: Some(60),
            cached_tokens: Some(20),
            price_version: "v1".into(),
            ..charge(cost)
        };
        finish(&db, &user.id, &request, "success", meter.clone()).await?;
        finish(&db, &user.id, &request, "success", meter).await?;
    }
    let rows = member_report(&db).await?;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!((row.requests, row.unknown, row.pending_count), (2, 0, 0));
        assert_eq!(
            (row.input_tokens, row.output_tokens, row.cached_tokens),
            (1000, 120, 40)
        );
        let counts = (row.searches, row.images, row.cost_micros);
        match row.model.as_str() {
            "chat" => assert_eq!(counts, (3, 0, 49_970)),
            "image" => assert_eq!(counts, (0, 2, 187_400)),
            _ => panic!("unexpected model"),
        }
    }
    let summary = users::user(&mut *db.acquire().await?, &user.id)
        .await?
        .unwrap();
    assert_eq!(
        (summary.used, summary.image_used, summary.spent_micros),
        (4, 2, 237_370)
    );
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn same_id_only_dispatches_once_even_after_release() -> anyhow::Result<()> {
    let (_temp, db, u) = fixture("monthly").await?;
    let request = id();
    let alias = request.to_uppercase();
    let (a, b) = tokio::join!(hold(&db, &u, &request, 20), hold(&db, &u, &alias, 20));
    winner(a, b, 409);
    forwarded(&db, &u.id, &request).await?;
    assert_eq!(forwarded(&db, &u.id, &alias).await.unwrap_err().0, 409);
    finish(&db, &u.id, &request, "released", Meter::default()).await?;
    assert_eq!(hold(&db, &u, &request, 20).await.unwrap_err().0, 409);
    hold(&db, &u, &id(), 100).await?;
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn charges_stay_in_the_original_mode_and_utc_month() -> anyhow::Result<()> {
    let (_temp, db, monthly) = fixture("monthly").await?;
    let dec = NaiveDate::from_ymd_opt(2024, 12, 31);
    let jan = NaiveDate::from_ymd_opt(2025, 1, 1);
    async fn at(
        db: &SqlitePool,
        u: &User,
        key: &str,
        date: Option<NaiveDate>,
        hold_micros: i64,
    ) -> ApiResult<()> {
        reserve_inner(
            db,
            u,
            key,
            "chat",
            "team",
            false,
            ReservationOptions { date, hold_micros },
        )
        .await
    }
    let request = id();
    at(&db, &monthly, &request, dec, 100).await?;
    forwarded(&db, &monthly.id, &request).await?;
    at(&db, &monthly, &id(), jan, 100).await?;
    let platform = account(&db, "platform").await?;
    assert_eq!(at(&db, &monthly, &id(), jan, 1).await.unwrap_err().0, 409);
    finish(&db, &monthly.id, &request, "success", charge(90)).await?;
    let key = id();
    at(&db, &platform, &key, dec, 200).await?;
    forwarded(&db, &platform.id, &key).await?;
    finish(&db, &platform.id, &key, "success", charge(180)).await?;
    at(&db, &platform, &id(), jan, 0).await?;
    for (date, spent) in [(dec, 180), (jan, 0)] {
        let summary = users::user_on(&mut *db.acquire().await?, &platform.id, date.unwrap())
            .await?
            .unwrap();
        assert_eq!((summary.used, summary.spent_micros), (1, spent));
    }
    let refreshed = account(&db, "monthly").await?;
    assert_eq!(at(&db, &refreshed, &id(), jan, 1).await.unwrap_err().0, 429);
    assert_eq!(
        at(&db, &refreshed, &id(), dec, 11).await.unwrap_err().0,
        429
    );
    at(&db, &refreshed, &id(), dec, 10).await?;
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn unknown_cost_waits_for_one_audited_admin_decision() -> anyhow::Result<()> {
    let (_temp, db, u) = fixture("monthly").await?;
    let request = id();
    hold(&db, &u, &request, 80).await?;
    forwarded(&db, &u.id, &request).await?;
    finish(&db, &u.id, &request, "success", Meter::default()).await?;
    finish(&db, &u.id, &request, "success", charge(2)).await?;
    finish(&db, &u.id, &request, "released", Meter::default()).await?;
    assert_eq!(hold(&db, &u, &id(), 21).await.unwrap_err().0, 429);
    assert_eq!(hold(&db, &u, &request, 1).await.unwrap_err().0, 409);
    init(&db).await?;
    let rows = member_report(&db).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].pending_count,
            rows[0].pending_micros,
            rows[0].cost_micros
        ),
        (1, 80, 0)
    );

    assert_eq!(
        reconcile(&db, &u.id, &request, 0, &u.id)
            .await
            .unwrap_err()
            .0,
        403
    );
    assert_eq!(
        reconcile(&db, &u.id, &request, -1, "admin")
            .await
            .unwrap_err()
            .0,
        400
    );
    let (a, b) = tokio::join!(
        reconcile(&db, &u.id, &request, 60, "admin"),
        reconcile(&db, &u.id, &request, 85, "admin")
    );
    let paid = [60, 85][winner(a, b, 409)];
    let audit: (String, i64) = sqlx::query_as(
        "SELECT reconciled_by,cost_micros FROM ledger
         WHERE reconciled_at>0 AND billing_state='settled' AND hold_micros=80",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(audit, ("admin".to_string(), paid));
    hold(&db, &u, &id(), 100 - paid).await?;
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn recovery_only_frees_unsent_costs() -> anyhow::Result<()> {
    let (_temp, db, u) = fixture("monthly").await?;
    let (sent, unsent) = (id(), id());
    hold(&db, &u, &sent, 70).await?;
    forwarded(&db, &u.id, &sent).await?;
    hold(&db, &u, &unsent, 30).await?;
    recover(&db).await?;
    recover(&db).await?;
    assert_eq!(hold(&db, &u, &unsent, 1).await.unwrap_err().0, 409);
    assert_eq!(hold(&db, &u, &id(), 31).await.unwrap_err().0, 429);
    hold(&db, &u, &id(), 30).await?;
    assert_eq!(
        reconcile(&db, &u.id, &unsent, 0, "admin")
            .await
            .unwrap_err()
            .0,
        409
    );
    reconcile(&db, &u.id, &sent, 0, "admin").await?;
    hold(&db, &u, &id(), 70).await?;
    db.close().await;
    Ok(())
}

#[tokio::test]
async fn permissions_and_revision_are_rechecked_under_lock() -> anyhow::Result<()> {
    let (_temp, db, u) = fixture("monthly").await?;
    let request = id();
    for (model, source, image) in [
        ("chat", "personal", false),
        ("other", "team", false),
        ("chat", "team", true),
    ] {
        let result = reserve_priced(&db, &u, &request, model, source, image, 5).await;
        assert_eq!(result.unwrap_err().0, 403);
    }
    assert_eq!(
        reserve(&db, &u, &request, "chat", "team", false)
            .await
            .unwrap_err()
            .0,
        400
    );
    assert_eq!(hold(&db, &u, &request, -1).await.unwrap_err().0, 400);
    let fresh = account(&db, "monthly").await?;
    assert_eq!(hold(&db, &u, &request, 1).await.unwrap_err().0, 409);
    sqlx::query("UPDATE users SET enabled=0 WHERE id='member'")
        .execute(&db)
        .await?;
    assert_eq!(hold(&db, &fresh, &request, 1).await.unwrap_err().0, 403);
    db.close().await;
    Ok(())
}
