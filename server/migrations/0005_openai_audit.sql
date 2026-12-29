-- Record the intended change before dispatch. A lost response remains unknown.
-- No request/response bodies, API secrets, names or confirmation tickets.
CREATE TABLE openai_key_audit (
    id TEXT PRIMARY KEY NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    admin_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    member_revision INTEGER NOT NULL,
    key_id TEXT NOT NULL,
    permissions TEXT CHECK(permissions IN ('responses', 'model_requests', 'read_only')),
    limit_changed INTEGER NOT NULL CHECK(limit_changed IN (0, 1)),
    limit_cents INTEGER CHECK(limit_cents BETWEEN 1 AND 100000000),
    outcome TEXT NOT NULL DEFAULT 'unknown' CHECK(outcome IN ('unknown', 'accepted')),
    CHECK(permissions IS NOT NULL OR limit_changed = 1)
);
