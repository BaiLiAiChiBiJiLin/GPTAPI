-- All money is integer millionths of a US dollar. Existing requests stay
-- count-based even when an account later switches to a money budget.
ALTER TABLE users ADD COLUMN budget_mode TEXT NOT NULL DEFAULT 'count'
    CHECK (budget_mode IN ('count', 'monthly', 'platform'));
ALTER TABLE users ADD COLUMN monthly_micros INTEGER NOT NULL DEFAULT 0
    CHECK (typeof(monthly_micros) = 'integer' AND monthly_micros >= 0);
ALTER TABLE ledger ADD COLUMN budget_mode TEXT NOT NULL DEFAULT 'count'
    CHECK (budget_mode IN ('count', 'monthly', 'platform'));
ALTER TABLE ledger ADD COLUMN hold_micros INTEGER NOT NULL DEFAULT 0
    CHECK (typeof(hold_micros) = 'integer' AND hold_micros >= 0);
ALTER TABLE ledger ADD COLUMN reconciled_by TEXT REFERENCES users(id);
ALTER TABLE ledger ADD COLUMN reconciled_at INTEGER;
-- Keep the original hold for comparison with the final cost, including
-- overages. A manual settlement is audited on the same unique request row.
ALTER TABLE ledger ADD COLUMN billing_state TEXT NOT NULL DEFAULT 'legacy'
    CHECK (
        (reconciled_by IS NULL AND reconciled_at IS NULL OR
         reconciled_by IS NOT NULL AND typeof(reconciled_at) = 'integer' AND billing_state = 'settled')
        AND (
            (budget_mode = 'count' AND hold_micros = 0 AND billing_state = 'legacy')
            OR
            ((budget_mode = 'platform' OR (budget_mode = 'monthly' AND hold_micros > 0)) AND source = 'team' AND (
                (billing_state = 'held' AND status IN ('reserved', 'forwarded') AND cost_micros IS NULL)
                OR (billing_state = 'released' AND status = 'interrupted' AND cost_micros IS NULL)
                OR (billing_state = 'pending' AND status IN ('success', 'failed', 'interrupted') AND cost_micros IS NULL)
                OR (billing_state = 'settled' AND status IN ('success', 'failed', 'interrupted') AND typeof(cost_micros) = 'integer')
            ))
        )
    );
CREATE INDEX ledger_user_budget_date ON ledger(user_id, budget_mode, date);
CREATE INDEX ledger_pending ON ledger(date, user_id) WHERE billing_state = 'pending';
