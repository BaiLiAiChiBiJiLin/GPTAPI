-- Only authenticated ciphertext and keyed digests are stored in SQLite.
CREATE TABLE member_keys (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    nonce BLOB NOT NULL UNIQUE CHECK (typeof(nonce) = 'blob' AND length(nonce) = 12),
    ciphertext BLOB NOT NULL CHECK (typeof(ciphertext) = 'blob' AND length(ciphertext) BETWEEN 32 AND 2064),
    fingerprint BLOB NOT NULL UNIQUE CHECK (typeof(fingerprint) = 'blob' AND length(fingerprint) = 32),
    vault_id BLOB NOT NULL CHECK (typeof(vault_id) = 'blob' AND length(vault_id) = 32),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
