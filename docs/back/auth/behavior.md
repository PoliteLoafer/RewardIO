# Auth: behavior

What each request does, step by step; how a session and a login lockout change state; what
happens when something fails. The code is listed in [README.md](README.md#where-the-code-is), the
tables are in [data.md](data.md), and the HTTP contract is in [api.md](api.md).

In the sequence diagrams, `H` is the Axum handler, `S` is `AuthService` and `DB` is
`PostgresAuthStore`. A box marked "one transaction" happens as a whole or not at all. An error from
`S` goes back through `H`, which turns it into a status (`crates/api/src/auth/error.rs`). A `break`
box ends the request.

## The path of a request

Every request passes the same layers (`app::router` in `crates/api/src/app.rs`) before the handler
runs.

```mermaid
flowchart TD
    start([HTTP request]) --> csrf{"A write (not GET, HEAD or OPTIONS)<br/>sent from another site?"}
    csrf -- yes --> r403["403 Cross-site request rejected"]
    csrf -- no --> pw{"A route that checks or sets a password,<br/>creates an account or sends or uses an emailed link?"}
    pw -- no --> extract
    pw -- yes --> rate{"Over 20 requests this minute<br/>from this client IP?"}
    rate -- yes --> r429["429 Too many requests<br/>+ Retry-After"]
    rate -- no --> extract["Handler extractors, in order:<br/>AuthUser (protected routes), then the JSON body"]
    extract -- "no live session" --> r401["401 Unauthorized"]
    extract -- "body not JSON, wrong shape<br/>or over 16 KiB" --> r4xx["400, 413, 415 or 422"]
    extract -- ok --> handler["Handler calls AuthService"]
    handler --> done([JSON response])
```

- The cross-site check (`reject_cross_site_writes`) trusts `Sec-Fetch-Site` when the browser
  sends it (`same-origin` and `none` pass), and otherwise compares `Origin` with `Host`. A
  request without either header, such as one from `curl`, passes: forging a request needs a
  victim's browser, and browsers send them. `GET` is never refused. A proxy must pass on the `Host`
  it received; the Vite proxy is set up so (`changeOrigin: false`).
- The per-IP limit (`limit_requests`) applies to seven routes: sign-up, sign-in, password change, a
  new verification email, email verification, forgot password and password reset. They share one
  budget per client IP. It counts every request, even one that fails later. An IPv4 address
  written as IPv6 (`::ffff:203.0.113.7`) counts as the IPv4 one, and IPv6 counts per /64.
- The whole chain runs under a 15 s timeout (503 `Request took too long`), and every API response,
  errors included, gets `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer` and a `Content-Security-Policy` that
  allows nothing.
- If `FRONTEND_DIR` is set, every path outside `/api` is the built site: its files, or
  `index.html` for the pages of the app. The pages get a policy of their own, which lets them load
  only their own files. An unknown path under `/api` is always a JSON 404.

## Sign-up

`POST /api/signup` → `AuthService::sign_up`.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as signup handler
    participant S as AuthService
    participant P as Argon2Hasher
    participant DB as PostgreSQL

    B->>H: POST /api/signup with login, password, name, email
    H->>H: Login, Email, DisplayName and NewPassword check and normalize the fields
    break a value breaks a rule
        H-->>B: 400 with the message
    end
    H->>S: sign_up(request)
    S->>P: hash(password)
    P-->>S: Argon2id hash
    rect rgba(128, 128, 128, 0.15)
        Note over S,DB: one transaction
        S->>DB: INSERT user with role user and status active
        S->>DB: INSERT into email_outbox, a verification email
    end
    break login or email already taken (unique violation)
        DB-->>S: Conflict
        H-->>B: 409 Login or email is already taken
    end
    H-->>B: 201 with the user, no cookie
```

- The password is hashed before the insert, so a taken login costs as much time as a free one
  and the answer time does not show which logins exist.
- The uniqueness check is the database's unique constraint, so two sign-ups with the same login
  at once cannot both succeed.
- Sign-up does not sign the user in, and it is not counted by the per-login lockout (only by
  the per-IP limit).
- The account and its verification email are stored together, and a background task sends the
  email (see [Sending email](#sending-email)). There is no account without an email on its way.

## Sign-in

`POST /api/signin` → `AuthService::sign_in`. This is the path an attacker probes, so most of the
protections are here.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as signin handler
    participant S as AuthService
    participant DB as PostgreSQL
    participant P as Argon2Hasher

    B->>H: POST /api/signin with login and password, maybe an old cookie
    H->>S: sign_in(login, password)
    break login cannot exist, or password is empty or over 128 characters
        H-->>B: 401 Invalid login or password
    end
    S->>DB: admit_attempt(login): one transaction, row locked FOR UPDATE
    break login is locked
        H-->>B: 429 Too many attempts + Retry-After
    end
    Note over S,DB: allowed, and counted before the check
    S->>DB: find_account_by_login(login)
    alt no such account
        S->>P: verify_dummy(password), the same work as a real check
    else account found
        S->>P: verify(password, stored hash)
    end
    break the password could not be checked (busy, or an error)
        S->>DB: withdraw_attempt(login)
        H-->>B: 503 or 500
    end
    break unknown login or wrong password
        H-->>B: 401 Invalid login or password
    end
    S->>DB: reset_attempts(login)
    break account is blocked
        H-->>B: 403 Account is blocked
    end
    opt hash has an old cost or the previous pepper
        S->>P: hash(password)
        S->>DB: upgrade_password_hash, only if unchanged
    end
    S->>DB: open_session, only if password_version is still the one just checked
    break the password was changed or reset meanwhile
        H-->>B: 401 Invalid login or password
    end
    opt request came with a session cookie
        H->>S: sign_out(old token)
    end
    H-->>B: 200 with the user + Set-Cookie
```

- **Unknown login and wrong password look the same**: the same status, the same message, and
  the same time, because an unknown login still costs one Argon2id check against a dummy hash.
- **The attempt is counted before the password is checked**, in one transaction with the row
  locked, so parallel guesses cannot slip past the limit. Unknown logins are counted too, so a
  lockout does not reveal whether a login exists.
- **An attempt that could not check the password is taken back.** A busy server must not lock out
  people who know their password.
- **No session survives on an old password.** Checking a password takes a while, and the password
  may be reset meanwhile. Each new password raises `users.password_version`; the session is stored
  only if the version is still the one whose hash was checked.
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
    participant S as AuthService
    participant DB as PostgreSQL
    participant H as handler

    B->>X: request with the session cookie
    break no session cookie, or not 43 characters of base64url
        X-->>B: 401 Unauthorized
    end
    X->>S: authenticate(cookie value)
    S->>DB: find_session(SHA-256 of the token), with its user
    break no such session
        X-->>B: 401 Unauthorized
    end
    break 12 h since sign-in, 30 min since last_seen_at, or user blocked
        S->>DB: delete the session
        X-->>B: 401 Unauthorized
    end
    opt last_seen_at is a minute old or more
        S->>DB: set last_seen_at to now
    end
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
    participant S as AuthService
    participant DB as PostgreSQL
    participant P as Argon2Hasher

    B->>H: PUT /api/me/password with current_password and new_password
    Note over H: AuthUser runs first: 401 without a live session
    H->>S: change_password(user, current, new)
    break new password breaks a rule
        H-->>B: 400 with the message
    end
    S->>DB: admit_attempt(the user's login)
    break login is locked
        H-->>B: 429 + Retry-After
    end
    S->>P: verify(current, stored hash)
    Note over S,P: if it cannot be checked, the attempt is taken back: 503 or 500
    break current password is wrong (the attempt stays counted)
        H-->>B: 403 Current password is incorrect
    end
    S->>DB: reset_attempts(login)
    S->>P: hash(new)
    rect rgba(128, 128, 128, 0.15)
        Note over S,DB: one transaction
        S->>DB: set the hash and raise password_version, only if it is the version just checked
        S->>DB: delete every session of the user
        S->>DB: cancel their reset emails and delete their reset links
        S->>DB: INSERT a new session
    end
    break another change was stored first
        H-->>B: 403, nothing changed
    end
    H-->>B: 204 + Set-Cookie with the new token
```

- The browser that made the change stays signed in with a new token; every other device is
  signed out.
- An older reset link cannot undo the change.

## Email verification

A link in an email proves that the user receives mail at their address. Sign-up sends the first
one; `POST /api/me/verification-email` sends another. The link opens the frontend's
`/verify-email` page, which posts the token to `POST /api/email/verify`.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as handler
    participant S as AuthService
    participant DB as PostgreSQL

    B->>H: POST /api/me/verification-email
    Note over H: AuthUser runs first: 401 without a live session
    H->>S: send_verification_email(user)
    break the email is already verified
        H-->>B: 409 Email is already verified
    end
    S->>DB: queue_email: lock the user's row, count their recent emails, insert if allowed
    break one in the last minute, or five in the last 24 h
        H-->>B: 429 + Retry-After
    end
    H-->>B: 204

    Note over B: Later, the user opens the link to the /verify-email page
    B->>H: POST /api/email/verify with the token, no session needed
    H->>S: verify_email(token)
    rect rgba(128, 128, 128, 0.15)
        Note over S,DB: one transaction
        S->>DB: lock the link's user, then look the link up
        S->>DB: set email_verified_at
        S->>DB: cancel their verification emails and delete their verification links
    end
    break malformed, unknown, used, expired, or for another address
        H-->>B: 400 Link is invalid or has expired
    end
    H-->>B: 204
```

- A link works once. Of two requests with the same token, the second waits for the first and then
  finds the link gone.
- The link is tied to the address it was sent to, so it proves nothing about another one.
- Verification needs no session: the link may be opened on a phone while the user is signed in
  on a computer. `/api/me` shows `email_verified: true` from the next request on.
- An unverified user can sign in and use the site; nothing is restricted yet.

## Password reset

`POST /api/password/forgot` emails a link; the frontend's `/reset-password` page posts the token
and a new password to `POST /api/password/reset`.

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as handler
    participant S as AuthService
    participant DB as PostgreSQL
    participant P as Argon2Hasher

    B->>H: POST /api/password/forgot with email
    break the email is malformed
        H-->>B: 400 email address is not valid
    end
    H-->>B: 202, before anything is looked up
    H-)S: request_password_reset(email), in the background
    opt an active account has the address, and the email limit allows one
        S->>DB: queue_email
    end

    Note over B: Later, the user opens the link to the /reset-password page
    B->>H: POST /api/password/reset with token and new_password
    H->>S: reset_password(token, new)
    S->>DB: find_link_user, without using the link up
    break malformed, unknown, used, expired, or for another address
        H-->>B: 400 Link is invalid or has expired
    end
    break the account is blocked
        H-->>B: 403
    end
    break the new password breaks a rule
        H-->>B: 400, and the link still works
    end
    S->>P: hash(new)
    rect rgba(128, 128, 128, 0.15)
        Note over S,DB: one transaction
        S->>DB: lock the link's user, then look the link up again
        S->>DB: set the hash, raise password_version, set email_verified_at
        S->>DB: delete every session of the user
        S->>DB: cancel their emails and delete all their links
        S->>DB: delete the login's failed attempts
    end
    break a concurrent request used a link first
        H-->>B: 400
    end
    H-->>B: 204, no cookie
```

- **No answer tells whether an account exists.** `forgot` answers 202 for a known address, an
  unknown one, a blocked account and a user over the email limit. It answers before the address is
  looked up, so the time shows nothing either. Only a malformed address is a 400. (Sign-up's 409
  does reveal that an address is taken; a reset adds nothing to that.)
- **The link is checked before the costly hash and used up only after it**, so a weak password
  or a busy hasher leaves the link working for another try, and a bad token costs no hash.
- **A reset ends every session**, like a password change, and starts none: the user signs in with
  the new password (OWASP Forgot Password Cheat Sheet). A sign-in with the old password that is
  under way at that moment gets no session either (see [Sign-in](#sign-in)).
- **A reset verifies the email**: the link reached the mailbox, which is all a verification link
  proves. It also clears the login's lockout, so the owner is not kept out by someone else's
  guesses.
- **Nobody can keep the owner from a reset** by asking for resets of their account. The limit
  counts the emails of the last hour, which is how long a link works, so whenever it refuses an
  email, a link sent earlier still works.
- **This is how an address taken by someone else is won back.** Sign-up does not verify the
  address, so anyone can register with another person's email. The owner of the mailbox can
  reset the password, which signs the impostor out, replaces their password and verifies the
  address for the owner.

## Sending email

A request only adds a row to `email_outbox`, in the same transaction as the change it belongs to
(a transactional outbox). A background task of the server sends it.

```mermaid
sequenceDiagram
    autonumber
    participant T as Email task
    participant S as AuthService
    participant DB as PostgreSQL
    participant M as SmtpMailer

    loop every 2 s, and at once while there are emails
        T->>S: deliver_next_email()
        S->>S: make a new random token
        rect rgba(128, 128, 128, 0.15)
            Note over S,DB: claim_email, one transaction
            S->>DB: take the next pending email that is due, FOR UPDATE SKIP LOCKED
            S->>DB: count the attempt and schedule the next one
            S->>DB: INSERT into email_links the token's SHA-256, the address and the expiry
        end
        S->>M: send_link(address, purpose, token), 20 s at most
        alt accepted
            S->>DB: status sent
        else unreachable, no answer or "try later"
            Note over S,DB: stays pending, the next attempt is scheduled already
        else rejected for good, or the sixth attempt failed
            S->>DB: status failed
        end
    end
```

```mermaid
stateDiagram-v2
    direction LR
    [*] --> pending : requested
    pending --> pending : attempt failed, next in 1, 2, 4, 8, 16 min
    pending --> sent : the mail server took it
    pending --> failed : rejected, or 6 attempts failed
    pending --> cancelled : password changed or reset, email verified
    sent --> [*] : purged after a day
    failed --> [*] : purged after a day
    cancelled --> [*] : purged after a day
```

- **Emails survive** an outage of the mail server of up to half an hour, and a restart of the
  backend. If the backend stops between sending an email and recording it, the email goes out
  twice; both links work.
- **The queue holds no token.** The token is made when the email is sent and only its hash is
  stored, so neither the queue nor a backup of it opens a link. A link's lifetime starts when it
  is sent, not when it was requested.
- **One bad email does not hold up the others**: a server that accepts the connection and says
  nothing costs 20 s, and a rejected email is not tried again.
- **Several instances** can run the task at once; each takes different emails.
- **The limit per user** (`EmailLimits::DEFAULT`) holds whatever addresses the requests come from,
  so nobody can use the site to flood a mailbox. It counts rows of the queue, which no user action
  deletes. `failed` emails do not count, so a user can ask again at once.
- The link's address comes from `PUBLIC_URL`, never from the request's `Host`, so a forged
  header cannot make the email point to another site. The token is after `#`, which browsers do
  not send to servers, so it stays out of access logs and `Referer` headers. It is never logged.

## Logout

```mermaid
sequenceDiagram
    autonumber
    actor B as Browser
    participant H as handler
    participant S as AuthService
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
A wrong current password on the password-change form counts the same way as a failed sign-in. A
password reset by email ends the lock.

## Startup and background work

```mermaid
flowchart TD
    a([start]) --> b["Read settings from .env and the environment"]
    b --> c{"PASSWORD_PEPPER set and valid?<br/>PASSWORD_PEPPER_PREVIOUS valid if set?"}
    c -- no --> stop1(["exit with a message naming the variable"])
    c -- yes --> d{"Session timeouts valid?<br/>MAIL_FROM, PUBLIC_URL, SMTP_URL valid?<br/>FRONTEND_DIR empty or a built site?"}
    d -- no --> stop2([exit])
    d -- yes --> e["Connect to PostgreSQL<br/>up to 10 tries, 2 s apart"]
    e --> f["Run pending migrations"]
    f --> g["Build Argon2Hasher:<br/>one hashing slot per CPU,<br/>compute the dummy hash"]
    g --> h["Start the background tasks:<br/>email delivery every 2 s, purge every 10 min"]
    h --> i["Serve on port 3000"]
    i --> j["Ctrl+C or SIGTERM: stop accepting,<br/>finish requests in flight"]
    j --> k(["give background work 5 s, exit"])
```

- Without a pepper the server refuses to start, on purpose: hashes made without it would stay
  weaker for good. The error names the variable, never its value.
- The purge deletes sessions past either timeout, lockout rows with no attempt for a day, expired
  links, and emails requested more than a day ago. A failed purge is logged and retried on the next
  tick.

## When something fails

| Failure | What the client gets | What it leaves behind |
| --- | --- | --- |
| PostgreSQL down, or no connection free within 5 s | 500 `Internal server error`; forgot password still 202 | Nothing changes. Requests work again once the database is back, without a restart |
| Every hashing slot busy for 5 s | 503 + `Retry-After: 5` | Nothing. A sign-in attempt is not counted |
| Request still running after 15 s | 503 `Request took too long` | The handler stops, and a transaction under way is rolled back. A hash already started finishes and frees its slot. A sign-in attempt stays counted |
| OS random generator fails | 500 | No session is created |
| Stored hash is not Argon2id, or names an unknown pepper | 500, logged | Nothing changes |
| Rehash after a successful sign-in fails | Sign-in still succeeds; a warning is logged | The old hash stays and is replaced at a later sign-in |
| Ending the previous session at sign-in fails | Sign-in still succeeds; a warning is logged | The old session lives until it expires |
| Logout fails | 500, cookie not cleared | The session may still be live; the client can retry |
| Password change or reset fails at any step | 500 | Nothing changes: the old password, the sessions and the link stay as they were |
| Two password changes at once | One wins; the other gets 403 | The first new password is stored, and only the browser that sent it stays signed in |
| Two resets with the same link at once | One wins; the other gets 400 | One new password is stored |
| Mail server down, silent or refusing | Nothing visible | The email is tried again for half an hour, then given up; each failure is logged. A given-up email does not count toward the user's limit |
| Backend restart | Nothing visible | Sessions, lockouts and queued emails survive (PostgreSQL); per-IP counters start from zero |
| Several backend instances | Nothing visible | Sessions, lockouts and the email queue are shared; each instance counts the per-IP limit on its own |
