-- Keep the users table in place. Replacing the parent table could cascade
-- into existing sessions and encrypted member credentials.
ALTER TABLE users ADD COLUMN next_mode TEXT NOT NULL DEFAULT 'platform'
    CHECK (next_mode IN ('platform', 'monthly'));
UPDATE users SET next_mode = 'monthly' WHERE budget_mode = 'monthly';
UPDATE users SET revision = revision + 1 WHERE budget_mode = 'count';
ALTER TABLE users DROP COLUMN budget_mode;
ALTER TABLE users RENAME COLUMN next_mode TO budget_mode;
ALTER TABLE users DROP COLUMN quota;
ALTER TABLE users DROP COLUMN image_quota;

-- Replace the ledger's old default and cross-column checks atomically.
-- The historical source and original amounts remain available to reports,
-- but do not consume the employee's new dedicated-key allowance.
CREATE TABLE ledger_next (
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
    budget_mode TEXT NOT NULL DEFAULT 'platform' CHECK (budget_mode IN ('platform','monthly','legacy')),
    hold_micros INTEGER NOT NULL DEFAULT 0 CHECK (typeof(hold_micros) = 'integer' AND hold_micros >= 0),
    reconciled_by TEXT REFERENCES users(id),
    reconciled_at INTEGER,
    billing_state TEXT NOT NULL DEFAULT 'held',
    PRIMARY KEY(user_id, request_id),
    CHECK ((reconciled_by IS NULL AND reconciled_at IS NULL) OR
           (reconciled_by IS NOT NULL AND typeof(reconciled_at) = 'integer' AND billing_state = 'settled')),
    CHECK (
        (budget_mode = 'legacy' AND hold_micros = 0 AND status NOT IN ('reserved','forwarded')
            AND billing_state IN ('legacy','released'))
        OR
        (budget_mode IN ('platform','monthly') AND source = 'team'
            AND (budget_mode = 'platform' OR hold_micros > 0) AND (
                (billing_state = 'held' AND status IN ('reserved','forwarded') AND cost_micros IS NULL)
                OR (billing_state = 'released' AND status = 'interrupted' AND cost_micros IS NULL)
                OR (billing_state = 'pending' AND status IN ('success','failed','interrupted') AND cost_micros IS NULL)
                OR (billing_state = 'settled' AND status IN ('success','failed','interrupted') AND typeof(cost_micros) = 'integer')
            ))
    )
);

-- Unsent reservations never appeared in reports. Keep their IDs so a retry
-- cannot dispatch them after upgrade. Forwarded requests stay interrupted
-- with unknown cost, without creating a new charge or reconciliation task.
INSERT INTO ledger_next (
    rowid, user_id, request_id, date, model, source, is_image, status,
    input_tokens, output_tokens, cached_tokens, searches, images, cost_micros,
    price_version, budget_mode, hold_micros, reconciled_by, reconciled_at, billing_state
)
SELECT rowid, user_id, request_id, date, model, source, is_image,
    CASE WHEN budget_mode='count' AND status IN ('reserved','forwarded') THEN 'interrupted' ELSE status END,
    input_tokens, output_tokens, cached_tokens, searches, images, cost_micros,
    price_version, CASE WHEN budget_mode='count' THEN 'legacy' ELSE budget_mode END,
    hold_micros, reconciled_by, reconciled_at,
    CASE WHEN budget_mode='count' AND status='reserved' THEN 'released' ELSE billing_state END
FROM ledger;
DROP TABLE ledger;
ALTER TABLE ledger_next RENAME TO ledger;
CREATE INDEX ledger_user_date ON ledger(user_id, date);
CREATE INDEX ledger_date ON ledger(date);
CREATE INDEX ledger_user_budget_date ON ledger(user_id, budget_mode, date);
CREATE INDEX ledger_pending ON ledger(date, user_id) WHERE billing_state='pending';

CREATE TRIGGER ledger_no_new_legacy BEFORE INSERT ON ledger
WHEN NEW.budget_mode='legacy' OR EXISTS (
    SELECT 1 FROM ledger WHERE user_id=NEW.user_id AND request_id=NEW.request_id AND budget_mode='legacy'
)
BEGIN
    SELECT RAISE(ABORT, 'legacy usage is read-only');
END;
CREATE TRIGGER ledger_no_legacy_update BEFORE UPDATE ON ledger
WHEN OLD.budget_mode='legacy' OR NEW.budget_mode='legacy'
     OR NEW.user_id<>OLD.user_id OR NEW.request_id<>OLD.request_id
BEGIN
    SELECT RAISE(ABORT, 'immutable ledger identity');
END;
CREATE TRIGGER ledger_no_legacy_delete BEFORE DELETE ON ledger
WHEN OLD.budget_mode='legacy'
BEGIN
    SELECT RAISE(ABORT, 'legacy usage is read-only');
END;
