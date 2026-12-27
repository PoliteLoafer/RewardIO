---
name: add-endpoint
description: Adds an HTTP endpoint to the RewardIO Axum backend end to end, from the core service and store trait through the infra implementation, DTOs, handler, route and AppState wiring to the tests. Use it whenever the user wants a new API route or operation (e.g. "add GET /api/rewards", "let users change their password", "expose the reward balance to the frontend"), even if they describe only the behaviour and not the layers.
argument-hint: "<METHOD /api/path and what it does>"
---

# Add an endpoint

The conventions for each layer are in `.claude/rules/` (`architecture.md` is always loaded;
`api.md`, `rust.md`, `database.md` and `security.md` load when you open matching files). This
skill gives the order of work and the places that are easy to miss.

## 1. Settle the contract first

Before writing code, write down the method and path (under `/api/`), the request JSON, the
response JSON for each status, whether a logged-in user is required, and which domain error
becomes which status. Follow the existing endpoints in `crates/api/src/auth/`: errors are
`{ "error": "<message>" }`, and a missing session is 401 `Unauthorized`. When the request leaves an
API-visible choice open (a status code, a field name), pick what matches the existing endpoints and
state the choice in the report; the frontend depends on it.

## 2. Domain (`core`)

- A feature is one directory, `core/src/<feature>/`, declared in `core/src/lib.rs`. Its `mod.rs`
  re-exports what others use.
- Input becomes a type that is valid once made, with a `parse` that returns `InvalidInput`, as
  `Email` does.
- The operation is a method of the feature's service, a plain struct like `AuthService` that holds
  `Arc<dyn …>` of the traits it needs. Business rules live here.
- New failure cases are variants of the feature's error enum, not strings.
- Test each rule and each error in `crates/core/tests/` with the doubles from `rewardio-testing`, as
  `auth_tests.rs` does.

## 3. Storage, if the endpoint needs data

- Add a method to the feature's store trait (`core/src/<feature>/store.rs`). It follows the use case:
  whatever must happen together is one method and one transaction.
- Implement it in `infra/src/<feature>/` and in the in-memory store in `crates/testing/src/`, and
  write its contract test in `crates/testing/src/contract.rs`, listed in `store_contract!`, so that
  it runs on both. The command for PostgreSQL is in `README.md`. If you could not run it, say so in
  the report.
- A new table or column: use the `add-migration` skill.
- An email or a call to another system is not made from the request: queue it in the same
  transaction, as `email_outbox` does, and let a background task do it.

## 4. HTTP (`api`)

- A new feature gets `crates/api/src/<feature>/` with `routes.rs`, `handlers.rs`, `dto.rs` and
  `error.rs`, is declared in `crates/api/src/lib.rs`, and its `router()` is merged in `app::router`.
- Responses use DTOs, never a domain type. A password in a request DTO has the type `Password`
  (redacted `Debug`); any other secret field gets a hand-written redacting `Debug` and a test.
- A protected endpoint takes the `AuthUser` extractor. One that checks a password or sends an email
  goes behind `limit_requests` in `auth/routes.rs`.
- The handler extracts input (`JsonBody<T>` for a body), calls the service from `AppState`, and
  returns `Result<(StatusCode, Json<Dto>), ApiError>`. The feature's `From<…> for ApiError` maps its
  errors to statuses; a 500 goes through `ApiError::internal`, which logs the details.
- A new service is a new field of `AppState`, set in `main.rs` and in `TestApp`
  (`grep -rn "AppState {" crates`).

## 5. API tests

In `crates/api/tests/`, go through `app::router` with `oneshot` and cover the success path and every
status from step 1. Assert the status and the body, and `Set-Cookie` for auth endpoints. Use
`TestApp` from `tests/common/mod.rs`; no PostgreSQL.

## 6. Finish

- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace`.
- Update the feature's docs (for auth, `docs/back/auth/`, where `api.md` is the contract).
- Report the contract (method, path, bodies, statuses), the files changed per layer, and what
  was not verified, such as the PostgreSQL store without a database.
- Change the frontend only if the user asked for it.
