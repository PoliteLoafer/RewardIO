-- Counts the times a user has chosen a new password. A session opens only if the version is still
-- the one whose hash was checked, so a sign-in that overlaps a password change leaves no session
-- behind on the old password.
ALTER TABLE users ADD COLUMN password_version INTEGER NOT NULL DEFAULT 1;

-- Emails to send. A request only adds a row; a background task sends it, and tries again if that
-- fails. The row holds no token: it is made when the email is sent, and only its hash goes to
-- email_links. The limit on emails per user counts these rows, except the failed ones.
CREATE TABLE IF NOT EXISTS email_outbox (
    id BIGSERIAL PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    purpose VARCHAR(16) NOT NULL CHECK (purpose IN ('verify_email', 'reset_password')),
    status VARCHAR(16) NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'sent', 'failed', 'cancelled')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    requested_at TIMESTAMPTZ NOT NULL,
    next_attempt_at TIMESTAMPTZ NOT NULL
);

-- For the sender, which looks for the next pending email every few seconds.
CREATE INDEX IF NOT EXISTS email_outbox_pending_idx
    ON email_outbox (next_attempt_at) WHERE status = 'pending';
-- For the limit, which counts a user's recent emails of one purpose.
CREATE INDEX IF NOT EXISTS email_outbox_user_purpose_requested_idx
    ON email_outbox (user_id, purpose, requested_at);
-- For the purge.
CREATE INDEX IF NOT EXISTS email_outbox_requested_at_idx ON email_outbox (requested_at);

-- Links are no longer counted, so the purge deletes them by expiry instead of by age.
DROP INDEX IF EXISTS email_links_created_at_idx;
CREATE INDEX IF NOT EXISTS email_links_expires_at_idx ON email_links (expires_at);
