---
paths:
  - "crates/api/**"
---

# HTTP API rules

## Handlers

- Handlers are thin: extract → call a service through `AppState` → turn the result into a
  `Response`. No SQL, no business rules, no `infra` types.
- Routes are registered in `App::router_from_state` (`app.rs`), all under `/api/`. Tests build
  the router from that function, so a route or layer that must be tested cannot be added only
  in `App::run` (which adds the trace layer).
- Successful responses are `(StatusCode, Json(dto))`. Errors are JSON `{ "error": "<message>" }`,
  built with `error::error_response`.
- Each feature maps its service errors to statuses in one function, like `map_auth_error`:
  `InvalidInput` and `InvalidLink` → 400, `InvalidCredentials` → 401, `AccountBlocked` and
  `WrongCurrentPassword` → 403 (the session is fine, so not 401), `AlreadyExists` and
  `EmailAlreadyVerified` → 409, `TooManyAttempts` → 429 and
  `Busy` → 503, both with `Retry-After`; `Repository` and `Internal` → 500. Changing a status or
  an error message is an API change: update the tests and the frontend.
- A 500 response says "Internal server error" and nothing more; the details go to the log (as
  `map_auth_error` and the `hello` handler do). Never put SQL, IO or file path text in a response.

## DTOs

- Request DTOs (`Deserialize`) live in `<feature>/dtos/requests.rs`, response DTOs (`Serialize`)
  in `responses.rs`. Never serialize a domain type; use `UserResponse` or a DTO of your own.
- A password field has the type `Password`, whose `Debug` is redacted, so the DTO can derive
  `Debug`. Any other secret field needs a hand-written `Debug` (see `security.md`).

## Authentication

- A protected handler takes the `AuthUser` extractor (`auth/extract.rs`), which answers 401
  `{ "error": "Unauthorized" }` by itself when there is no live session.
- Only `SessionCookie` builds, clears and reads the session cookie; see `security.md`.
- A route that checks or sets a password, creates an account, or sends or uses an emailed link
  goes in the group behind `limit_password_requests` in `App::router_from_state`.

## Tests

Each endpoint has tests in `crates/api/tests/` that go through `App::router_from_state` with
`oneshot`, for the success path and every error status it can return. Assert the status and the
body, and for auth also the `Set-Cookie` header. `TestApp` (`tests/common/mod.rs`) wires the
router like `main.rs`, with the in-memory repositories and a cheap Argon2 cost.
