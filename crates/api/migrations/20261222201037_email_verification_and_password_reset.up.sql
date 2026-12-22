-- NULL until the user follows a verification link (or a password reset link, which proves the
-- same). Existing users start unverified.
ALTER TABLE users ADD COLUMN email_verified_at TIMESTAMPTZ;

-- Links sent by email. The email carries a random token; only its SHA-256 is stored here, so a
-- leaked table opens no link. A link works once: using it deletes the row.
CREATE TABLE IF NOT EXISTS email_links (
    token_hash BYTEA PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    purpose VARCHAR(16) NOT NULL CHECK (purpose IN ('verify_email', 'reset_password')),
    -- The address the link went to: the link proves only that one.
    email VARCHAR(255) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);

-- The daily limit counts a user's recent links of one purpose; the purge deletes by age.
CREATE INDEX IF NOT EXISTS email_links_user_purpose_created_idx
    ON email_links (user_id, purpose, created_at);
CREATE INDEX IF NOT EXISTS email_links_created_at_idx ON email_links (created_at);
