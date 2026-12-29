//! The master key lives outside SQLite. Each encrypted credential is bound to
//! an account, and a separately keyed fingerprint enforces unique assignment.
use crate::{error, ApiResult};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce},
    hkdf, hmac,
    rand::{SecureRandom, SystemRandom},
};
use sqlx::{SqliteConnection, SqlitePool};
use std::{fs, io::Read, path::Path, sync::Arc};
use zeroize::Zeroizing;

#[derive(Clone, Default)]
pub(crate) struct Vault(Option<Arc<Keys>>);

struct Keys {
    cipher: LessSafeKey,
    fingerprint: hmac::Key,
    vault_id: hmac::Tag,
    simulated: bool,
}

#[derive(sqlx::FromRow)]
struct Envelope {
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
    fingerprint: Vec<u8>,
    vault_id: Vec<u8>,
}

fn unavailable() -> crate::ApiError {
    error(503, "专属 Key 暂不可用，请联系管理员检查服务端密钥配置")
}

fn indirect(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes symbolic links and directory junctions.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

fn read_private(
    path: &Path,
    bounds: std::ops::RangeInclusive<usize>,
) -> Option<Zeroizing<Vec<u8>>> {
    for part in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        let meta = fs::symlink_metadata(part).ok()?;
        if indirect(&meta) || (part == path && !meta.is_file()) {
            return None;
        }
    }
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let mut file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    let len = usize::try_from(meta.len()).ok()?;
    if !meta.is_file() || indirect(&meta) || !bounds.contains(&len) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o7777 != 0o600 {
            return None;
        }
    }
    let mut buf = Zeroizing::new(vec![0u8; len]);
    file.read_exact(&mut buf).ok()?;
    if file.read(&mut [0u8; 1]).ok()? != 0 {
        return None;
    }
    Some(buf)
}

pub(crate) fn read_admin(path: &Path) -> Option<Zeroizing<String>> {
    if !path.is_absolute() {
        return None;
    }
    let buf = read_private(path, 16..=2050)?;
    let value = std::str::from_utf8(&buf).ok()?;
    let value = value
        .strip_suffix("\r\n")
        .or_else(|| value.strip_suffix('\n'))
        .unwrap_or(value);
    if !value.starts_with("sk-admin-")
        || !(16..=2048).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(Zeroizing::new(value.to_owned()))
}

fn read_master(path: &Path) -> Option<Zeroizing<[u8; 32]>> {
    let buf = read_private(path, 64..=66)?;
    if !matches!(&buf[64..], b"" | b"\n" | b"\r\n") {
        return None;
    }
    let mut master = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(&buf[..64], master.as_mut()).ok()?;
    Some(master)
}

impl Vault {
    pub(crate) fn from_env() -> anyhow::Result<Self> {
        #[cfg(test)]
        return Ok(Self::simulated());
        #[cfg(not(test))]
        Self::from_path(
            std::env::var_os("GPT_API_VAULT_KEY_FILE")
                .as_deref()
                .map(Path::new),
        )
    }

    fn from_path(path: Option<&Path>) -> anyhow::Result<Self> {
        let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) else {
            return Ok(Self::default());
        };
        let master = read_master(path)
            .ok_or_else(|| anyhow::anyhow!("无法加载专属 Key 主密钥，请检查文件、权限和格式"))?;
        Self::derive(&master, false)
    }

    #[cfg(test)]
    pub(crate) fn simulated() -> Self {
        let mut master = Zeroizing::new([0u8; 32]);
        SystemRandom::new()
            .fill(master.as_mut())
            .expect("测试随机源不可用");
        Self::derive(&master, true).expect("无法初始化测试密钥")
    }

    fn derive(master: &[u8; 32], simulated: bool) -> anyhow::Result<Self> {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"GPT-API member keys v1").extract(master);
        let failure = |_| anyhow::anyhow!("无法初始化专属 Key 加密服务");
        let aes = prk
            .expand(&[b"encryption"], &aead::AES_256_GCM)
            .map_err(failure)?;
        let mac = prk
            .expand(&[b"fingerprint"], hmac::HMAC_SHA256)
            .map_err(failure)?;
        let fingerprint = hmac::Key::from(mac);
        let vault_id = hmac::sign(&fingerprint, b"vault-id");
        Ok(Self(Some(Arc::new(Keys {
            cipher: LessSafeKey::new(aes.into()),
            fingerprint,
            vault_id,
            simulated,
        }))))
    }

    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) async fn bind(
        &self,
        conn: &mut SqliteConnection,
        user_id: &str,
        key: &str,
    ) -> ApiResult<()> {
        let keys = self.0.as_ref().ok_or_else(unavailable)?;
        if !keys.valid(key) {
            return Err(error(400, "专属 Key 格式不正确，请检查前缀、字符和长度"));
        }
        let mut nonce = [0u8; 12];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| unavailable())?;
        let mut payload =
            Zeroizing::new(Vec::with_capacity(key.len() + aead::AES_256_GCM.tag_len()));
        payload.extend_from_slice(key.as_bytes());
        keys.cipher
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(user_id.as_bytes()),
                &mut *payload,
            )
            .map_err(|_| unavailable())?;
        let fingerprint = hmac::sign(&keys.fingerprint, key.as_bytes());
        // Reject an accidental master-key change before writing anything:
        // fingerprints computed with different keys cannot detect duplicates.
        let result = sqlx::query(
            "INSERT INTO member_keys (user_id, nonce, ciphertext, fingerprint, vault_id)
             SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS
                 (SELECT 1 FROM member_keys WHERE vault_id<>?5)
             ON CONFLICT(user_id) DO UPDATE SET nonce=excluded.nonce, ciphertext=excluded.ciphertext,
                 fingerprint=excluded.fingerprint, updated_at=unixepoch()"
        )
        .bind(user_id)
        .bind(nonce.as_slice())
        .bind(payload.as_slice())
        .bind(fingerprint.as_ref())
        .bind(keys.vault_id.as_ref())
        .execute(conn).await;
        match result {
            Ok(r) if r.rows_affected() == 1 => Ok(()),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(error(409, "该专属 Key 已绑定其他账号"))
            }
            _ => Err(unavailable()),
        }
    }

    pub(crate) async fn get(&self, db: &SqlitePool, user_id: &str) -> ApiResult<Option<String>> {
        let row = sqlx::query_as::<_, Envelope>(
            "SELECT nonce, ciphertext, fingerprint, vault_id FROM member_keys WHERE user_id=?",
        )
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(|_| unavailable())?;
        let Some(row) = row else {
            return Ok(None);
        };
        let keys = self.0.as_ref().ok_or_else(unavailable)?;
        if row.vault_id != keys.vault_id.as_ref() {
            return Err(unavailable());
        }
        let mut payload = Zeroizing::new(row.ciphertext);
        let nonce = Nonce::try_assume_unique_for_key(&row.nonce).map_err(|_| unavailable())?;
        let plain = keys
            .cipher
            .open_in_place(nonce, Aad::from(user_id.as_bytes()), &mut payload)
            .map_err(|_| unavailable())?;
        hmac::verify(&keys.fingerprint, plain, &row.fingerprint).map_err(|_| unavailable())?;
        let key = std::str::from_utf8(plain).map_err(|_| unavailable())?;
        if !keys.valid(key) {
            return Err(unavailable());
        }
        Ok(Some(key.to_owned()))
    }
}

impl Keys {
    fn valid(&self, key: &str) -> bool {
        key.starts_with(if self.simulated { "mock-" } else { "sk-" })
            && !key.starts_with("sk-admin-")
            && (16..=2048).contains(&key.len())
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "mock-only_credential.1";
    const SECOND: &str = "mock-only_credential.2";

    async fn db() -> anyhow::Result<SqlitePool> {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        crate::accounts::init(&pool).await?;
        sqlx::query(
            "INSERT INTO users (id,username,password_hash,role,must_change,models,search,images)
             VALUES ('a','alice','unused','member',0,'[]',0,0),
                    ('b','bob','unused','member',0,'[]',0,0)",
        )
        .execute(&pool)
        .await?;
        Ok(pool)
    }

    async fn bind(db: &SqlitePool, vault: &Vault, user: &str, key: &str) -> ApiResult<()> {
        vault.bind(&mut *db.acquire().await?, user, key).await
    }

    #[tokio::test]
    async fn ciphertext_is_randomized_and_assignment_is_unique() -> anyhow::Result<()> {
        let db = db().await?;
        let vault = Vault::from_env()?;
        assert!(vault.enabled());
        assert!(vault.get(&db, "a").await?.is_none());
        bind(&db, &vault, "a", FIRST).await?;
        let stored = || {
            sqlx::query_as::<_, Envelope>("SELECT * FROM member_keys WHERE user_id='a'")
                .fetch_one(&db)
        };
        let before = stored().await?;
        assert!(!before
            .ciphertext
            .windows(FIRST.len())
            .any(|s| s == FIRST.as_bytes()));
        bind(&db, &vault, "a", FIRST).await?;
        let after = stored().await?;
        assert!(before.nonce != after.nonce && before.ciphertext != after.ciphertext);
        assert!(before.fingerprint == after.fingerprint);
        bind(&db, &vault, "b", SECOND).await?;
        let err = bind(&db, &vault, "b", FIRST).await.unwrap_err();
        assert!(err.0 == 409 && !err.1.contains(FIRST));
        assert!(vault.get(&db, "b").await?.as_deref() == Some(SECOND));
        bind(&db, &vault, "a", "mock-replaced-key").await?;
        bind(&db, &vault, "b", FIRST).await?;
        assert!(vault.get(&db, "a").await?.as_deref() == Some("mock-replaced-key"));
        assert!(vault.get(&db, "b").await?.as_deref() == Some(FIRST));
        Ok(())
    }

    #[tokio::test]
    async fn moved_and_corrupt_records_are_never_returned() -> anyhow::Result<()> {
        let db = db().await?;
        let vault = Vault::simulated();
        bind(&db, &vault, "a", FIRST).await?;
        sqlx::query("UPDATE member_keys SET user_id='b'")
            .execute(&db)
            .await?;
        assert_eq!(vault.get(&db, "b").await.unwrap_err().0, 503);
        for tamper in [
            "UPDATE member_keys SET ciphertext=zeroblob(length(ciphertext))",
            "UPDATE member_keys SET nonce=zeroblob(12)",
            "UPDATE member_keys SET fingerprint=zeroblob(32)",
            "UPDATE member_keys SET vault_id=zeroblob(32)",
        ] {
            bind(&db, &vault, "b", SECOND).await?;
            sqlx::query(tamper).execute(&db).await?;
            let err = vault.get(&db, "b").await.unwrap_err();
            assert!(err.0 == 503 && !err.1.contains(SECOND));
        }
        Ok(())
    }

    #[tokio::test]
    async fn missing_or_wrong_master_cannot_write_or_replace() -> anyhow::Result<()> {
        let db = db().await?;
        let disabled = Vault::from_path(None)?;
        assert!(!disabled.enabled());
        assert!(disabled.get(&db, "a").await?.is_none());
        assert_eq!(bind(&db, &disabled, "a", FIRST).await.unwrap_err().0, 503);
        let active = Vault::simulated();
        bind(&db, &active, "a", FIRST).await?;
        for invalid in [disabled, Vault::simulated()] {
            assert_eq!(invalid.get(&db, "a").await.unwrap_err().0, 503);
            assert_eq!(bind(&db, &invalid, "a", SECOND).await.unwrap_err().0, 503);
            assert_eq!(bind(&db, &invalid, "b", FIRST).await.unwrap_err().0, 503);
        }
        assert!(active.get(&db, "a").await?.as_deref() == Some(FIRST));
        Ok(())
    }

    #[test]
    fn master_file_requires_exact_format_permissions_and_direct_path() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("private");
        let load = || Vault::from_path(Some(&path));
        assert!(load().is_err());
        let mut master = Zeroizing::new([0u8; 32]);
        SystemRandom::new().fill(master.as_mut()).unwrap();
        let secret = Zeroizing::new(hex::encode(master.as_slice()));
        fs::write(&path, secret.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
            assert!(load().is_err());
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        let real = load()?.0.unwrap();
        assert!(!real.valid(FIRST));
        assert!(real.valid("sk-only.test_abc"));
        assert!(!real.valid("sk-admin-000000000"));
        let simulated = Vault::from_env()?.0.unwrap();
        for bad in [
            "sk-only.test_abc",
            "mock-short",
            "mock-not allowed",
            "mock-不允许特殊字符",
            "mock-invalid#value",
        ] {
            assert!(!simulated.valid(bad));
        }
        for size in [15, 16, 2048, 2049] {
            assert_eq!(
                simulated.valid(&format!("mock-{}", "x".repeat(size - 5))),
                (16..=2048).contains(&size)
            );
        }
        let link = temp.path().join("indirect");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&path, &link)?;
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(&path, &link) {
            assert_eq!(e.raw_os_error(), Some(1314)); // non-privileged host
        }
        assert!(Vault::from_path(Some(&link)).is_err());
        for ending in ["\n", "\r\n"] {
            fs::write(&path, format!("{}{ending}", secret.as_str()))?;
            assert!(load()?.0.unwrap().vault_id.as_ref() == real.vault_id.as_ref());
        }
        for bad in [
            "x".repeat(64),
            "a".repeat(63),
            "a".repeat(65),
            "0".repeat(4096),
        ] {
            fs::write(&path, &bad)?;
            let error = load().err().unwrap().to_string();
            assert!(!error.contains(&bad) && !error.contains("private"));
        }
        Ok(())
    }

    #[test]
    fn admin_key_requires_a_separate_private_file() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("test-admin");
        fs::write(&path, b"sk-admin-testonly123\r\n")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
            assert!(read_admin(&path).is_none());
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        assert!(read_admin(&path).is_some_and(|v| v.as_str() == "sk-admin-testonly123"));
        assert!(read_master(&path).is_none());
        for invalid in [
            "sk-proj-testonly1234",
            "sk-admin-bad key",
            "sk-admin-testonly123\n\n",
            "mock-admin-testonly1234",
        ] {
            fs::write(&path, invalid)?;
            assert!(read_admin(&path).is_none());
        }
        Ok(())
    }
}
