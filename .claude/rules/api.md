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
- Successful responses are `(StatusCode, Json(dto))`. Errors are JSON `{ "error": "<message>" }`.
- Each feature maps its service errors to statuses in one function, like `map_auth_error`:
  `UserAlreadyExists` → 400, `UserNotFound` → 404, `InvalidPassword` → 401, `Repository` → 500.
  Changing a status or an error message is an API change: update the tests and the frontend.
- A 500 response says "Internal server error" and nothing more; the details go to the log (as in
  `signin` when a token cannot be issued). Never put SQL, IO or file path text in a response.
  `map_auth_error` and the `hello` handler still return the repository error text; that is a
  known gap, not a pattern.

## DTOs

- Request DTOs (`Deserialize`) live in `<feature>/dtos/requests.rs`, response DTOs (`Serialize`)
  in `responses.rs`. Never serialize a domain `User`: it holds the password hash. Use
  `UserResponse` or a DTO of your own.
- DTOs that carry a password or token have a hand-written `Debug` that redacts it, as
  `SignupRequest` and `SigninRequest` do.

## Authentication

- Protected endpoints get the caller with
  `state.session_manager.authorized_user_from_headers(&headers)`. When it returns `None`, answer
  401 `{ "error": "Unauthorized" }`, as `me` does.
- Only `SessionManager` builds auth cookies (`auth_cookie`, `clear_auth_cookie`); see
  `security.md`.

## Tests

Each endpoint has tests in `crates/api/tests/` that go through `App::router_from_state` with
`oneshot`, for the success path and every error status it can return. Assert the status and the
body, and for auth also the `Set-Cookie` header.
