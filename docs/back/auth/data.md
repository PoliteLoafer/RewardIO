# Auth: data

Where authentication data lives, in what form, for how long, and what a leak of each place
exposes. The schema comes from these migrations in `crates/api/migrations/`:

| Migration | Adds | Its down file loses |
| --- | --- | --- |
| `20231027120000_create_users_and_roles` | `users` | Everything |
| `20261219074516_auth_sessions_and_lockout` | `sessions`, `login_attempts`, `users.status` | Sessions, lockouts and who is blocked |
| `20261222201037_email_verification_and_password_reset` | `email_links`, `users.email_verified_at` | Who verified their email, and unused links |
| `20261222205210_email_outbox_and_password_version` | `email_outbox`, `users.password_version` | Emails not sent yet, and the count of recent ones |

## Tables

```mermaid
erDiagram
    users ||--o{ sessions : "signed in through"
    users ||--o{ email_outbox : "to be emailed"
    users ||--o{ email_links : "emailed"
    users {
        serial id PK
        varchar login UK "lower case"
        varchar password_hash "Argon2id PHC string"
        integer password_version "raised by each new password"
        varchar name
        varchar email UK "lower case"
        timestamptz email_verified_at "NULL until verified"
        varchar role "admin or user"
        varchar status "active or blocked"
    }
    sessions {
        bytea token_hash PK "SHA-256 of the cookie token"
        integer user_id FK "ON DELETE CASCADE"
        timestamptz created_at
        timestamptz last_seen_at
        timestamptz expires_at
    }
    login_attempts {
        text login_key PK "login as typed, normalized"
        integer failures
        timestamptz locked_until "NULL when not locked"
        timestamptz updated_at
    }
    email_outbox {
        bigserial id PK
        integer user_id FK "ON DELETE CASCADE"
        varchar purpose "verify_email or reset_password"
        varchar status "pending, sent, failed or cancelled"
        integer attempts
        timestamptz requested_at
        timestamptz next_attempt_at
    }
    email_links {
        bytea token_hash PK "SHA-256 of the emailed token"
        integer user_id FK "ON DELETE CASCADE"
        varchar purpose "verify_email or reset_password"
        varchar email "the address it went to"
        timestamptz created_at
        timestamptz expires_at
    }
```

`login_attempts` has no foreign key on purpose: attempts are counted for every login typed,
whether or not an account has it, so the lockout does not reveal which logins exist.

### `users`

| Column | Type | Constraints | Meaning |
| --- | --- | --- | --- |
| `id` | `SERIAL` | primary key | Internal id; never sent to the client |
| `login` | `VARCHAR(255)` | `NOT NULL`, unique, `CHECK (login = lower(login))` | 3 to 32 characters of `a-z 0-9 . _ -` (the `Login` type checks the alphabet and length) |
| `password_hash` | `VARCHAR(255)` | `NOT NULL` | Argon2id hash with the pepper id, see [Formats](#formats) |
| `password_version` | `INTEGER` | `NOT NULL DEFAULT 1` | Goes up by one with each password change or reset, not with a rehash. A session is stored only if the version is still the one whose hash was checked |
| `name` | `VARCHAR(255)` | `NOT NULL` | Display name, 1 to 100 characters |
| `email` | `VARCHAR(255)` | `NOT NULL`, unique, `CHECK (email = lower(email))` | Unique, but not proof of ownership until `email_verified_at` is set |
| `email_verified_at` | `TIMESTAMPTZ` | | When the user first followed a verification or reset link sent to `email`; `NULL` until then. The API shows it as `email_verified` |
| `role` | `VARCHAR(50)` | `NOT NULL`, `CHECK (role IN ('admin', 'user'))` | Sign-up always writes `user` |
| `status` | `VARCHAR(16)` | `NOT NULL DEFAULT 'active'`, `CHECK (status IN ('active', 'blocked'))` | `blocked`: cannot sign in, sessions stop working |

Logins and emails are stored trimmed and in lower case, so the unique constraints make `Alice` and
`alice` the same account. The `CHECK`s make the database refuse upper case even from a hand-written
`INSERT`. They do not cover the other rules: a login, email or name written by hand that breaks one
makes requests for that user fail with 500, so write only what sign-up would accept.

### `sessions`

| Column | Type | Constraints | Meaning |
| --- | --- | --- | --- |
| `token_hash` | `BYTEA` | primary key, `CHECK (octet_length(token_hash) = 32)` | SHA-256 of the 32-byte token in the cookie |
| `user_id` | `INTEGER` | `NOT NULL`, references `users (id) ON DELETE CASCADE` | Deleting a user deletes their sessions |
| `created_at` | `TIMESTAMPTZ` | `NOT NULL` | Sign-in time |
| `last_seen_at` | `TIMESTAMPTZ` | `NOT NULL` | Last authenticated request, written at most once a minute |
| `expires_at` | `TIMESTAMPTZ` | `NOT NULL` | `created_at` + the absolute timeout (12 h) |

Indexes: `sessions_user_id_idx` (for "sign out everywhere") and `sessions_expires_at_idx` (for
the purge). The idle timeout is not stored: a session is live while
`now < expires_at AND now < last_seen_at + idle timeout`, so a new
`SESSION_IDLE_TIMEOUT_SECS` applies to existing sessions after a restart. A new absolute
timeout applies only to sessions started after it, because `expires_at` is stored.

### `login_attempts`

| Column | Type | Constraints | Meaning |
| --- | --- | --- | --- |
| `login_key` | `TEXT` | primary key | The login typed at sign-in, trimmed and lower-cased; for a password change, the user's login |
| `failures` | `INTEGER` | `NOT NULL`, `CHECK (failures >= 0)` | Attempts since the last success, except those that could not check the password |
| `locked_until` | `TIMESTAMPTZ` | | Attempts before this time are refused with 429 |
| `updated_at` | `TIMESTAMPTZ` | `NOT NULL` | Time of the last counted attempt; the purge uses it |

Index: `login_attempts_updated_at_idx` (for the purge). A row is read and written in one
transaction with `SELECT … FOR UPDATE`, so concurrent attempts for the same login are counted
one after another.

### `email_outbox`

The queue of emails to send, and the record that the email limit counts.

| Column | Type | Constraints | Meaning |
| --- | --- | --- | --- |
| `id` | `BIGSERIAL` | primary key | |
| `user_id` | `INTEGER` | `NOT NULL`, references `users (id) ON DELETE CASCADE` | Who gets it, at the address they have when it is sent |
| `purpose` | `VARCHAR(16)` | `NOT NULL`, `CHECK (purpose IN ('verify_email', 'reset_password'))` | Which email |
| `status` | `VARCHAR(16)` | `NOT NULL DEFAULT 'pending'`, `CHECK (status IN ('pending', 'sent', 'failed', 'cancelled'))` | See [Sending email](behavior.md#sending-email). All but `failed` count toward the limit |
| `attempts` | `INTEGER` | `NOT NULL DEFAULT 0`, `CHECK (attempts >= 0)` | Deliveries started |
| `requested_at` | `TIMESTAMPTZ` | `NOT NULL` | The email limit and the purge use it |
| `next_attempt_at` | `TIMESTAMPTZ` | `NOT NULL` | When a pending email is due |

Indexes: `email_outbox_pending_idx` (pending rows only, for the sender),
`email_outbox_user_purpose_requested_idx` (for the limit) and `email_outbox_requested_at_idx` (for
the purge). An email is queued in a transaction that first locks the user's row
(`SELECT … FOR NO KEY UPDATE`), so parallel requests count each other's emails. The sender takes a
row with `FOR UPDATE SKIP LOCKED`, so two senders never take the same one.

### `email_links`

| Column | Type | Constraints | Meaning |
| --- | --- | --- | --- |
| `token_hash` | `BYTEA` | primary key, `CHECK (octet_length(token_hash) = 32)` | SHA-256 of the 32-byte token in the emailed link |
| `user_id` | `INTEGER` | `NOT NULL`, references `users (id) ON DELETE CASCADE` | Whose link it is |
| `purpose` | `VARCHAR(16)` | `NOT NULL`, `CHECK (purpose IN ('verify_email', 'reset_password'))` | What the link does; a token of one purpose is unknown to the other |
| `email` | `VARCHAR(255)` | `NOT NULL` | The address the link went to. If the user's address is different by the time the link is used, the link is refused |
| `created_at` | `TIMESTAMPTZ` | `NOT NULL` | When it was sent |
| `expires_at` | `TIMESTAMPTZ` | `NOT NULL` | `created_at` + 24 h (verification) or 1 h (reset) |

Indexes: `email_links_user_purpose_created_idx` (for deleting a user's links of one purpose) and
`email_links_expires_at_idx` (for the purge). A link is used in a transaction that locks the user's
row first and then looks the link up, so of two requests with one link the second finds it gone.

## How secrets move

What the browser sends, what the server computes from it, and what is kept.

```mermaid
flowchart LR
    subgraph browser["Browser"]
        form["Sign-in form:<br/>login, password"]
        cookie["HttpOnly cookie:<br/>session token"]
        page["Verify or reset page:<br/>link token from the URL fragment"]
    end
    mailbox[/"User's mailbox"/]
    subgraph backend["Backend, in memory for one request"]
        password["Password<br/>wiped when dropped"]
        argon["Argon2id"]
        rng["OS random generator<br/>32 bytes"]
        sha["SHA-256"]
    end
    env[/"Environment:<br/>PASSWORD_PEPPER"/]
    subgraph db["PostgreSQL"]
        hash["users.password_hash"]
        token_hash["sessions.token_hash"]
        key["login_attempts.login_key"]
        link_hash["email_links.token_hash"]
    end

    form -- password --> password --> argon
    env -- "pepper, read at startup" --> argon
    argon -- "new hash: sign-up, password change" --> hash
    hash -- "stored hash: sign-in" --> argon
    form -- "login, normalized" --> key
    rng -- "new token" --> cookie
    rng -- "new token" --> sha
    cookie -- "token, every request" --> sha
    sha --> token_hash
    rng -- "new link token, by email" --> mailbox
    mailbox -- "the user opens the link" --> page
    page -- "token, once" --> sha
    sha --> link_hash
```

| Secret | In the browser | In the backend | In PostgreSQL | In logs |
| --- | --- | --- | --- | --- |
| Password | Typed; sent in the request body | Only during the request; wiped when dropped | Never | Never |
| Password hash | Never | Only while checking | `users.password_hash` | Never |
| Pepper | Never | Process memory, from the environment | Never; each hash holds only the pepper's id | Never |
| Session token | `HttpOnly` cookie; JavaScript cannot read it | Only during the request | Never; only its SHA-256 | Never |
| Link token (verify, reset) | In the email, then in the URL fragment of the page that posts it | Only while the email is sent, and during the request that uses it | Never; only its SHA-256. The queue of emails holds no token | Never |
| SMTP password | Never | Process memory, from `SMTP_URL` | Never | Never |
| Login typed at sign-in | Typed | Only during the request | `login_attempts.login_key`, for up to a day | Never for a failed sign-in |

Types that hold a secret (`Password`, `PasswordHash`, `SecretToken`, `Pepper`, `Config`,
`MailSettings`, and the request DTOs with a link token) print
`<redacted>` in `Debug`, so they cannot reach a log line or panic message by accident. Audit
events (log target `audit`) carry a `user_id` and what happened, never a login, password or
token.

`login_attempts.login_key` holds whatever was typed into the login field, if it has the shape
of a login. When someone types their password into that field by mistake and it fits the login
rules (3 to 32 characters of `a-z 0-9 . _ -`), it is stored there until a day after the last
attempt.

## What a leak exposes

| Leaked | The attacker gets | What still protects users |
| --- | --- | --- |
| The database, or a backup of it | Logins, names, emails, roles and who verified their email. Password hashes, session token hashes and link token hashes | A hash cannot be checked without the pepper, so passwords cannot be guessed offline. A token hash cannot be turned back into a cookie or a link, so no session or reset can be taken over |
| The database and the pepper | Offline guessing of passwords | Each guess costs an Argon2id hash with 64 MiB and 3 passes, and every hash has its own salt. The 15-character minimum puts most passwords out of reach; common or predictable ones remain at risk |
| The logs | User ids, event names, client IPs that hit the rate limit, request paths | No passwords, hashes, tokens, peppers or typed logins |
| One session cookie | That session, until it ends | Ends after 30 min idle or 12 h; logout-all or a password change ends it at once. `HttpOnly` keeps it from scripts on the page, and `SameSite=Strict` keeps it off requests from other sites |
| A user's mailbox | A password reset, and so the account | Inherent to any email-based reset; the link lasts 1 h and works once. Only a second factor (not implemented) would stop it |
| An unused reset link | The account, until the link expires (1 h) or is used | A password change or another successful reset deletes it |

The pepper must therefore never be stored next to the database or its backups, and it must be
backed up somewhere else: without it no stored password can be checked again.

## Formats

**Password hash** (`users.password_hash`), a PHC string:

```text
$argon2id$v=19$m=65536,t=3,p=1,keyid=djE$<salt: 22 characters>$<hash: 43 characters>
```

| Part | Meaning |
| --- | --- |
| `argon2id`, `v=19` | Algorithm and version (0x13) |
| `m=65536,t=3,p=1` | 64 MiB of memory, 3 passes, 1 lane (`HashCost::RECOMMENDED`) |
| `keyid=djE` | The id of the pepper used, in unpadded base64 (`djE` is `v1`, `djI` is `v2`). The pepper itself is not in the hash |
| salt | 16 random bytes, new for every hash |
| hash | 32 bytes of Argon2id output |

A sign-in reads the cost and the pepper id from the stored hash. If either differs from the
current settings, the password is hashed again with the current ones after a successful check.

**Session cookie value**: the 32-byte token in unpadded base64url, 43 characters. Anything else
is refused before the database is asked.

**Link token**: the same format (`SecretToken`), after `#token=` in the link:
`<PUBLIC_URL>/verify-email#token=<43 characters>` or `<PUBLIC_URL>/reset-password#token=<43 characters>`.

## Value mapping

| Value | PostgreSQL | Rust | JSON sent to the client |
| --- | --- | --- | --- |
| Role | `'admin'`, `'user'` | `UserRole::Admin`, `UserRole::User` | `"Admin"`, `"User"` |
| Status | `'active'`, `'blocked'` | `UserStatus::Active`, `UserStatus::Blocked` | never sent |
| User id | `SERIAL` | `UserId(i32)` | never sent |
| Session and link key | `BYTEA`, 32 bytes | `TokenHash([u8; 32])` | never sent |
| Email verified | `email_verified_at`, `NULL` or a time | `User::email_verified: bool` | `email_verified: true` or `false` |
| Link purpose | `'verify_email'`, `'reset_password'` | `LinkPurpose::VerifyEmail`, `LinkPurpose::ResetPassword` | never sent |
| Password version | `INTEGER` | `PasswordVersion(i32)` | never sent |

The mapping between the database strings and the enums is in `crates/infra/src/auth/rows.rs`, and
the one to JSON in `crates/api/src/auth/dto.rs`. An unknown value in the database is an error
(500), not a default.

## Retention

| Data | Deleted when |
| --- | --- |
| A user | Never by the application; deleting the row also deletes the user's sessions, emails and links |
| A session | Logout; logout-all; password change or reset (all the user's sessions); a new sign-in from the same browser; the next request after it expired or the user was blocked; the purge every 10 minutes once it expired |
| An email link | Verifying the email (all the user's verification links); a password change (all their reset links); a password reset (all their links); the purge, once it expired |
| A queued email | The purge, a day after it was requested, sent or not |
| `email_verified_at` | Never cleared by the application |
| A login's attempts | A successful sign-in or password check; the purge, once a day has passed since the last attempt |
