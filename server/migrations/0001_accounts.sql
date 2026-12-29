CREATE TABLE instance (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    id TEXT NOT NULL UNIQUE
);

CREATE TABLE users (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('admin', 'member')),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    must_change INTEGER NOT NULL CHECK (must_change IN (0, 1)),
    quota INTEGER NOT NULL CHECK (quota >= 0),
    image_quota INTEGER NOT NULL CHECK (image_quota >= 0),
    models TEXT NOT NULL,
    search INTEGER NOT NULL CHECK (search IN (0, 1)),
    images INTEGER NOT NULL CHECK (images IN (0, 1))
);
CREATE UNIQUE INDEX one_admin ON users(role) WHERE role = 'admin';

CREATE TABLE sessions (
    digest TEXT NOT NULL PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires INTEGER NOT NULL
);
CREATE INDEX sessions_user ON sessions(user_id);
CREATE INDEX sessions_expiration ON sessions(expires);

CREATE TABLE ledger (
    user_id TEXT NOT NULL REFERENCES users(id),
    request_id TEXT NOT NULL,
    date TEXT NOT NULL,
    model TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('team', 'personal')),
    is_image INTEGER NOT NULL CHECK (is_image IN (0, 1)),
    status TEXT NOT NULL CHECK (status IN ('reserved','forwarded','success','failed','interrupted')),
    input_tokens INTEGER CHECK (input_tokens >= 0),
    output_tokens INTEGER CHECK (output_tokens >= 0),
    cached_tokens INTEGER CHECK (cached_tokens >= 0),
    searches INTEGER NOT NULL DEFAULT 0 CHECK (searches >= 0),
    images INTEGER NOT NULL DEFAULT 0 CHECK (images >= 0),
    cost_micros INTEGER CHECK (cost_micros >= 0),
    price_version TEXT NOT NULL DEFAULT 'unknown',
    PRIMARY KEY(user_id, request_id)
);
CREATE INDEX ledger_user_date ON ledger(user_id, date);
CREATE INDEX ledger_date ON ledger(date);
