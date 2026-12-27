---
paths:
  - "crates/api/**"
---

# HTTP API rules

## Handlers

- Handlers are thin: extract → call a service through `AppState` → turn the result into a
  response. No SQL, no business rules, no `infra` types.
- A feature's routes are in its `routes.rs`, relative to `/api`, and `app::router` (`app.rs`) merges
  them. Tests build the app with `app::router`, so a route or layer that must be tested cannot be
  added only in `server.rs` (which adds the trace layer).
- A handler returns `Result<impl IntoResponse, ApiError>` and uses `?`. Successful responses are
  `(StatusCode, Json(dto))`. Every error is JSON `{ "error": "<message>" }`: `ApiError`
  (`http/error.rs`) is the only way to build one.
- A handler with a body takes `JsonBody<T>`, never `Json<T>`: axum's own answer to a bad body is
  plain text and can quote the body.
- Each feature maps its service errors to statuses in one `From<…> for ApiError`, like
  `auth/error.rs`: `InvalidInput` and `InvalidLink` → 400, `InvalidCredentials` → 401,
  `AccountBlocked` and `WrongCurrentPassword` → 403 (the session is fine, so not 401),
  `AlreadyExists` and `EmailAlreadyVerified` → 409, `TooManyAttempts` → 429 and `Busy` → 503, both
  with `Retry-After`; `Store` and `Internal` → 500. Changing a status or an error message is an API
  change: update the tests, `docs/` and the frontend.
- A 500 response says "Internal server error" and nothing more; the details go to the log
  (`ApiError::internal`). Never put SQL, IO or file path text in a response.
- Work that goes on after the response runs in `state.background`, which the shutdown waits for;
  never a bare `tokio::spawn`.

## DTOs

- The DTOs of a feature are in its `dto.rs` and private to it. Never serialize a domain type; use
  `UserResponse` or a DTO of your own. A request becomes domain types with `TryFrom`.
- A password field has the type `Password`, whose `Debug` is redacted, so the DTO can derive
  `Debug`. Any other secret field needs a hand-written `Debug` (see `security.md`).

## Authentication

- A protected handler takes the `AuthUser` extractor (`auth/extract.rs`), which answers 401
  `{ "error": "Unauthorized" }` by itself when there is no live session.
- Only `SessionCookie` builds, clears and reads the session cookie; see `security.md`.
- A route that checks or sets a password, creates an account, or sends or uses an emailed link
  goes in the group behind `limit_requests` in `auth/routes.rs`. A feature that needs a budget of
  its own adds a `RateLimit` to `AppState`.

## Tests

Each endpoint has tests in `crates/api/tests/` that go through `app::router` with `oneshot`, for the
success path and every error status it can return. Assert the status and the body, and for auth also
the `Set-Cookie` header. `TestApp` (`tests/common/mod.rs`) wires the router like `main.rs`, with
`MemoryAuthStore`, a `ManualClock` and a cheap Argon2 cost. Emails go out only when a test calls
`deliver_emails()`.
