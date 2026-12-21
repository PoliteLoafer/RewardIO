# Auth: behavior

What each request does, step by step; how a session and a login lockout change state; what
happens when something fails. The types named here are in [classes.md](classes.md), the tables
in [data.md](data.md), and the HTTP contract in [api.md](api.md).

In the sequence diagrams, `H` is the Axum handler and `S` is `AuthServiceImpl`. An error from
`S` goes back through `H`, which turns it into a status with `map_auth_error`. A `break` box ends
the request.

## The path of a request

Every request passes the same layers (`App::router_from_state` in `crates/api/src/app.rs`)
before the handler runs.

```mermaid
flowchart TD
    start([HTTP request]) --> csrf{"A write (not GET, HEAD or OPTIONS)<br/>sent from another site?"}
    csrf -- yes --> r403["403 Cross-site request rejected"]
    csrf -- no --> pw{"signup, signin<br/>or me/password?"}
    pw -- no --> extract
    pw -- yes --> rate{"Over 20 requests this minute<br/>from this client IP?"}
    rate -- yes --> r429["429 Too many requests<br/>+ Retry-After"]
    rate -- no --> extract["Handler extractors, in order:<br/>AuthUser (protected routes), then the JSON body"]
    extract -- "no live session" --> r401["401 Unauthorized"]
    extract -- "body not JSON, wrong shape<br/>or over 16 KiB" --> r4xx["400, 413, 415 or 422<br/>plain-text body from Axum"]
    extract -- ok --> handler["Handler calls AuthService"]
    handler --> done([JSON response])
```

- The cross-site check (`reject_cross_site_writes`) trusts `Sec-Fetch-Site` when the browser
  sends it (`same-origin` and `none` pass), and otherwise compares `Origin` with `Host`. A
  request without either header, such as one from `curl`, passes: forging a request needs a
  victim's browser, and browsers send them. `GET` is never refused.
- The per-IP limit (`limit_password_requests`) applies only to the three routes that check a
  password or create one. It counts every request, even one that fails later.
- The whole chain runs under a 15 s timeout (503 with an empty body), and every response,
  errors included, gets `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer` and a `Content-Security-Policy` that
  allows nothing.

## Sign-up

`POST /api/signup` → `AuthService::sign_up`.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as signup handler
    participant S as AuthServiceImpl
    participant P as Argon2Hasher
    participant U as users table

    B->>H: POST /api/signup with login, password, name, email
    H->>S: sign_up(request)
    S->>S: trim and lower-case login and email, trim name
    S->>S: validate login, email, name and the new password
    break a value breaks a rule
        S-->>H: InvalidInput(message)
        H-->>B: 400 with the message
    end
    S->>P: hash(password)
    P-->>S: Argon2id hash
    S->>U: INSERT with role user and status active
    break login or email already taken (unique violation)
        U-->>S: Conflict
        S-->>H: AlreadyExists
        H-->>B: 409 Login or email is already taken
    end
    U-->>S: the new user
    S-->>H: User
    H-->>B: 201 with the user, no cookie
```

- The password is hashed before the insert, so a taken login costs as much time as a free one
  and the answer time does not show which logins exist.
- The uniqueness check is the database's unique constraint, so two sign-ups with the same login
  at once cannot both succeed.
- Sign-up does not sign the user in, and it is not counted by the per-login lockout (only by
  the per-IP limit).

## Sign-in

`POST /api/signin` → `AuthService::sign_in`. This is the path an attacker probes, so most of the
protections are here.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as signin handler
    participant S as AuthServiceImpl
    participant A as login_attempts table
    participant U as users table
    participant P as Argon2Hasher
    participant SE as sessions table

    B->>H: POST /api/signin with login and password, maybe an old cookie
    H->>S: sign_in(login, password)
    S->>S: trim and lower-case the login
    break login cannot exist, or password is empty or over 128 characters
        S-->>H: InvalidCredentials
        H-->>B: 401 Invalid login or password
    end
    S->>A: admit(login): one transaction, row locked FOR UPDATE
    break login is locked
        A-->>S: Locked until T
        S-->>H: TooManyAttempts
        H-->>B: 429 Too many attempts + Retry-After
    end
    A-->>S: Allowed, attempt counted
    S->>U: find_account_by_login(login)
    alt no such account
        S->>P: verify_dummy(password), the same work as a real check
        S-->>H: InvalidCredentials
        H-->>B: 401 Invalid login or password
    else account found
        S->>P: verify(password, stored hash)
        alt wrong password
            S-->>H: InvalidCredentials
            H-->>B: 401 Invalid login or password
        else right password
            S->>A: reset(login), deletes the row
            break account is blocked
                S-->>H: AccountBlocked
                H-->>B: 403 Account is blocked
            end
            opt hash has an old cost or the previous pepper
                S->>P: hash(password)
                S->>U: replace_password_hash, only if unchanged
            end
            S->>SE: INSERT session keyed by SHA-256 of a new random token
            S-->>H: SignedIn with user and token
            opt request came with a session cookie
                H->>S: sign_out(old token)
                S->>SE: delete that older session
            end
            H-->>B: 200 with the user + Set-Cookie
        end
    end
```

- **Unknown login and wrong password look the same**: the same status, the same message, and
  the same time, because an unknown login still costs one Argon2id check against a dummy hash.
- **The attempt is counted before the password is checked**, in one transaction with the row
  locked, so parallel guesses cannot slip past the limit. Unknown logins are counted too, so a
  lockout does not reveal whether a login exists.
- **The status is checked after the password**: someone guessing cannot learn that an account is
  blocked.
- **The old session ends** (session fixation): the session cookie the browser came with is
  deleted, so a token planted before sign-in is worthless after it.
- **The typed login is never logged**: people sometimes type their password into the login
  field. Audit events carry only `user_id`.
- Input that no account can have (a login outside the login rules, an empty or overlong
  password) is answered 401 at once, without counting or hashing.

## A request with a session

`GET /api/me`, `POST /api/logout-all` and `PUT /api/me/password` take the `AuthUser` extractor,
which calls `AuthService::authenticate` before the handler runs.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant X as AuthUser extractor
    participant S as AuthServiceImpl
    participant SE as sessions table
    participant U as users table
    participant H as handler

    B->>X: request with the session cookie
    break no session cookie
        X-->>B: 401 Unauthorized
    end
    X->>S: authenticate(cookie value)
    break value is not 43 characters of base64url
        S-->>X: None
        X-->>B: 401 Unauthorized
    end
    S->>SE: find(SHA-256 of the token)
    break no such session
        S-->>X: None
        X-->>B: 401 Unauthorized
    end
    break 12 h since sign-in, or 30 min since last_seen_at
        S->>SE: delete the session
        S-->>X: None
        X-->>B: 401 Unauthorized
    end
    S->>U: find_by_id(user_id)
    break user deleted or blocked
        S->>SE: delete the session
        S-->>X: None
        X-->>B: 401 Unauthorized
    end
    opt last_seen_at is a minute old or more
        S->>SE: touch, sets last_seen_at to now
    end
    S-->>X: User
    X->>H: AuthUser(user)
    H-->>B: the handler's response
```

- The user and their status are read on every request, so blocking a user or changing their
  role takes effect on their next request, without waiting for the session to expire.
- `last_seen_at` is written at most once a minute, so most requests only read. The idle timeout
  is therefore exact to about a minute.
- A database error here is a 500, not a 401: the client is not told it was signed out when the
  server could not tell.

## Password change

`PUT /api/me/password` → `AuthService::change_password`. It is protected by `AuthUser` and by the
per-IP limit, and its password check shares the per-login lockout with sign-in, so a stolen
session cannot be used to guess the password without limits.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as change_password handler
    participant S as AuthServiceImpl
    participant A as login_attempts table
    participant U as users table
    participant P as Argon2Hasher
    participant SE as sessions table

    B->>H: PUT /api/me/password with current_password and new_password
    Note over H: AuthUser runs first: 401 without a live session
    H->>S: change_password(user, current, new)
    break new password breaks a rule
        S-->>H: InvalidInput(message)
        H-->>B: 400 with the message
    end
    S->>A: admit(the user's login)
    break login is locked
        S-->>H: TooManyAttempts
        H-->>B: 429 + Retry-After
    end
    S->>U: find_account_by_id
    S->>P: verify(current, stored hash)
    break current password is wrong (the attempt stays counted)
        S-->>H: WrongCurrentPassword
        H-->>B: 403 Current password is incorrect
    end
    S->>A: reset(login)
    S->>P: hash(new)
    S->>SE: delete every session of the user
    S->>U: replace_password_hash, only if still the hash just checked
    break another change was stored first
        S-->>H: WrongCurrentPassword
        H-->>B: 403, and this browser is signed out too
    end
    S->>SE: INSERT a new session
    S-->>H: new token
    H-->>B: 204 + Set-Cookie with the new token
```

- The sessions are deleted **before** the hash is replaced. If a later step fails, the user is
  signed out everywhere with the old password still valid. The other order could leave a thief's
  session alive on the new password.
- The browser that made the change stays signed in with a new token; every other device is
  signed out.

## Logout

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as handler
    participant S as AuthServiceImpl
    participant SE as sessions table

    B->>H: POST /api/logout, cookie optional
    opt request has a session cookie
        H->>S: sign_out(token)
        S->>SE: delete the session, an unknown token is ignored
    end
    H-->>B: 204 + Set-Cookie with Max-Age=0

    B->>H: POST /api/logout-all with the cookie
    Note over H: AuthUser runs first: 401 without a live session
    H->>S: sign_out_everywhere(user id)
    S->>SE: delete every session of the user
    H-->>B: 204 + Set-Cookie with Max-Age=0
```

`logout` answers 204 even without a session, so the client can always call it. If the database
fails, it answers 500 and leaves the cookie in place, so the client knows the session may still
be live and can retry.

## Session lifecycle

One row in `sessions`, from sign-in to deletion.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Live : sign-in or password change
    Live --> Live : authenticated request, last_seen_at moves on
    Live --> Expired : 30 min without requests, or 12 h after sign-in
    Live --> Suspended : user blocked
    Suspended --> Live : user unblocked before the next request
    Suspended --> Expired : a timeout passes
    Live --> [*] : logout, logout-all, password change, sign-in again in this browser, user deleted
    Expired --> [*] : deleted on its next request, or by the purge
    Suspended --> [*] : deleted on its next request (401)
```

- `Expired` and `Suspended` sessions are never accepted. They are deleted when the browser next
  sends them, or, if expired, by the purge task that runs every 10 minutes.
- A blocked user's session is deleted only when it is next used, so unblocking the user brings
  back the sessions they did not use meanwhile. To cut access for good, also delete the user's
  sessions (see [Operations](README.md#operations)).
- The cookie's `Max-Age` equals the absolute timeout, so the browser drops it when the server
  would refuse it anyway. The idle timeout is enforced only by the server.

## Lockout of a login

One row in `login_attempts`, keyed by the normalized login that was typed, whether or not an
account has it.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Counting : failed attempt 1
    Counting --> Counting : failed attempts 2 to 4
    Counting --> Locked : failed attempt 5 or later
    Locked --> Locked : any attempt, even with the right password, gets 429 and is not counted
    Locked --> Counting : the lock time passes
    Counting --> [*] : right password, the row is deleted
    Counting --> [*] : a day without attempts, the purge deletes it
```

| Failed attempts in a row | Locked after it for |
| --- | --- |
| 1 to 4 | not locked |
| 5 | 30 s |
| 6 | 1 min |
| 7 | 2 min |
| 8 | 4 min |
| 9 | 8 min |
| 10 and more | 15 min each |

That allows about a hundred guesses a day per login. The lock is temporary, so an attacker can
delay an account's owner but never shut them out for good; the per-IP limit slows that down too.
A wrong current password on the password-change form counts the same way as a failed sign-in.

## Startup and background work

```mermaid
flowchart TD
    a([start]) --> b["Read settings from .env and the environment"]
    b --> c{"PASSWORD_PEPPER set and valid?<br/>PASSWORD_PEPPER_PREVIOUS valid if set?"}
    c -- no --> stop1(["exit with a message naming the variable"])
    c -- yes --> d{"Session timeouts valid?"}
    d -- no --> stop2([exit])
    d -- yes --> e["Connect to PostgreSQL<br/>up to 10 tries, 2 s apart"]
    e --> f["Run pending migrations"]
    f --> g["Build Argon2Hasher:<br/>one hashing slot per CPU,<br/>compute the dummy hash"]
    g --> h["Start the purge task:<br/>now, then every 10 min"]
    h --> i["Serve on port 3000"]
    i --> j(["Ctrl+C or SIGTERM: stop accepting,<br/>finish requests in flight, exit"])
```

- Without a pepper the server refuses to start, on purpose: hashes made without it would stay
  weaker for good. The error names the variable, never its value.
- The purge deletes sessions past either timeout and lockout rows with no attempt for a day. A
  failed purge is logged and retried on the next tick.

## When something fails

| Failure | What the client gets | What it leaves behind |
| --- | --- | --- |
| PostgreSQL down, or no connection free within 5 s | 500 `Internal server error` | Nothing changes. Requests work again once the database is back, without a restart |
| Every hashing slot busy for 5 s | 503 + `Retry-After: 5` | A sign-in attempt was already counted |
| Request still running after 15 s | 503, empty body | The handler stops; a hash already started finishes and frees its slot |
| OS random generator fails | 500 | No session is created |
| Stored hash is not Argon2id, or names an unknown pepper | 500, logged | Nothing changes |
| Rehash after a successful sign-in fails | Sign-in still succeeds; a warning is logged | The old hash stays and is replaced at a later sign-in |
| Ending the previous session at sign-in fails | Sign-in still succeeds; a warning is logged | The old session lives until it expires |
| Logout fails | 500, cookie not cleared | The session may still be live; the client can retry |
| Password change fails after the sessions were deleted | 500 | Signed out everywhere; the old password still works |
| Two password changes at once | One wins; the other gets 403 | One new password is stored; either browser may need to sign in again |
| Backend restart | Nothing visible | Sessions and lockouts survive (PostgreSQL); per-IP counters start from zero |
| Several backend instances | Nothing visible | Sessions and lockouts are shared; each instance counts the per-IP limit on its own |
