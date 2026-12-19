# Architecture

Dependencies point one way: `api → infra → core`, and `api → core`. Never the other way.

- `core` is the domain and its rules: entities, error enums, repository and service traits, and
  `AuthServiceImpl`. It has no SQL, HTTP, file IO or tokio runtime, so its services are tested
  with in-memory mocks; `cargo tree -p rewardio-core` shows no sqlx and no axum. It gets the
  time from the `Clock` trait and hashes passwords through the `PasswordHasher` trait; session
  tokens (`getrandom`, `sha2`) are plain functions of the domain.
- `infra` implements the `core` traits (the PostgreSQL repositories, the Argon2id
  `PasswordHasher`, and in-memory repositories behind the `memory` feature that the API tests
  use) and turns sqlx errors into `RepositoryError` through `InfraError`. It has no business
  rules and no HTTP types.
- `api` is the only binary. Handlers reach services through `AppState` (`Arc<dyn Trait>`); only
  `main.rs` and tests name concrete `infra` types.
- Traits used as `Arc<dyn …>` are `Send + Sync + fmt::Debug` and use `#[async_trait]`.
- The frontend dev server proxies `/api` to the backend, so every backend route lives under
  `/api/`.

## Easy to miss

- A new setting needs a field on `Config`, its default in `Config::load`, a line in the
  hand-written `Debug` (redacted if it is a secret), and an entry in `.env.example` or
  `docker-compose.yml` if Docker needs it. Variables are read as `NAME` or `REWARDIO__NAME`.
- A new crate goes in `crates/` and ends its `Cargo.toml` with `[lints] workspace = true`;
  without that line the workspace lints silently do not apply to it.
