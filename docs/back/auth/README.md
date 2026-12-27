# Backend authentication

How sign-up, sign-in, sessions, email verification and password reset work in the Rust backend.
The code is the source of truth: when it changes, these documents change with it.

| Document | What it covers |
| --- | --- |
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
  SHA-256. The emails wait in a **queue in PostgreSQL** and are sent in the background, with
  retries, so they survive an outage of the mail server and a restart. A user gets at most one of
  each kind a minute, and five verification emails a day or three reset emails an hour. In
  development every email goes to Mailpit (http://localhost:8025), not to a real mailbox.
- **What must happen together is one transaction**: a password change or reset, for example, sets
  the password, ends the sessions and cancels the links, or does nothing.
- An unverified email restricts nothing yet. A password reset verifies the email too, and ends
  every session.
- Not implemented: changing the email, two-factor authentication, sign-in through Google or
  other providers, and admin endpoints. Blocking a user and making an admin are done in SQL (see
  [Operations](#operations)).

```mermaid
flowchart LR
    browser["Browser<br/>(React app)"]
    proxy["Vite dev server<br/>proxies /api<br/>(development only)"]
    subgraph api["crate api (HTTP)"]
        layers["Middleware<br/>cross-site check, per-IP limit,<br/>body limit, timeout"]
        handlers["Auth handlers<br/>AuthUser, SessionCookie"]
        background["Background tasks<br/>send emails, purge"]
    end
    subgraph core["crate core (rules)"]
        service["AuthService"]
    end
    subgraph infra["crate infra (adapters)"]
        repos["PostgresAuthStore"]
        hasher["Argon2Hasher"]
        mailer["SmtpMailer"]
    end
    db[("PostgreSQL<br/>users, sessions, login_attempts,<br/>email_outbox, email_links")]
    env[/"Environment<br/>PASSWORD_PEPPER, SMTP_URL"/]
    smtp[("SMTP server<br/>Mailpit in development")]

    browser -- "JSON + session cookie" --> proxy --> layers --> handlers --> service
    background --> service
    service --> repos --> db
    service --> hasher
    service --> mailer --> smtp
    env -. "read at startup" .-> hasher
    env -. "read at startup" .-> mailer
```

## Where the code is

Each crate keeps the feature in one `auth` directory.

| Crate | Path | What it holds |
| --- | --- | --- |
| `core` | `crates/core/src/auth/service/` | `AuthService`: every auth use case, in `sign_up.rs`, `sessions.rs`, `passwords.rs` and `emails.rs` |
| | `account.rs`, `password.rs`, `session.rs`, `token.rs`, `lockout.rs`, `email.rs` in `crates/core/src/auth/` | Value types that are valid once made (`Login`, `Email`, `DisplayName`, `NewPassword`) and the rules: timeouts, lockout, email limits and retries. Also the `PasswordHasher` and `Mailer` traits |
| | `crates/core/src/auth/store.rs` | The storage traits. Their methods follow the use cases, so each is one transaction |
| | `crates/core/src/auth/error.rs`, `crates/core/src/error.rs` | `AuthError`, `HashError`; `StoreError`, `InvalidInput` |
| `infra` | `crates/infra/src/auth/` | `PostgresAuthStore` (`accounts.rs`, `sessions.rs`, `login_attempts.rs`, `emails.rs`, `rows.rs`), `Argon2Hasher` and `Pepper` (`argon2.rs`), `SmtpMailer` and the email texts (`smtp.rs`) |
| `testing` | `crates/testing/src/` | `MemoryAuthStore`, `FakeHasher`, `RecordingMailer`, `ManualClock`, and the contract tests for storage (`contract.rs`). Only tests depend on it |
| `api` | `crates/api/src/auth/` | Routes, handlers, DTOs, the status of each error, the `AuthUser` extractor, `SessionCookie` |
| | `crates/api/src/security/` | Cross-site write check, per-IP rate limit, `ClientIp` |
| | `crates/api/src/http/` | `ApiError` and `JsonBody`, for every feature |
| | `crates/api/src/app.rs`, `background.rs`, `server.rs`, `main.rs` | The router and its layers; the email and purge tasks; listening and shutdown; wiring and startup checks |
| | `crates/api/migrations/` | The schema; [data.md](data.md) lists the auth migrations |
| Frontend | `frontend/src/features/auth/` | The pages, the session state and the API calls |

## Limits and timings

| What | Value | Defined in |
| --- | --- | --- |
| Login | 3 to 32 characters of `a-z 0-9 . _ -`, starting with a letter or digit; trimmed and lower-cased | `LOGIN_MIN_CHARS`, `LOGIN_MAX_CHARS` |
| Email | Up to 254 ASCII characters, `name@domain.tld` without quotes, brackets or spaces; trimmed and lower-cased | `Email::parse` |
| Name | 1 to 100 characters, no control characters; trimmed | `NAME_MAX_CHARS` |
| New password | 15 to 128 characters, not equal to the login or email; no composition rules | `PASSWORD_MIN_CHARS`, `PASSWORD_MAX_CHARS` |
| Password hash | Argon2id, 64 MiB, 3 passes, 1 lane, with a pepper | `HashCost::RECOMMENDED` |
| Hashing at once | One per CPU; a request waits up to 5 s for a slot, then gets 503 | `main.rs`, `SLOT_WAIT` |
| Session and link token | 32 random bytes from the OS, 43 characters in the cookie or link | `TOKEN_BYTES` |
| Session lifetime | Ends after 30 min without requests or 12 h after sign-in; at most a year | `SESSION_*_TIMEOUT_SECS` |
| Session activity | `last_seen_at` is written at most once a minute | `TOUCH_INTERVAL` |
| Lockout per login | 5 failed attempts, then 30 s, doubling up to 15 min | `LockoutPolicy::DEFAULT` |
| Failed attempts kept | Until a successful sign-in, or 1 day after the last attempt | `FORGET_ATTEMPTS_AFTER` |
| Per-IP limit | 20 requests a minute to sign-up, sign-in, password change, email verification, new verification email, forgot password and password reset together | `AUTH_REQUESTS_PER_MINUTE` |
| Link lifetime | 24 h to verify an email, 1 h to reset a password; each works once | `LinkPurpose::lifetime` |
| Emails per user | One of each kind a minute; five verification emails in 24 h, three reset emails in 1 h. Undelivered ones do not count | `EmailLimits::DEFAULT` |
| Email delivery | The queue is checked every 2 s. A delivery may take 20 s; one that fails is tried again after 1, 2, 4, 8 and 16 min | `EMAIL_POLL_INTERVAL`, `DELIVERY_TIMEOUT`, `DeliveryPolicy::DEFAULT` |
| Request body | 16 KiB at most | `MAX_BODY_BYTES` |
| Request time | 15 s at most, then 503 | `REQUEST_TIMEOUT` |
| Cleanup | Expired sessions and links, stale attempts and emails older than a day are deleted every 10 min | `PURGE_INTERVAL` |
| Shutdown | Requests in flight finish, then background work gets 5 s | `SHUTDOWN_GRACE` |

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
| `TRUSTED_PROXY_HOPS` | `0` | Reverse proxies in front of the backend that append to `X-Forwarded-For`. With `0` the header is ignored. Behind a proxy it must be set, or all clients share one per-IP budget |
| `SMTP_URL` | `smtp://localhost:1025` (Mailpit); Docker Compose sets `smtp://mailpit:1025` | Where emails go out. Plain `smtp://` only for a local catcher (the server warns at startup); for a real service `smtps://user:password@host:465` or `smtp://user:password@host:587?tls=required`. Holds a secret |
| `MAIL_FROM` | `RewardIO <no-reply@rewardio.localhost>` | The sender. Its domain needs SPF, DKIM and DMARC records, or the emails land in spam |
| `PUBLIC_URL` | `http://localhost:5173` | The site the links open (`/verify-email`, `/reset-password`). Never taken from a request |
| `FRONTEND_DIR` | empty; the Docker image sets its own copy | The built site to serve next to the API. Empty: only the API, and the Vite dev server serves the site |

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
-- Let a user get emails again before the limit frees up (drops the ones not sent yet).
DELETE FROM email_outbox WHERE user_id = (SELECT id FROM users WHERE login = 'alice');
-- Emails that are waiting or were given up. A growing number means a problem with SMTP_URL; the
-- log has the reason ("email not sent").
SELECT status, purpose, count(*), max(attempts) FROM email_outbox
WHERE status IN ('pending', 'failed') GROUP BY status, purpose;
```

**Going to production with email.** Point `SMTP_URL` at a mail service with TLS, set
`MAIL_FROM` to an address on your domain with SPF, DKIM and DMARC records, and set `PUBLIC_URL`
to the site's real `https://` address. Until then, nothing reaches a real mailbox.

> **To fix before real emails can go out:** `docker-compose.yml` sets
> `REWARDIO__SMTP_URL=smtp://mailpit:1025`, which overrides `SMTP_URL` from `.env`, so under Docker
> Compose every email ends up in Mailpit whatever `.env` says. Let `.env` override it, and keep
> Mailpit as the default for development:
>
> ```yaml
> - REWARDIO__SMTP_URL=${REWARDIO__SMTP_URL:-smtp://mailpit:1025}
> ```
>
> Then set `REWARDIO__SMTP_URL` in `.env`, not in a committed file: it holds the mail password.

**Going to production behind a reverse proxy.** The proxy terminates TLS and must pass the `Host`
header it received: the cross-site check compares it with `Origin`, and refuses every write if the
proxy replaces it. It must append the client's address to `X-Forwarded-For`, and
`TRUSTED_PROXY_HOPS` must say how many such proxies there are. The backend's image serves the site
itself, so the proxy needs only this one upstream.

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
| Domain | Unit tests in `crates/core/src/auth/*.rs` | Validation, token format, session timeouts, lockout, email limits and retries |
| Service | `crates/core/tests/auth_tests.rs` | Every use case of `AuthService`, with `MemoryAuthStore`, `FakeHasher` and `ManualClock` |
| Storage | `crates/testing/src/contract.rs` | What every implementation of the storage traits must do, concurrent requests included. Runs on `MemoryAuthStore` (`crates/testing/tests/memory_store.rs`) and on PostgreSQL (`crates/infra/tests/postgres_store.rs`), so the fake that the other tests use behaves like the real one. The PostgreSQL run is `ignored` without a server; see `README.md` |
| Hasher | Unit tests in `crates/infra/src/auth/argon2.rs` | Argon2id format, pepper, rotation, rehash, errors |
| Mailer | Unit tests in `crates/infra/src/auth/smtp.rs` | Email texts and links, settings checks, the composed message, a server that rejects or never answers |
| HTTP | `crates/api/tests/auth_tests.rs`, `security_tests.rs`, `routing_tests.rs` | Status codes, bodies, cookies, headers, cross-site and rate limits, unknown routes and the served site, through the real router |
| Background | `crates/api/tests/background_tests.rs` | Sending, purging and shutdown |
| Frontend | `frontend/src/features/auth/auth.test.tsx`, `frontend/src/shared/api.test.ts` | Every page against a fake API, including how the link pages treat the token |

A new storage method gets its contract test in `contract.rs`; adding the name to the list in
`store_contract!` runs it on both implementations.
