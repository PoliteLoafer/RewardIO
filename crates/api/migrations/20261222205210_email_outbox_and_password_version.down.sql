-- Loses data: the emails not sent yet, and the count of recent ones, so the limit on emails per
-- user starts over.
DROP INDEX IF EXISTS email_links_expires_at_idx;
CREATE INDEX IF NOT EXISTS email_links_created_at_idx ON email_links (created_at);

DROP TABLE IF EXISTS email_outbox;

ALTER TABLE users DROP COLUMN IF EXISTS password_version;
