---
paths:
  - "crates/api/src/auth/**"
  - "crates/api/src/config.rs"
  - "crates/api/src/app.rs"
  - "crates/core/src/services/auth.rs"
  - "crates/core/src/domain/user.rs"
  - "**/Cargo.toml"
  - "Cargo.lock"
  - ".cargo/audit.toml"
  - "docker-compose.yml"
  - ".env.example"
---

# Security rules

## Sensitive data

Sensitive: passwords, password hashes, session tokens, cookie values, `auth_secret`, and
`postgres_url` (it contains the database password).

- Never put them in logs, error messages, panic messages or responses.
- Types that hold one implement `Debug` by hand and print `<redacted>` instead (`User`,
  `Config`, `SignupRequest`, `SigninRequest`, `SessionManager`), with a test that the value does
  not appear in the output. A new secret field goes into that redaction and its test.
- `.env` holds real values and is blocked in `.claude/settings.json`; `.env.example` is the
  template.

## Passwords

- `AuthServiceImpl::sign_up` hashes with bcrypt (`DEFAULT_COST`) before saving, and `sign_in`
  checks with `bcrypt::verify`. Passwords are never stored, compared or returned in plain text.
- Sign-in failures should not reveal whether a login exists. Today they do (404 for an unknown
  login, 401 for a wrong password); fixing it is a known follow-up that changes the API, its
  tests and the frontend together.

## Sessions

- A session is an HS256 JWT in the `rewardio_auth` cookie: `HttpOnly`, `SameSite=Strict`, and
  `Secure` unless `auth_cookie_secure` is false (only for local plain HTTP). `exp` is validated.
- Claims carry what the UI needs (login, name, email, role) and never the password or its hash.
- Logout revokes the token's `jti` in memory: revocation is lost on restart and not shared
  between instances. Keep that in mind before running more than one backend.
- `SessionManager::new` rejects an empty secret. The default `dev-only-change-me` is for local
  development only; deployments set `REWARDIO__AUTH_SECRET`.
- CORS is `CorsLayer::permissive()` for development. Restrict the origins before the API is
  exposed, and never combine any-origin with credentials.

## Dependencies

`cargo audit` (RustSec) must pass; CI runs it on every push and pull request, and daily.
Its configuration, `.cargo/audit.toml`, also fails on unmaintained, unsound and yanked crates.

- Before adding a dependency, prefer a widely used, maintained crate and enable only the
  features you use. Run `cargo audit` after every change to a `Cargo.toml` or `Cargo.lock`.
- When an advisory appears, update first (`cargo update -p <crate>`, or a newer version of the
  crate that pulls it in). `cargo audit` reads `Cargo.lock` only, and the lockfile also lists
  crates that are never built (for example sqlx's sqlite and mysql drivers); check with
  `cargo tree -i <crate> --target all`.
- Ignore an advisory in `.cargo/audit.toml` only when no fixed version can be used, with a
  comment saying why it does not reach this service. Never ignore one just to make CI pass.
