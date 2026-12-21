# Auth: class diagrams

The types behind authentication, crate by crate. Rust has no classes: in these diagrams a
`<<trait>>` is a trait, an `<<enumeration>>` is an enum, a `<<module>>` is a group of free
functions, a `<<secret>>` holds a secret and prints `<redacted>` in `Debug`, and the other boxes
are structs. Fields
and methods are shown with their Rust names; underlined ones are associated functions and
constants (no `self`).

## Crates

Dependencies point one way. `core` holds the rules and knows nothing about HTTP or SQL; `infra`
implements the `core` traits; `api` is the binary that wires them together.

```mermaid
flowchart LR
    api["api<br/>HTTP handlers, middleware,<br/>cookie, wiring in main.rs"]
    infra["infra<br/>PostgreSQL repositories,<br/>Argon2Hasher"]
    core["core<br/>domain types, AuthServiceImpl,<br/>repository and hasher traits"]
    api --> infra --> core
    api --> core
```

## Domain: users and passwords

`crates/core/src/domain/user.rs` and `password.rs`.

```mermaid
classDiagram
    direction LR
    class SignUp {
        +String login
        +Password password
        +String name
        +String email
    }
    class NewUser {
        +String login
        +String name
        +String email
        +UserRole role
        +PasswordHash password_hash
    }
    class User {
        +UserId id
        +String login
        +String name
        +String email
        +UserRole role
        +UserStatus status
    }
    class Account {
        +User user
        +PasswordHash password_hash
    }
    class UserId {
        +i32 value
    }
    class UserRole {
        <<enumeration>>
        Admin
        User
    }
    class UserStatus {
        <<enumeration>>
        Active
        Blocked
    }
    class Password {
        <<secret>>
        -Zeroizing~String~ text
        +new(String text) Password$
        +expose() str
    }
    class PasswordHash {
        <<secret>>
        -String encoded
        +new(String encoded) PasswordHash$
        +as_str() str
    }

    SignUp --> Password
    NewUser --> PasswordHash
    NewUser --> UserRole
    Account *-- User
    Account *-- PasswordHash
    User *-- UserId
    User --> UserRole
    User --> UserStatus
```

- `SignUp` is what a visitor sends, before any check. `NewUser` is what is stored: normalized,
  validated, with a hash in place of the password, and always with the role `User`.
- `User` is what the rest of the application sees: no hash. `Account` adds the hash, and only
  the code that checks or changes a password reads it.
- `Password` wipes its text from memory when dropped. `Password` and `PasswordHash` print
  `<redacted>` in `Debug`, so they cannot leak into logs or panic messages.
- The rules are free functions in the same files: `normalize_login`, `normalize_email`,
  `validate_login`, `validate_email`, `validate_name` and `validate_new_password`.

## Domain: sessions and lockout

`crates/core/src/domain/session.rs` and `login_attempts.rs`.

```mermaid
classDiagram
    direction LR
    class SessionToken {
        <<secret>>
        -32 random bytes, zeroized
        +generate() Result~SessionToken~$
        +parse(str cookie_value) Option~SessionToken~$
        +encode() String
        +hash() SessionTokenHash
    }
    class SessionTokenHash {
        +SHA-256 of the token, 32 bytes
    }
    class Session {
        +SessionTokenHash token_hash
        +UserId user_id
        +OffsetDateTime created_at
        +OffsetDateTime last_seen_at
        +OffsetDateTime expires_at
        +needs_touch(OffsetDateTime now) bool
    }
    class SessionPolicy {
        -Duration idle_timeout
        -Duration absolute_timeout
        +from_secs(u64 idle, u64 absolute) Result~SessionPolicy~$
        +start(SessionTokenHash, UserId, OffsetDateTime now) Session
        +is_live(Session, OffsetDateTime now) bool
    }
    class LoginAttempts {
        +u32 failures
        +Option~OffsetDateTime~ locked_until
    }
    class Admission {
        <<enumeration>>
        Allowed
        Locked until
    }
    class LockoutPolicy {
        +u32 free_attempts
        +Duration base_lockout
        +Duration max_lockout
        +LockoutPolicy DEFAULT$
        +admit(LoginAttempts current, OffsetDateTime now) Admission and next LoginAttempts
    }

    SessionToken ..> SessionTokenHash : hash()
    Session *-- SessionTokenHash
    SessionPolicy ..> Session : start, is_live
    LockoutPolicy ..> LoginAttempts : reads and returns
    LockoutPolicy ..> Admission : decides
```

- `SessionToken` is the secret in the cookie: 43 characters of unpadded base64url. `parse`
  accepts nothing else, so a malformed cookie never reaches the database. The server stores
  only `SessionTokenHash`.
- `SessionPolicy` holds the two timeouts. A session is live while `now < expires_at` and
  `now < last_seen_at + idle_timeout`.
- `LockoutPolicy::admit` is pure arithmetic: it counts the attempt and decides on a lock.
  `LoginAttemptRepository::admit` runs it inside a database transaction.

## Service and its ports

`crates/core/src/services/`. `AuthServiceImpl` holds every auth rule and reaches the outside
world only through traits, so the tests run it against in-memory fakes and a manual clock.

Every `AuthService` method is `async` and returns `Result<T, AuthError>`; the diagram shows
only `T`, and a method without one returns `()`. Repository methods return
`Result<T, RepositoryError>` and hasher methods `Result<T, HashError>` in the same way.

```mermaid
classDiagram
    direction TB
    class AuthService {
        <<trait>>
        +sign_up(SignUp request) User
        +sign_in(str login, Password password) SignedIn
        +authenticate(str token) Option~User~
        +sign_out(str token)
        +sign_out_everywhere(UserId user_id)
        +change_password(User user, Password current, Password new) SessionToken
        +purge_expired()
    }
    class AuthServiceImpl {
        +Arc~dyn UserRepository~ users
        +Arc~dyn SessionRepository~ sessions
        +Arc~dyn LoginAttemptRepository~ login_attempts
        +Arc~dyn PasswordHasher~ hasher
        +Arc~dyn Clock~ clock
        +SessionPolicy session_policy
        +LockoutPolicy lockout_policy
        -admit_attempt(str login_key)
        -start_session(UserId user_id) SessionToken
        -upgrade_hash(Account account, Password password)
    }
    class SignedIn {
        +User user
        +SessionToken token
    }
    class UserRepository {
        <<trait>>
        +create(NewUser user) User
        +find_by_id(UserId id) Option~User~
        +find_account_by_login(str login) Option~Account~
        +find_account_by_id(UserId id) Option~Account~
        +replace_password_hash(UserId id, PasswordHash current, PasswordHash new) bool
    }
    class SessionRepository {
        <<trait>>
        +create(Session session)
        +find(SessionTokenHash token_hash) Option~Session~
        +touch(SessionTokenHash token_hash, OffsetDateTime at)
        +delete(SessionTokenHash token_hash)
        +delete_for_user(UserId user_id)
        +delete_expired(OffsetDateTime now, OffsetDateTime idle_since) u64
    }
    class LoginAttemptRepository {
        <<trait>>
        +admit(str login_key, OffsetDateTime now, LockoutPolicy policy) Admission
        +reset(str login_key)
        +delete_stale(OffsetDateTime before) u64
    }
    class PasswordHasher {
        <<trait>>
        +hash(Password password) PasswordHash
        +verify(Password password, PasswordHash hash) Verification
        +verify_dummy(Password password)
    }
    class Verification {
        <<enumeration>>
        Valid needs_rehash
        Invalid
    }
    class Clock {
        <<trait>>
        +now() OffsetDateTime
    }
    class SystemClock

    AuthServiceImpl ..|> AuthService
    AuthServiceImpl --> UserRepository : users
    AuthServiceImpl --> SessionRepository : sessions
    AuthServiceImpl --> LoginAttemptRepository : login_attempts
    AuthServiceImpl --> PasswordHasher : hasher
    AuthServiceImpl --> Clock : clock
    AuthService ..> SignedIn : sign_in returns
    PasswordHasher ..> Verification : verify returns
    SystemClock ..|> Clock
```

| Method | What it does |
| --- | --- |
| `sign_up` | Normalizes and validates the input, hashes the password, inserts the user. Does not sign in. |
| `sign_in` | Counts the attempt, checks the password, checks the status, starts a session. |
| `authenticate` | Turns a cookie value into the `User` of a live session, or `None`. Called on every protected request. |
| `sign_out` | Deletes one session. An unknown or malformed token is not an error. |
| `sign_out_everywhere` | Deletes every session of the user. |
| `change_password` | Checks the current password, stores the new hash, ends every session and starts a new one. |
| `purge_expired` | Deletes expired sessions and attempts older than a day. Run every 10 minutes by `main.rs`. |

The repository contracts that the service relies on:

- `UserRepository::create` never overwrites: a taken login or email is
  `RepositoryError::Conflict`.
- `UserRepository::replace_password_hash` replaces the hash only if it is still `current`, so two
  concurrent changes (or a change and a rehash) cannot undo each other.
- `LoginAttemptRepository::admit` reads, decides and writes as one atomic step, so parallel
  attempts are each counted.

## Errors

`crates/core/src/errors.rs` and `crates/infra/src/errors.rs`. Each layer has its own error
type, converted on the way up. The HTTP layer turns `AuthError` into a status in one function,
`map_auth_error`.

```mermaid
classDiagram
    direction LR
    class InfraError {
        <<enumeration>>
        Database sqlx Error
        DataMapping String
    }
    class RepositoryError {
        <<enumeration>>
        Infrastructure String
        NotFound String
        Conflict String
        Validation String
    }
    class HashError {
        <<enumeration>>
        Busy
        Failed String
    }
    class AuthError {
        <<enumeration>>
        InvalidInput String
        AlreadyExists
        InvalidCredentials
        AccountBlocked
        WrongCurrentPassword
        TooManyAttempts retry_after_secs
        Busy
        Internal String
        Repository RepositoryError
    }

    InfraError ..> RepositoryError : From, map_sqlx_error
    RepositoryError ..> AuthError : From, as Repository
    HashError ..> AuthError : From, Busy to Busy, Failed to Internal
```

| `AuthError` | HTTP status | Body `error` |
| --- | --- | --- |
| `InvalidInput` | 400 | The validation message, for example `password must be 15 to 128 characters long` |
| `AlreadyExists` | 409 | `Login or email is already taken` |
| `InvalidCredentials` | 401 | `Invalid login or password` |
| `AccountBlocked` | 403 | `Account is blocked` |
| `WrongCurrentPassword` | 403 | `Current password is incorrect` |
| `TooManyAttempts` | 429 + `Retry-After` | `Too many attempts, try again later` |
| `Busy` | 503 + `Retry-After: 5` | `Server is busy, try again later` |
| `Internal`, `Repository` | 500 | `Internal server error`; the details go only to the log |

A unique violation in PostgreSQL (SQLSTATE `23505`) becomes `RepositoryError::Conflict`, which
`sign_up` turns into `AlreadyExists`. Every other database error ends as a 500.

## Infrastructure

`crates/infra/src/`. The PostgreSQL types are used by `main.rs`; the in-memory ones exist only
with the `memory` feature, for the API tests, and keep the same contracts.

```mermaid
classDiagram
    direction LR
    class PasswordHasher {
        <<trait>>
    }
    class UserRepository {
        <<trait>>
    }
    class SessionRepository {
        <<trait>>
    }
    class LoginAttemptRepository {
        <<trait>>
    }
    class Argon2Hasher {
        -Arc~Inner~ inner
        -Arc~Semaphore~ slots
        +new(Pepper current, Option~Pepper~ previous, HashCost cost, usize max_concurrent) Result~Argon2Hasher~$
    }
    class Inner {
        -Pepper current
        -Option~Pepper~ previous
        -Params params
        -String dummy_hash
    }
    class Pepper {
        <<secret>>
        -KeyId id
        -secret bytes, zeroized
        +parse(str value) Result~Pepper~$
    }
    class HashCost {
        +u32 memory_kib
        +u32 iterations
        +HashCost RECOMMENDED$
    }
    class PostgresUserRepository {
        -Arc~PgPool~ pool
    }
    class PostgresSessionRepository {
        -Arc~PgPool~ pool
    }
    class PostgresLoginAttemptRepository {
        -Arc~PgPool~ pool
    }
    class InMemoryUserRepository {
        +set_status(UserId id, UserStatus status)
    }
    class InMemorySessionRepository
    class InMemoryLoginAttemptRepository

    Argon2Hasher ..|> PasswordHasher
    Argon2Hasher *-- Inner
    Inner *-- Pepper
    Argon2Hasher ..> HashCost : new
    PostgresUserRepository ..|> UserRepository
    PostgresSessionRepository ..|> SessionRepository
    PostgresLoginAttemptRepository ..|> LoginAttemptRepository
    InMemoryUserRepository ..|> UserRepository
    InMemorySessionRepository ..|> SessionRepository
    InMemoryLoginAttemptRepository ..|> LoginAttemptRepository
```

- `Argon2Hasher` runs every hash on tokio's blocking pool behind a semaphore with one slot per
  CPU. A request that waits more than 5 s for a slot gets `HashError::Busy` (503). This keeps a
  burst of sign-ins from stalling the async runtime or using unbounded memory (64 MiB per hash).
- `Inner::verify` reads the algorithm, cost and pepper id from the stored hash, so hashes made
  with an older cost or the previous pepper still verify and come back with
  `needs_rehash: true`. A stored value that is not an Argon2id hash, or names an unknown pepper,
  is `HashError::Failed` (500), never a mismatch.
- `dummy_hash` is computed once at startup; `verify_dummy` checks the password against it, so a
  sign-in for an unknown login costs one hash like any other.
- `Pepper` prints only its id in `Debug`.

## HTTP layer

`crates/api/src/`. Handlers reach the service only through `AppState`; `main.rs` and the tests
are the only places that name `infra` types.

```mermaid
classDiagram
    direction TB
    class AppState {
        +Arc~dyn AuthService~ auth_service
        +Arc~dyn MessageService~ message_service
        +SessionCookie session_cookie
        +Arc~RateLimiter~ password_rate_limit
        +ClientIp client_ip
    }
    class SessionCookie {
        -bool secure
        -i64 max_age_secs
        +set(SessionToken token) HeaderValue
        +clear() HeaderValue
        +read(HeaderMap headers) Option~String~
    }
    class AuthUser {
        <<extractor>>
        +User user
        +from_request_parts(Parts parts, AppState state) AuthUser or 401$
    }
    class ClientIp {
        -usize trusted_proxy_hops
        +resolve(Option~IpAddr~ peer, HeaderMap headers) IpAddr
    }
    class RateLimiter {
        -u32 limit
        -Duration window
        -windows per IP, in memory
        +check(IpAddr client, Instant now) ok or retry after
    }
    class handlers {
        <<module>>
        +signup(state, Json~SignupRequest~) Response
        +signin(state, headers, Json~SigninRequest~) Response
        +me(AuthUser) Response
        +logout(state, headers) Response
        +logout_all(state, AuthUser) Response
        +change_password(state, AuthUser, Json~ChangePasswordRequest~) Response
        +map_auth_error(AuthError error) Response
    }
    class security {
        <<module>>
        +reject_cross_site_writes(request, next) Response
        +limit_password_requests(state, request, next) Response
    }
    class SignupRequest {
        +String login
        +Password password
        +String name
        +String email
    }
    class SigninRequest {
        +String login
        +Password password
    }
    class ChangePasswordRequest {
        +Password current_password
        +Password new_password
    }
    class UserResponse {
        +String login
        +String name
        +String email
        +UserRole role
    }

    AppState *-- SessionCookie
    AppState *-- RateLimiter
    AppState *-- ClientIp
    AuthUser ..> SessionCookie : read
    AuthUser ..> AppState : auth_service.authenticate
    handlers ..> AppState
    handlers ..> AuthUser
    handlers ..> SignupRequest
    handlers ..> SigninRequest
    handlers ..> ChangePasswordRequest
    handlers ..> UserResponse
    security ..> RateLimiter
    security ..> ClientIp
```

- `SessionCookie` is the only code that writes or reads the cookie. `AuthUser` is the only way a
  handler gets the signed-in user: a handler that takes it answers 401 before its own code runs.
- Request DTOs hold passwords as `Password`, so they can derive `Debug` without leaking them.
  `UserResponse` never carries the id, the status or anything about the password.
- `RateLimiter` counts in fixed one-minute windows per client address; an IPv6 /64 counts as one
  client. `ClientIp` trusts `X-Forwarded-For` only for `TRUSTED_PROXY_HOPS` proxies.
