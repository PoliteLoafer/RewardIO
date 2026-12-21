-- Loses data: every session (all users are signed out), the lockout state and the user
-- statuses. Password hashes stay, but the code from before this migration cannot check
-- Argon2id hashes, so no account can sign in after a rollback.
DROP TABLE IF EXISTS login_attempts;
DROP TABLE IF EXISTS sessions;

ALTER TABLE users
    DROP CONSTRAINT IF EXISTS users_email_lower_case,
    DROP CONSTRAINT IF EXISTS users_login_lower_case,
    DROP COLUMN IF EXISTS status;

ALTER TABLE users RENAME COLUMN password_hash TO password;
