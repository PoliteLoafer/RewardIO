-- Loses data: which users verified their email, and the links not used yet.
DROP TABLE IF EXISTS email_links;

ALTER TABLE users DROP COLUMN IF EXISTS email_verified_at;
