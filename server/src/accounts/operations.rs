use super::*;
use ring::rand::{SecureRandom, SystemRandom};
use std::{collections::HashMap, sync::LazyLock, time::Duration};

// Positions are persisted in users.operation_mask. Never reorder these names.
const NAMES: [&str; 7] = [
    "browser",
    "desktop",
    "screenshot",
    "files",
    "terminal",
    "install",
    "delete",
];
pub(super) const ALL: i64 = (1 << NAMES.len()) - 1;

pub(super) fn names(mask: i64) -> Vec<String> {
    NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, name)| name.to_string())
        .collect()
}

fn mask(list: &[String]) -> ApiResult<i64> {
    let mut granted = 0;
    for name in list {
        let index = NAMES
            .iter()
            .position(|n| n == name)
            .ok_or_else(|| error(400, "操作权限名称无效"))?;
        let bit = 1 << index;
        if granted & bit != 0 {
            return Err(error(400, "操作权限不能重复"));
        }
        granted |= bit;
    }
    Ok(granted)
}

// Omission is reserved for older clients. An explicit null is invalid and
// must not silently turn into full access when creating an account.
pub(super) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    mask(&Vec::<String>::deserialize(d)?)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestGrants {
    instance: String,
    user: String,
    operations: Vec<String>,
    action_hash: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Redemption {
    instance: String,
    user: String,
    operations: Vec<String>,
    action_hash: String,
    proof: String,
}

struct Permit {
    instance: String,
    user: String,
    revision: i64,
    session_digest: String,
    operations: i64,
    action_hash: String,
    expires: Instant,
}

// No commands, raw proofs or cookies are retained. A restart voids every
// outstanding proof. The native process redeems one proof for one action.
static PERMITS: LazyLock<Mutex<HashMap<String, Permit>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const TTL: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 4096;
const PER_SESSION: usize = 32;

fn hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate(operations: &[String], action_hash: &str) -> ApiResult<i64> {
    if !hex_digest(action_hash) {
        return Err(error(400, "操作摘要无效"));
    }
    let requested = mask(operations)?;
    if requested == 0 {
        return Err(error(400, "请指定本次操作所需的权限"));
    }
    Ok(requested)
}

pub(super) async fn check(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(input): Body<RequestGrants>,
) -> ApiResult<Json<Value>> {
    let user = authorize(&state, &headers).await?;
    if state.instance_id != input.instance || user.id != input.user {
        return Err(error(403, "当前服务或登录账号已变更，请重新确认操作"));
    }
    let operations = validate(&input.operations, &input.action_hash)?;
    if mask(&user.operations)? & operations != operations {
        return Err(error(403, "当前账号没有本次操作所需的全部权限"));
    }
    let session_digest = digest(token(&state, &headers).ok_or_else(internal)?);
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| internal())?;
    let proof = hex::encode(bytes);
    let mut permits = PERMITS.lock().map_err(|_| internal())?;
    let now = Instant::now();
    permits.retain(|_, p| p.expires > now);
    if permits.len() >= MAX_PENDING
        || permits
            .values()
            .filter(|p| p.session_digest == session_digest)
            .count()
            >= PER_SESSION
    {
        return Err(error(429, "待确认的操作过多，请稍后重试"));
    }
    permits.insert(
        digest(&proof),
        Permit {
            instance: input.instance,
            user: user.id,
            revision: user.revision,
            session_digest,
            operations,
            action_hash: input.action_hash,
            expires: now + TTL,
        },
    );
    Ok(Json(json!({ "ok": true, "proof": proof })))
}

pub(super) async fn redeem(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(input): Body<Redemption>,
) -> ApiResult<Json<Value>> {
    let denied = || error(403, "本次操作授权无效或已过期，请重新确认");
    if ["cookie", "origin", "authorization", "x-csrf-token"]
        .iter()
        .any(|name| headers.contains_key(*name))
        || !hex_digest(&input.proof)
    {
        return Err(denied());
    }
    // Consume before any asynchronous work, including on a binding mismatch.
    let permit = PERMITS
        .lock()
        .map_err(|_| internal())?
        .remove(&digest(&input.proof))
        .ok_or_else(denied)?;
    let operations = validate(&input.operations, &input.action_hash)?;
    if permit.expires <= Instant::now()
        || permit.instance != state.instance_id
        || permit.instance != input.instance
        || permit.user != input.user
        || permit.operations != operations
        || permit.action_hash != input.action_hash
    {
        return Err(denied());
    }
    // Recheck the issuing session, exact account revision and all requested
    // grants in a single read. Never create a session for the native process.
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON s.user_id=u.id
          WHERE s.digest=? AND s.expires>unixepoch() AND u.id=? AND u.revision=?
            AND u.enabled=1 AND u.must_change=0 AND (u.operation_mask & ?)=?)",
    )
    .bind(permit.session_digest)
    .bind(permit.user)
    .bind(permit.revision)
    .bind(operations)
    .bind(operations)
    .fetch_one(&state.db)
    .await?;
    if !valid || permit.expires <= Instant::now() {
        return Err(denied());
    }
    Ok(ok())
}
