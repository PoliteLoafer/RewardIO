# Backend authentication

How sign-up, sign-in, sessions, email verification and password reset work in the Rust backend.
The code is the source of truth: when it changes, these documents change with it.

| Document | What it covers |
| --- | --- |
| [classes.md](classes.md) | Class diagrams: the types in each crate and how they depend on each other |
| [behavior.md](behavior.md) | Sequence and state diagrams: what each request does step by step, how a session and a login lockout change state, and what happens when something fails |
| [data.md](data.md) | Data diagrams: the tables, what is stored where, how long it is kept, and what a leak of each store exposes |
| [api.md](api.md) | The HTTP API for the frontend: endpoints, bodies, status codes, the cookie and error handling |

## In short

- An account has a login, a display name, an email and a password. Sign-up creates the account;
  it does not sign the user in.
- Sign-in starts a **server-side session**. The browser gets a random token in an `HttpOnly`
  cookie; PostgreSQL keeps only the token's SHA-256. There are no JWTs: ending a session deletes
  its row, and the next request with that cookie is refused.
- Passwords are hashed with **Argon2id keyed with a pepper**. The pepper lives only in the
  environment, so a leaked database or backup does not let anyone guess passwords offline. This
  matters because people reuse passwords on other sites.
- Password guessing is slowed twice: **per login** (a lockout stored in PostgreSQL) and **per
  client IP** (a counter in memory).
- **Emailed links** verify the address and reset a forgotten password. A link carries a random
  token, works once and expires (24 h to verify, 1 h to reset); PostgreSQL keeps only its
  SHA-256. A user gets at most one email a minute and five a day of each kind. In development
  every email goes to Mailpit (http://localhost:8025), not to a real mailbox.
- An unverified email restricts nothing yet. A password reset verifies the email too, and ends
  every session.
- Not implemented: changing the email, two-factor authentication, sign-in through Google or
  other providers, and admin endpoints. Blocking a user and making an admin are done in SQL (see
  [Operations](#operations)).

```mermaid
flowchart LR
    browser["Browser<br/>(React app)"]
    proxy["Vite dev server<br/>proxies /api"]
    subgraph api["crate api (HTTP)"]
        layers["Middleware<br/>cross-site check, per-IP limit,<br/>body limit, timeout"]
        handlers["Auth handlers<br/>AuthUser, SessionCookie"]
    end
    subgraph core["crate core (rules)"]
        service["AuthServiceImpl"]
    end
    subgraph infra["crate infra (adapters)"]
        repos["PostgreSQL repositories"]
        hasher["Argon2Hasher"]
        mailer["SmtpMailer<br/>queue + delivery task"]
    end
    db[("PostgreSQL<br/>users, sessions,<br/>login_attempts, email_links")]
    env[/"Environment<br/>PASSWORD_PEPPER, SMTP_URL"/]
    smtp[("SMTP server<br/>Mailpit in development")]

    browser -- "JSON + session cookie" --> proxy --> layers --> handlers --> service
    service --> repos --> db
    service --> hasher
    service --> mailer --> smtp
    env -. "read at startup" .-> hasher
    env -. "read at startup" .-> mailer
```

## Where the code is

| Crate | Path | What it holds |
| --- | --- | --- |
| `core` | `crates/core/src/services/auth.rs` | `AuthService` and `AuthServiceImpl`: every auth use case |
| | `crates/core/src/domain/user.rs`, `password.rs`, `token.rs`, `session.rs`, `login_attempts.rs`, `email_link.rs` | Value types and rules: validation, tokens, session timeouts, lockout policy, email link lifetimes and limits |
| | `crates/core/src/repositories/` | Storage traits: `UserRepository`, `SessionRepository`, `LoginAttemptRepository`, `EmailLinkRepository` |
| | `crates/core/src/services/password_hasher.rs`, `mailer.rs`, `clock.rs` | `PasswordHasher`, `Mailer` and `Clock` traits |
| | `crates/core/src/errors.rs` | `AuthError`, `HashError`, `RepositoryError` (`MailError` is in `mailer.rs`) |
| `infra` | `crates/infra/src/password_hasher.rs` | `Argon2Hasher`, `Pepper`, `HashCost` |
| | `crates/infra/src/mailer.rs` | `SmtpMailer`, `MailSettings`: the email texts and SMTP delivery |
| | `crates/infra/src/user_repository.rs`, `session_repository.rs`, `login_attempt_repository.rs`, `email_link_repository.rs` | PostgreSQL implementations |
| | `crates/infra/src/memory.rs` | In-memory implementations and `RecordingMailer` for the API tests (`memory` feature) |
| `api` | `crates/api/src/auth/` | Handlers, DTOs, the `AuthUser` extractor, `SessionCookie` |
| | `crates/api/src/security/` | Cross-site write check, per-IP rate limit, `ClientIp` |
| | `crates/api/src/app.rs` | Routes and the layers around them |
| | `crates/api/src/main.rs` | Wiring, startup checks, the purge task |
| | `crates/api/migrations/20261219074516_auth_sessions_and_lockout.up.sql`, `20261222201037_email_verification_and_password_reset.up.sql` | The auth schema |

## Limits and timings

| What | Value | Defined in |
| --- | --- | --- |
| Login | 3 to 32 characters of `a-z 0-9 . _ -`, starting with a letter or digit; trimmed and lower-cased | `LOGIN_MIN_CHARS`, `LOGIN_MAX_CHARS` |
| Email | Up to 254 characters, `local@domain.tld` shape; trimmed and lower-cased | `EMAIL_MAX_CHARS` |
| Name | 1 to 100 characters, no control characters; trimmed | `NAME_MAX_CHARS` |
| New password | 15 to 128 characters, not equal to the login or email; no composition rules | `PASSWORD_MIN_CHARS`, `PASSWORD_MAX_CHARS` |
| Password hash | Argon2id, 64 MiB, 3 passes, 1 lane, with a pepper | `HashCost::RECOMMENDED` |
| Hashing at once | One per CPU; a request waits up to 5 s for a slot, then gets 503 | `main.rs`, `SLOT_WAIT` |
| Session and link token | 32 random bytes from the OS, 43 characters in the cookie or link | `TOKEN_BYTES` |
| Session lifetime | Ends after 30 min without requests or 12 h after sign-in | `SESSION_*_TIMEOUT_SECS` |
| Session activity | `last_seen_at` is written at most once a minute | `TOUCH_INTERVAL` |
| Lockout per login | 5 attempts, then 30 s, doubling up to 15 min | `LockoutPolicy::DEFAULT` |
| Failed attempts kept | Until a successful sign-in, or 1 day after the last attempt | `FORGET_ATTEMPTS_AFTER` |
| Per-IP limit | 20 requests a minute to sign-up, sign-in, password change, email verification, new verification email, forgot password and password reset together | `PASSWORD_REQUESTS_PER_MINUTE` |
| Link lifetime | 24 h to verify an email, 1 h to reset a password; each works once | `LinkPurpose::lifetime` |
| Emails per user | Of each kind: one a minute, five a day | `EmailLinkPolicy::DEFAULT` |
| Mail queue | 100 emails waiting; past that, new ones are dropped; 10 s per delivery | `QUEUE_CAPACITY`, `SMTP_TIMEOUT` |
| Request body | 16 KiB at most | `MAX_BODY_BYTES` |
| Request time | 15 s at most, then 503 | `REQUEST_TIMEOUT` |
| Cleanup | Expired sessions, stale attempts and email links older than a day are deleted every 10 min | `PURGE_INTERVAL` |

## Settings

Each variable can also be set as `REWARDIO__<NAME>`, which wins over the plain name. The full
list is in `.env.example`.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PASSWORD_PEPPER` | none; the server does not start without it | `<id>:<base64 secret of 32+ bytes>`, for example `v1:…` from `openssl rand -base64 32` |
| `PASSWORD_PEPPER_PREVIOUS` | empty | The pepper before the last rotation, with a different id |
| `AUTH_COOKIE_SECURE` | `true` | `true`: cookie `__Host-rewardio_session` with `Secure`. `false`: `rewardio_session` without it, only for local plain HTTP that the browser refuses secure cookies on |
| `SESSION_IDLE_TIMEOUT_SECS` | `1800` | Idle timeout; must not exceed the absolute one |
| `SESSION_ABSOLUTE_TIMEOUT_SECS` | `43200` | Absolute timeout; also the cookie's `Max-Age` |
| `TRUSTED_PROXY_HOPS` | `0` | Reverse proxies in front of the backend that append to `X-Forwarded-For`. With `0` the header is ignored |
| `SMTP_URL` | `smtp://localhost:1025` (Mailpit); Docker Compose sets `smtp://mailpit:1025` | Where emails go out. Plain `smtp://` only for a local catcher (the server warns at startup); for a real service `smtps://user:password@host:465` or `smtp://user:password@host:587?tls=required`. Holds a secret |
| `MAIL_FROM` | `RewardIO <no-reply@rewardio.localhost>` | The sender. Its domain needs SPF, DKIM and DMARC records, or the emails land in spam |
| `PUBLIC_URL` | `http://localhost:5173` | The site the links open (`/verify-email`, `/reset-password`). Never taken from a request |

## Operations

All of these take effect at once; no restart is needed.

```sql
-- Block a user: sign-in with the right password answers 403, and each of their sessions is
-- refused and deleted when it is next used.
UPDATE users SET status = 'blocked' WHERE login = 'alice';
-- Unblock. Sessions not used while the user was blocked work again; to prevent that, also sign
-- the user out everywhere (below) when blocking.
UPDATE users SET status = 'active' WHERE login = 'alice';
-- Make an admin (sign-up only creates plain users).
UPDATE users SET role = 'admin' WHERE login = 'alice';
-- Lift a lockout before it expires.
DELETE FROM login_attempts WHERE login_key = 'alice';
-- Sign a user out everywhere.
DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE login = 'alice');
-- Mark an email as verified by hand.
UPDATE users SET email_verified_at = now() WHERE login = 'alice';
-- Let a user get emails again before the limit frees up (also cancels their unused links).
DELETE FROM email_links WHERE user_id = (SELECT id FROM users WHERE login = 'alice');
```

**Going to production with email.** Point `SMTP_URL` at a mail service with TLS, set
`MAIL_FROM` to an address on your domain with SPF, DKIM and DMARC records, and set `PUBLIC_URL`
to the site's real `https://` address. Until then, nothing reaches a real mailbox.

**Rotating the pepper.** Move the current value to `PASSWORD_PEPPER_PREVIOUS`, set
`PASSWORD_PEPPER` to a new value with a new id (`v2:…`) and restart. Each user's hash is
replaced at their next sign-in. Once no hash names the old id
(`SELECT count(*) FROM users WHERE password_hash LIKE '%keyid=djE$%'` for `v1`; the id is
base64 in the hash), the previous pepper can be removed. A hash whose pepper is unknown fails
with 500, so never remove it earlier and never change the secret behind an id in use.

**Losing the pepper** makes every stored password unusable: every user would have to reset their
password by email. Back it up apart from the database.

## Tests

| Level | File | What it checks |
| --- | --- | --- |
| Domain | Unit tests in `crates/core/src/domain/*.rs` | Validation, token format, session timeouts, lockout and email limit arithmetic |
| Service | `crates/core/tests/auth_tests.rs` | Every use case of `AuthServiceImpl`, with in-memory fakes, a fake hasher and a `ManualClock` |
| Hasher | Unit tests in `crates/infra/src/password_hasher.rs` | Argon2id format, pepper, rotation, rehash, errors |
| Mailer | Unit tests in `crates/infra/src/mailer.rs` | Email texts and links, settings checks, the composed message; no SMTP server |
| PostgreSQL | `crates/infra/tests/postgres_tests.rs` | The SQL of the four repositories, including concurrent lockout counting and the concurrent email limit; runs only with `REWARDIO_TEST_DATABASE_URL` |
| HTTP | `crates/api/tests/auth_tests.rs`, `security_tests.rs` | Status codes, bodies, cookies, headers, cross-site and rate limits through the real router |
