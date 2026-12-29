-- Existing accounts and new administrators start with all seven operations.
-- Changing these flags never starts an operation or stores its content.
ALTER TABLE users ADD COLUMN operation_mask INTEGER NOT NULL DEFAULT 127
    CHECK (typeof(operation_mask) = 'integer' AND operation_mask BETWEEN 0 AND 127);
