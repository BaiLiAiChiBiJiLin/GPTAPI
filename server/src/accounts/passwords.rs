use argon2::{password_hash::SaltString, Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use rand_core::OsRng;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

// Bound CPU and memory cost even if multiple callers reach login concurrently.
static HASH_WORKERS: Semaphore = Semaphore::const_new(2);

pub(super) async fn hash(password: String) -> Option<String> {
    let slot = HASH_WORKERS.acquire().await.ok()?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        Argon2::default()
            .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
            .ok()
            .map(|encoded| encoded.to_string())
    })
    .await
    .ok()?
}

pub(super) async fn verify(password: String, encoded: String) -> bool {
    let Ok(slot) = HASH_WORKERS.acquire().await else {
        return false;
    };
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        PasswordHash::new(&encoded).is_ok_and(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false)
}

/// A bounded process-local window for a single small-team installation.
#[derive(Default)]
pub(super) struct LoginWindow(VecDeque<(Instant, String)>);

impl LoginWindow {
    pub(super) fn allow(&mut self, name: &str, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) >= Duration::from_secs(60))
        {
            self.0.pop_front();
        }
        if self.0.len() >= 60
            || self
                .0
                .iter()
                .filter(|(_, n)| n.eq_ignore_ascii_case(name))
                .count()
                >= 8
        {
            return false;
        }
        self.0.push_back((now, name.to_owned()));
        true
    }
}

#[test]
fn per_account_and_global_login_limits_expire() {
    let mut window = LoginWindow::default();
    let now = Instant::now();
    for _ in 0..8 {
        assert!(window.allow("member", now));
    }
    assert!(!window.allow("Member", now));
    for i in 0..52 {
        assert!(window.allow(&format!("other{i}"), now));
    }
    assert!(!window.allow("new", now));
    assert!(window.allow("member", now + Duration::from_secs(60)));
}
