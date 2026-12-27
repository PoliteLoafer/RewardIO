# Auth API for the frontend

Everything the React app needs to sign users up, sign them in, keep track of the session, sign
them out, verify their email and reset a forgotten password. How the backend does it inside is
in [behavior.md](behavior.md).

## Basics

- **Same origin, relative URLs.** Call `/api/...` from the page's own origin. In development the
  Vite dev server proxies `/api` to the backend, so use `fetch('/api/signin')`, never
  `http://localhost:3000/api/signin`: a call to another origin gets no session cookie, and a
  write from another origin is refused with 403. There is no CORS.
- **JSON.** A request with a body sends `Content-Type: application/json`. Every response body is
  JSON, errors included.
- **The session is a cookie the app never touches.** Sign-in sets it, logout clears it, and the
  browser sends it with every same-origin `fetch` on its own (the default
  `credentials: 'same-origin'` is enough). It is `HttpOnly`, so JavaScript cannot read it. Store
  no token in `localStorage` or state. To learn whether the user is signed in, call
  `GET /api/me`.
- **Sessions end on their own**: after 30 minutes without requests that need a session, and 12
  hours after sign-in in any case. After that, every protected endpoint answers 401.

The cookie, for reference:

```text
Set-Cookie: __Host-rewardio_session=<43 characters>; Path=/; Max-Age=43200; HttpOnly; SameSite=Strict; Secure
```

With `AUTH_COOKIE_SECURE=false` in the backend's `.env` it is `rewardio_session`, without
`Secure`. Chrome and Firefox accept the secure cookie on `http://localhost`; set the variable to
`false` only for a browser that refuses it (some Safari versions, or another host over plain
HTTP).

## Endpoints

| Method | Path | Session | Request body | Success |
| --- | --- | --- | --- | --- |
| `POST` | `/api/signup` | no | `SignupRequest` | `201` + `User` |
| `POST` | `/api/signin` | no | `SigninRequest` | `200` + `User`, sets the cookie |
| `GET` | `/api/me` | required | none | `200` + `User` |
| `POST` | `/api/logout` | optional | none | `204`, clears the cookie |
| `POST` | `/api/logout-all` | required | none | `204`, clears the cookie |
| `PUT` | `/api/me/password` | required | `ChangePasswordRequest` | `204`, sets a new cookie |
| `POST` | `/api/me/verification-email` | required | none | `204` |
| `POST` | `/api/email/verify` | no | `VerifyEmailRequest` | `204` |
| `POST` | `/api/password/forgot` | no | `ForgotPasswordRequest` | `202`, always |
| `POST` | `/api/password/reset` | no | `ResetPasswordRequest` | `204`, no cookie |

The emailed links open two pages of the frontend; see
[Pages for the emailed links](#pages-for-the-emailed-links).

The frontend's side of this contract is `frontend/src/features/auth/api.ts` (the calls and types)
and `frontend/src/shared/api.ts` (errors); change them together with this document.

## Types

```ts
export type Role = 'User' | 'Admin'

/** What the API shows of a user. There is no id. */
export interface User {
  login: string
  name: string
  email: string
  /** Whether the user followed a link sent to `email`. */
  email_verified: boolean
  role: Role
}

export interface SignupRequest {
  login: string
  password: string
  name: string
  email: string
}

export interface SigninRequest {
  login: string
  password: string
}

/** Field names are snake_case. */
export interface ChangePasswordRequest {
  current_password: string
  new_password: string
}

/** The token from the link: the part after `#token=`. */
export interface VerifyEmailRequest {
  token: string
}

export interface ForgotPasswordRequest {
  email: string
}

export interface ResetPasswordRequest {
  token: string
  new_password: string
}

/** The body of every error. */
export interface ApiErrorBody {
  error: string
}
```

Fields the API does not know are ignored. A missing field or a field of the wrong type is a 422
(see [Errors](#errors)).

## POST /api/signup

Creates an account and emails a link to verify the address. It does **not** sign the user in.

```json
{
  "login": "Alice",
  "password": "correct horse battery staple",
  "name": "Alice Smith",
  "email": "Alice@Example.com"
}
```

`201 Created`:

```json
{
  "login": "alice",
  "name": "Alice Smith",
  "email": "alice@example.com",
  "email_verified": false,
  "role": "User"
}
```

The login and email come back trimmed and in lower case, as they are stored; show them from the
response. To sign the user in right away, call `POST /api/signin` with the same login and
password. Tell the user to check their inbox. The email goes out within seconds, or up to half an
hour later if the mail server is down; the user can ask for another one
(`POST /api/me/verification-email`).

| Status | `error` | When |
| --- | --- | --- |
| `400` | One of the messages in [Validation](#validation) | A field breaks a rule; only the first broken rule is reported, in the order login, email, name, password |
| `409` | `Login or email is already taken` | Another account has this login or email; the API does not say which |
| `429` | `Too many requests, try again later` | More than 20 password requests a minute from this IP; see `Retry-After` |
| `503` | `Server is busy, try again later` | The server is hashing too many passwords; `Retry-After: 5` |

## POST /api/signin

Checks the login and password and starts a session. The login is case-insensitive; the password
is compared exactly.

```json
{ "login": "alice", "password": "correct horse battery staple" }
```

`200 OK` with the `User` (the same shape as above) and `Set-Cookie`. If the browser already had
a session, that one ends.

| Status | `error` | When |
| --- | --- | --- |
| `401` | `Invalid login or password` | Wrong password, unknown login, or input no account can have. The API never says which |
| `403` | `Account is blocked` | The password is right, but the account is blocked |
| `429` | `Too many attempts, try again later` | This login is locked after repeated failures; see `Retry-After`. Until then even the right password is refused |
| `429` | `Too many requests, try again later` | More than 20 password requests a minute from this IP; see `Retry-After` |
| `503` | `Server is busy, try again later` | `Retry-After: 5`. The password was not checked, so this does not count as a failed attempt |

The lock of a login: 5 failed attempts are free, then the login is locked for 30 s, and after
each further failure for twice as long, up to 15 minutes. A successful sign-in or password reset ends it. Show
the user how long to wait from `Retry-After` (in seconds); both 429s can share one message, such
as "Too many attempts. Try again in 30 seconds."

## GET /api/me

The signed-in user. Call it when the app starts, to decide between the signed-in view and the
sign-in form.

`200 OK` with the `User`, or:

| Status | `error` | When |
| --- | --- | --- |
| `401` | `Unauthorized` | No session cookie, or the session has ended |

## POST /api/logout

Ends this browser's session and clears the cookie. Send no body. It answers `204 No Content`
with or without a session, so it is always safe to call.

| Status | `error` | When |
| --- | --- | --- |
| `500` | `Internal server error` | The session could not be deleted. The cookie is kept, so the session may still be live; offer to try again |

## POST /api/logout-all

Ends every session of the user, on every device, this one included, and clears the cookie. Send
no body. `204 No Content`.

| Status | `error` | When |
| --- | --- | --- |
| `401` | `Unauthorized` | No live session |

## PUT /api/me/password

Changes the password. Every other session of the user ends; this browser gets a new session
cookie and stays signed in. `204 No Content`; the browser stores the new cookie by itself.

```json
{ "current_password": "correct horse battery staple", "new_password": "a new long passphrase" }
```

| Status | `error` | When |
| --- | --- | --- |
| `400` | A password message from [Validation](#validation) | The new password breaks a rule |
| `401` | `Unauthorized` | No live session; checked before the body |
| `403` | `Current password is incorrect` | Wrong current password. It counts toward the same lock as failed sign-ins. Also returned when another password change for the same user finished first; this browser is then signed out too |
| `429` | `Too many attempts, try again later` | The user's login is locked; see `Retry-After` |
| `429` | `Too many requests, try again later` | More than 20 password requests a minute from this IP |
| `503` | `Server is busy, try again later` | `Retry-After: 5` |

## POST /api/me/verification-email

Emails the signed-in user a new verification link. Send no body. `204 No Content`: the email is
queued and goes out within seconds. Earlier links keep working until they expire.

| Status | `error` | When |
| --- | --- | --- |
| `401` | `Unauthorized` | No live session |
| `409` | `Email is already verified` | Nothing to do; refresh the user from `GET /api/me` |
| `429` | `Too many attempts, try again later` | One was requested less than a minute ago, or five in the last 24 hours; see `Retry-After` (up to a day). Emails that could not be delivered do not count |
| `429` | `Too many requests, try again later` | The per-IP limit; see `Retry-After` |

## POST /api/email/verify

Marks the email as verified with the token from a verification link. No session is needed: the
link may be opened on another device. `204 No Content`; `GET /api/me` shows
`email_verified: true` from then on.

```json
{ "token": "3wwZIp4EdPV3nCN-EW3Zk8viAXEKEQAIp3kdKjyuSZA" }
```

| Status | `error` | When |
| --- | --- | --- |
| `400` | `Link is invalid or has expired` | The token is malformed, unknown, already used, more than 24 hours old, or was sent to an address the user no longer has. The API never says which |
| `429` | `Too many requests, try again later` | The per-IP limit |

A link works once. If the user opens it twice, the second time is a 400 even though the email is
verified; when the user is signed in, check `GET /api/me` before showing an error.

## POST /api/password/forgot

Emails a password reset link to the address, if an active account has it.

```json
{ "email": "alice@example.com" }
```

`202 Accepted`, with no body, **whether or not an account has the address**: the answer never
tells who has an account here. Show the same message in every case, such as "If an account
uses this address, we have sent it a link. Check your inbox." The email is case-insensitive.

| Status | `error` | When |
| --- | --- | --- |
| `400` | `email address is not valid` | The address does not have the shape of one |
| `429` | `Too many requests, try again later` | The per-IP limit |

No email is sent, still with 202, for an unknown address, a blocked account, or when this
account already got a reset email in the last minute or three in the last hour. In the last case
an earlier link still works, so tell the user to look for it. The answer comes before the server
looks the address up, so even a failing database does not change it.

## POST /api/password/reset

Sets a new password with the token from a reset link. `204 No Content`, with no cookie: every
session of the user has ended, this browser's included, and the user signs in with the new
password. The email counts as verified from then on.

```json
{ "token": "3wwZIp4EdPV3nCN-EW3Zk8viAXEKEQAIp3kdKjyuSZA", "new_password": "a new long passphrase" }
```

| Status | `error` | When |
| --- | --- | --- |
| `400` | `Link is invalid or has expired` | The token is malformed, unknown, already used or more than an hour old. Offer to send a new link |
| `400` | A password message from [Validation](#validation) | The new password breaks a rule. The link still works: let the user try another password |
| `403` | `Account is blocked` | The account was blocked after the link was sent |
| `429` | `Too many requests, try again later` | The per-IP limit |
| `503` | `Server is busy, try again later` | `Retry-After: 5`. The link still works |

A login locked by failed sign-ins is unlocked by a successful reset.

## Pages for the emailed links

The emails link to two pages of the frontend (`VerifyEmailPage.tsx`, `ResetPasswordPage.tsx`), at
the site address the backend is configured with (`PUBLIC_URL`, `http://localhost:5173` in
development):

| Page | Link in the email | What it does |
| --- | --- | --- |
| `/verify-email` | `/verify-email#token=<43 characters>` | Posts the token to `POST /api/email/verify` when it opens, then shows the result |
| `/reset-password` | `/reset-password#token=<43 characters>` | Shows a form for the new password; posts the token and the password to `POST /api/password/reset` on submit |

- **The token is in the URL fragment** (after `#`), which browsers never send to a server, so it
  stays out of server logs and `Referer` headers. Read it with
  `new URLSearchParams(location.hash.slice(1)).get('token')`.
- **Remove it from the address bar** right away, before any request:
  `history.replaceState(null, '', location.pathname)`. Then it does not stay in the history or
  get copied with the URL.
- **Load nothing from other sites on these pages** (analytics, fonts, images), so the token
  cannot leak to them.
- **The reset page posts only when the user submits.** Some mail services open links in emails
  to scan them; a page that reset on load could use up the link before the user saw it. The
  verify page may post on load, since verifying twice changes nothing.
- A missing token, or a 400 `Link is invalid or has expired`, means the user needs a new link:
  offer "send a new link" (forgot password, or `POST /api/me/verification-email` when signed in).

## Errors

Every error has a JSON body `{ "error": "<message>" }`. The messages are English and
fine to show as they are, but there are no error codes: decide by status first, and for a 400 by
the message, which is one of the fixed texts in [Validation](#validation).

Any endpoint can also answer:

| Status | `error` | When | What to do |
| --- | --- | --- | --- |
| `403` | `Cross-site request rejected` | A `POST` or `PUT` that the browser marks as coming from another origin | A bug: call the API with a relative URL from the app's own origin. Or a proxy in front of the backend that replaces the `Host` header |
| `400` | `Request body is not valid JSON` | | A bug in the request |
| `404` | `Not found` | No such endpoint | A bug in the request |
| `405` | `Method not allowed` | The endpoint exists for other methods; see `Allow` | A bug in the request |
| `413` | `Request body is too large` | Over 16 KiB | Show the message |
| `415` | `Request body must be application/json` | No `Content-Type: application/json` | A bug in the request |
| `422` | `Request body has a missing field or a field of the wrong type` | | A bug in the request |
| `500` | `Internal server error` | The server or the database failed; details are only in the server log | Show a generic error and let the user try again |
| `503` | `Request took too long` | More than 15 seconds | Let the user try again |

`Retry-After` is a whole number of seconds. It comes with every 429 and with the 503 `Server is
busy`, not with the 503 `Request took too long`.

A proxy in front of the backend may answer with a body of its own (a 502 with HTML, for example),
so a client must not rely on the JSON to parse.

## Validation

The server checks these rules and answers 400 with the message shown. Checking them in the form
first gives faster feedback; the server stays the authority.

| Field | Rule | Message |
| --- | --- | --- |
| `login` | Trimmed and lower-cased by the server, then 3 to 32 characters of `a-z`, `0-9`, `.`, `_`, `-`, starting with a letter or digit | `login must be 3 to 32 characters of a-z, 0-9, '.', '_' or '-', starting with a letter or digit` |
| `email` | Trimmed and lower-cased, then `name@domain`: ASCII only, no quotes, brackets or spaces, no dot at the start or end of the name or two in a row, a domain with at least one dot, at most 254 characters. Whether the address works is checked by the verification email | `email address is not valid` |
| `name` | Trimmed, then 1 to 100 characters without control characters (line breaks, tabs) | `name must be 1 to 100 characters, without control characters` |
| `password`, `new_password` | 15 to 128 characters | `password must be 15 to 128 characters long` |
| `password`, `new_password` | Not the same as the login or the email, ignoring case | `password must not be the same as the login or email` |

When checking in the browser:

- Count characters the way the server does, as Unicode code points: `[...value].length`, not
  `value.length`. An emoji is 2 in `value.length` but 1 on the server.
- Never trim or change a password. Spaces count.
- Add no composition rules (digits, symbols, capitals): the server has none, on purpose, and a
  long passphrase is the best password. A length counter helps more.
- Let users paste into password fields, so password managers work.
- Sign-in has no validation errors: wrong input of any kind is a 401. Only require both fields to
  be filled in.

## Session handling in the app

```mermaid
sequenceDiagram
    actor U as User
    participant F as React app
    participant A as Backend /api

    F->>A: GET /api/me
    alt 200
        A-->>F: User
        F->>U: signed-in view
    else 401
        A-->>F: Unauthorized
        F->>U: sign-in form
        U->>F: login and password
        F->>A: POST /api/signin
        alt 200
            A-->>F: User + Set-Cookie
            F->>U: signed-in view
        else 401
            A-->>F: Invalid login or password
            F->>U: same message, form stays filled in
        else 429
            A-->>F: Retry-After seconds
            F->>U: countdown, submit disabled
        end
    end
    Note over F,A: Later, a 401 from any protected endpoint means the session ended
```

- **A 401 from a protected endpoint** means the session is over: it expired, the user signed out
  on another tab or everywhere, changed the password on another device, or was blocked. Clear the
  user from the app state and show the sign-in form, keeping the current route to return to.
  A 401 from `POST /api/signin` is only a wrong login or password.
- **Tabs share the cookie.** Signing out in one tab signs out all of them; the others find out at
  their next request.
- **Do not poll `/api/me` on a timer** to keep the session alive: that turns the idle timeout off
  for an unattended computer. Requests the user causes keep it alive on their own.
- **After a password change** the user stays signed in here; tell them other devices were signed
  out.
- **After a password reset** no browser is signed in, this one included: show the sign-in form
  with a message that the password was changed.
- **`email_verified: false`** restricts nothing yet. Show a reminder with a "send the link
  again" button (`POST /api/me/verification-email`).

## In development

- All browser requests reach the backend through the Vite proxy, from one address, so they share
  one per-IP budget of 20 requests a minute to the password and email-link endpoints. If testing
  hits `Too many requests, try again later`, wait a minute or restart the backend.
- **Emails go to Mailpit**, not to real mailboxes: open http://localhost:8025 to read them and
  follow the links. Mailpit runs with `docker compose up`.
- A user gets one email of each kind a minute, and at most five verification emails a day and three
  reset emails an hour. To send more while testing:
  `DELETE FROM email_outbox WHERE user_id = (SELECT id FROM users WHERE login = 'alice');`
- A login locked by test attempts can be freed in the database:
  `DELETE FROM login_attempts WHERE login_key = 'alice';`
- The backend does not start without `PASSWORD_PEPPER` in `.env`; see `README.md` ("How to Run").
