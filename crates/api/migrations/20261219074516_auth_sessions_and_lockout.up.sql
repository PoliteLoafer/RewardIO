-- There were no accounts before this migration, so it converts no data.
ALTER TABLE users RENAME COLUMN password TO password_hash;

-- Logins and emails are compared case-insensitively: the service stores them in lower case.
ALTER TABLE users
    ADD COLUMN status VARCHAR(16) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'blocked')),
    ADD CONSTRAINT users_login_lower_case CHECK (login = lower(login)),
    ADD CONSTRAINT users_email_lower_case CHECK (email = lower(email));

-- Server-side sessions. The cookie holds a random token; only its SHA-256 is stored here.
CREATE TABLE IF NOT EXISTS sessions (
    token_hash BYTEA PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL,
    last_seen_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS sessions_user_id_idx ON sessions (user_id);
CREATE INDEX IF NOT EXISTS sessions_expires_at_idx ON sessions (expires_at);

-- Sign-in attempts per login, for the lockout. Keyed by the login as typed (normalized), whether
-- or not an account has it.
CREATE TABLE IF NOT EXISTS login_attempts (
    login_key TEXT PRIMARY KEY,
    failures INTEGER NOT NULL CHECK (failures >= 0),
    locked_until TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS login_attempts_updated_at_idx ON login_attempts (updated_at);
