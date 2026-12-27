# Architecture

Dependencies point one way: `api → infra → core`, and `api → core`. Never the other way.

- `core` is the domain and its rules: value types, error enums, storage and adapter traits, and
  the services (`AuthService`). It has no SQL, HTTP, file IO or tokio runtime, so its services are
  tested with in-memory adapters; `cargo tree -p rewardio-core -e normal` shows no sqlx and no
  axum. It gets the time from the `Clock` trait and hashes passwords through the `PasswordHasher`
  trait; session tokens (`getrandom`, `sha2`) are plain functions of the domain.
- `infra` implements the `core` traits (`PostgresAuthStore`, `Argon2Hasher`, `SmtpMailer`) and turns
  sqlx errors into `StoreError`. It has no business rules and no HTTP types.
- `api` is the only binary. Handlers reach the services through `AppState`; only `main.rs` and tests
  name concrete `infra` types.
- `testing` holds the in-memory adapters and the contract tests that every storage implementation
  passes. Only `[dev-dependencies]` name it.
- Traits used as `Arc<dyn …>` are `Send + Sync + fmt::Debug` and use `#[async_trait]`. A service has
  no trait of its own: there is one implementation, and tests replace what is below it.
- In development the Vite dev server proxies `/api` to the backend; in production the backend serves
  the built frontend itself (`FRONTEND_DIR`). Either way everything is one origin, and every backend
  route lives under `/api/`.

## Features

Each crate keeps a feature in one directory with the feature's name, and `auth` is the example:

| Where | What |
| --- | --- |
| `core/src/<feature>/` | Value types, rules, error enum, store trait, service. A service that grows is split into files by area (`auth/service/`) |
| `infra/src/<feature>/` | The PostgreSQL store and other adapters |
| `api/src/<feature>/` | `routes.rs` (`router()`), `handlers.rs`, `dto.rs`, `error.rs` (errors → statuses) |
| `api/src/app.rs` | Merges the feature's `router()`; nothing else there knows the feature |
| `testing/src/` | The in-memory store and the contract tests |
| `frontend/src/features/<feature>/` | Pages, state and API calls |

- **Parse, don't validate**: input becomes a type that is valid once made (`Login`, `Email`,
  `NewPassword`) at the edge, and services take those types.
- **What must happen together is one store method**, done in one transaction. A service never puts
  such steps together itself, because it can be interrupted between them.
- **Side effects outside the database** (an email) go through a queue table written in the same
  transaction, and a background task does them, as `email_outbox` does.

## Easy to miss

- A new setting needs a field on `Config`, its default in `Config::load`, a line in the
  hand-written `Debug` (redacted if it is a secret), and an entry in `.env.example` or
  `docker-compose.yml` if Docker needs it. Variables are read as `NAME` or `REWARDIO__NAME`.
- A new crate goes in `crates/` and ends its `Cargo.toml` with `[lints] workspace = true`;
  without that line the workspace lints silently do not apply to it.
