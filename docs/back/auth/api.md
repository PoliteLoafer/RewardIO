# Auth API for the frontend

Everything the React app needs to sign users up, sign them in, keep track of the session and
sign them out. How the backend does it inside is in [behavior.md](behavior.md).

## Basics

- **Same origin, relative URLs.** Call `/api/...` from the page's own origin. In development the
  Vite dev server proxies `/api` to the backend, so use `fetch('/api/signin')`, never
  `http://localhost:3000/api/signin`: a call to another origin gets no session cookie, and a
  write from another origin is refused with 403. There is no CORS.
- **JSON.** A request with a body sends `Content-Type: application/json`. Every response body the
  API writes is JSON.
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

## Types

```ts
export type Role = 'User' | 'Admin'

/** What the API shows of a user. There is no id. */
export interface User {
  login: string
  name: string
  email: string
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

/** The body of every error the API writes itself. */
export interface ApiErrorBody {
  error: string
}
```

Fields the API does not know are ignored. A missing field or a field of the wrong type is a 422
(see [Errors](#errors)).

## POST /api/signup

Creates an account. It does **not** sign the user in.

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
{ "login": "alice", "name": "Alice Smith", "email": "alice@example.com", "role": "User" }
```

The login and email come back trimmed and in lower case, as they are stored; show them from the
response. To sign the user in right away, call `POST /api/signin` with the same login and
password.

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
| `503` | `Server is busy, try again later` | `Retry-After: 5` |

The lock of a login: 5 failed attempts are free, then the login is locked for 30 s, and after
each further failure for twice as long, up to 15 minutes. A successful sign-in resets it. Show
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

## Errors

Errors the API writes have a JSON body `{ "error": "<message>" }`. The messages are English and
fine to show as they are, but there are no error codes: decide by status first, and for a 400 by
the message, which is one of the fixed texts in [Validation](#validation).

Any endpoint can also answer:

| Status | Body | When | What to do |
| --- | --- | --- | --- |
| `403` | `{ "error": "Cross-site request rejected" }` | A `POST` or `PUT` that the browser marks as coming from another origin | A bug: call the API with a relative URL from the app's own origin |
| `400`, `413`, `415`, `422` | **Plain text**, not JSON | The body is not valid JSON (400), is over 16 KiB (413), lacks `Content-Type: application/json` (415), or misses a field or has a wrong type (422) | A bug in the request; show a generic error |
| `500` | `{ "error": "Internal server error" }` | The server or the database failed; details are only in the server log | Show a generic error and let the user try again |
| `503` | **Empty** | The request took more than 15 seconds | Let the user try again |

`Retry-After` is a whole number of seconds. It comes with every 429 and with the 503 `Server is
busy`, not with the timeout 503.

## Validation

The server checks these rules and answers 400 with the message shown. Checking them in the form
first gives faster feedback; the server stays the authority.

| Field | Rule | Message |
| --- | --- | --- |
| `login` | Trimmed and lower-cased by the server, then 3 to 32 characters of `a-z`, `0-9`, `.`, `_`, `-`, starting with a letter or digit | `login must be 3 to 32 characters of a-z, 0-9, '.', '_' or '-', starting with a letter or digit` |
| `email` | Trimmed and lower-cased, then one `@` with text before it, a domain with a dot not at its start or end, no spaces, at most 254 characters. The address is not verified | `email address is not valid` |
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

## Example client

A small wrapper that turns every non-2xx answer into an `ApiError` with the status, the message
and `Retry-After`, whatever the body's format.

```ts
export class ApiError extends Error {
  readonly status: number
  readonly retryAfterSecs: number | undefined

  constructor(status: number, message: string, retryAfterSecs: number | undefined) {
    super(message)
    this.status = status
    this.retryAfterSecs = retryAfterSecs
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(`/api${path}`, {
    method,
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  if (response.ok) {
    // 204 No Content has no body.
    return (response.status === 204 ? undefined : await response.json()) as T
  }

  // Errors from the API are JSON; errors from the HTTP framework are plain text or empty.
  const isJson = response.headers.get('Content-Type')?.startsWith('application/json') ?? false
  const message = isJson ? ((await response.json()) as ApiErrorBody).error : 'Request failed'
  const retryAfter = response.headers.get('Retry-After')
  throw new ApiError(response.status, message, retryAfter === null ? undefined : Number(retryAfter))
}

export const authApi = {
  signUp: (data: SignupRequest) => request<User>('POST', '/signup', data),
  signIn: (data: SigninRequest) => request<User>('POST', '/signin', data),
  me: () => request<User>('GET', '/me'),
  logout: () => request<void>('POST', '/logout'),
  logoutAll: () => request<void>('POST', '/logout-all'),
  changePassword: (data: ChangePasswordRequest) => request<void>('PUT', '/me/password', data),
}
```

## In development

- All browser requests reach the backend through the Vite proxy, from one address, so they share
  one per-IP budget of 20 password requests a minute. If testing hits
  `Too many requests, try again later`, wait a minute or restart the backend.
- A login locked by test attempts can be freed in the database:
  `DELETE FROM login_attempts WHERE login_key = 'alice';`
- The backend does not start without `PASSWORD_PEPPER` in `.env`; see `README.md` ("How to Run").
