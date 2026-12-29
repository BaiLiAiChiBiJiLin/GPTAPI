-- Every existing and newly-created account starts at revision 1.
-- Only account changes advance it, never token counters or login activity.
ALTER TABLE users ADD COLUMN revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0);
