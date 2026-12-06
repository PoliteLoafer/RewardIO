---
name: add-endpoint
description: Adds an HTTP endpoint to the RewardIO Axum backend end to end, from the core service and repository traits through the infra implementation, DTOs, handler, route and AppState wiring to the tests. Use it whenever the user wants a new API route or operation (e.g. "add GET /api/rewards", "let users change their password", "expose the reward balance to the frontend"), even if they describe only the behaviour and not the layers.
argument-hint: "<METHOD /api/path and what it does>"
---

# Add an endpoint

The conventions for each layer are in `.claude/rules/` (`architecture.md` is always loaded;
`api.md`, `rust.md`, `database.md` and `security.md` load when you open matching files). This
skill gives the order of work and the places that are easy to miss.

## 1. Settle the contract first

Before writing code, write down the method and path (under `/api/`), the request JSON, the
response JSON for each status, whether a logged-in user is required, and which domain error
becomes which status. Follow the existing endpoints in `crates/api/src/auth/handlers/mod.rs`:
errors are `{ "error": "<message>" }`, and a missing session is 401 `Unauthorized`. When the
request leaves an API-visible choice open (a status code, a field name), pick what matches the
existing endpoints and state the choice in the report; the frontend depends on it.

## 2. Domain (`core`)

- A new entity goes in `core/src/domain/` and is exported from `core/src/lib.rs`.
- The operation is a method on a service trait in `core/src/services/` (`#[async_trait]`,
  `Send + Sync + fmt::Debug`). Business rules live in the `core` implementation, as in
  `AuthServiceImpl`. A pure pass-through to a repository may live in `infra`, as `DbMessageService` does.
- New failure cases are variants of the feature's error enum, not strings.
- Test each rule and each error in `crates/core/tests/` against an in-memory mock of the
  repository trait, as `auth_tests.rs` does.

## 3. Storage, if the endpoint needs data

- Add the method to a repository trait in `core/src/repositories/` and implement it in `infra`.
- A new table or column: use the `add-migration` skill.
- Every implementor of a changed trait has to follow: the PostgreSQL repository,
  `JsonUserRepository` for users, and the test mocks. Find them with `grep -rn "impl <Trait> for" crates`.
- CI does not cover the PostgreSQL implementation, because the tests need no database. If Docker
  is available, run `docker compose up --build` and call the endpoint; otherwise say in the
  report that the PostgreSQL path is untested.

## 4. HTTP (`api`)

- A new feature gets `crates/api/src/<feature>/` with `dtos/` (`requests.rs`, `responses.rs`) and
  `handlers/`, declared in `crates/api/src/lib.rs`.
- Responses use DTOs, never a domain type that holds secrets (`User`). A request DTO with a
  password or token gets a redacting `Debug` and a test, like `SignupRequest`.
- The handler extracts input, calls the service from `AppState`, and returns
  `(StatusCode, Json(dto))`. Errors go through one `map_<feature>_error` function. A 500 says
  "Internal server error" and logs the details.
- Register the route in `App::router_from_state` (`app.rs`), not in `App::run`; the tests build
  the router from that function.
- A new service on `AppState` means a new field and an update of every place that builds
  `AppState`: the wiring in `main.rs` and each test setup (`grep -rn "AppState {" crates`).

## 5. API tests

In `crates/api/tests/`, go through `App::router_from_state` with `oneshot` and cover the success
path and every status from step 1. Assert the status and the body, and `Set-Cookie` for auth
endpoints. Use fakes or `JsonUserRepository` on a temporary file; no PostgreSQL.

## 6. Finish

- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace`.
- Report the contract (method, path, bodies, statuses), the files changed per layer, and what
  was not verified, such as the PostgreSQL repository without a database.
- Change the frontend only if the user asked for it.
