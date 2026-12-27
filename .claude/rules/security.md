---
paths:
  - "crates/*/src/auth/**"
  - "crates/api/src/security/**"
  - "crates/api/src/{app,background,config,frontend,main}.rs"
  - "crates/api/migrations/**"
  - "frontend/src/features/auth/**"
  - "**/Cargo.toml"
  - "Cargo.lock"
  - ".cargo/audit.toml"
  - "docker-compose.yml"
  - ".env.example"
---

# Security rules

A user who reuses a password elsewhere is exposed by a leak here, so assume the database and its
backups can leak and make that leak useless: no plain passwords, no usable hashes without the
pepper, no usable session tokens.

## Sensitive data

Sensitive: passwords, password hashes, session tokens and cookie values, the tokens in emailed
links, the password peppers, `postgres_url` and `smtp_url` (they contain passwords).

- Never put them in logs, error messages, panic messages or responses.
- Types that hold one implement `Debug` by hand and print `<redacted>` (`Password`,
  `PasswordHash`, `SecretToken`, `Pepper`, `Config`, `MailSettings`), with a test that the value
  does not appear in the output. A request DTO holds passwords as `Password`, so it can derive
  `Debug`; one with a link token (`VerifyEmailRequest`, `ResetPasswordRequest`) writes it by hand.
- Security events are logged with the target `audit` and a `user_id`. Do not log the login of a
  failed sign-in: people type their password into the login field.
- `.env` holds real values and is blocked in `.claude/settings.json`; `.env.example` is the
  template.

## Passwords

- `Argon2Hasher` (`infra`) hashes with Argon2id at `HashCost::RECOMMENDED` (64 MiB, 3 passes,
  1 lane: RFC 9106, OWASP) and keys every hash with a pepper (`REWARDIO__PASSWORD_PEPPER`). The
  pepper lives only in the environment, so a leaked database cannot be guessed offline. There is
  no default; the server refuses to start without one.
- The pepper's id is stored in each hash (`keyid`). To rotate, set a new pepper with a new id and
  move the old one to `REWARDIO__PASSWORD_PEPPER_PREVIOUS`; each user is rehashed at their next
  sign-in. Never change the secret behind an id that is in use. Losing the pepper makes every
  stored password unusable, so it is backed up apart from the database.
- A stored value that is not an Argon2id hash is an error (500, logged), never a match.
- Hashing runs in `spawn_blocking`, at most one per CPU. A request that waits more than 5 s for
  a slot gets 503 instead of queueing without bound.
- Each new password raises `users.password_version`, and a session is stored only if the version is
  still the one whose hash was checked. Without that, a sign-in that overlaps a reset would leave a
  session behind on the old password. Keep it for every new way to sign in.
- A new password has 15 to 128 characters (NIST SP 800-63B-4, single-factor) and differs from
  the login and the email. No composition rules. The bounds are `PASSWORD_MIN_CHARS` and
  `PASSWORD_MAX_CHARS`.
- Sign-in answers 401 "Invalid login or password" for an unknown login and for a wrong password,
  and an unknown login still costs one hash (`verify_dummy`), so neither the answer nor the
  timing shows whether a login exists. Keep both when changing sign-in.

## Guessing

- Per login, `LockoutPolicy::DEFAULT`: 5 failures are free, then the login is locked for 30 s,
  doubling up to 15 min. An attempt is counted before the password is checked, atomically in the
  database, so parallel requests cannot get past the limit, and taken back if the password could
  not be checked (a busy server). Unknown logins are counted too. The
  cost is that anyone can keep a known login locked; the per-IP limit slows that down.
- Per IP, 20 requests a minute to the routes that check or set a password, create an account,
  or send or use an emailed link (sign-up, sign-in, password change, new verification email,
  email verification, forgot password, password reset). The counter is in memory, per
  instance. `ClientIp` reads `X-Forwarded-For` only for `TRUSTED_PROXY_HOPS` proxies, since
  anyone can send the header; IPv6 counts per /64, and an IPv4 address written as IPv6 as IPv4.

## Sessions

- The cookie holds 32 random bytes from the OS; the database stores only their SHA-256, so a
  leaked `sessions` table opens no session. Only `SessionCookie` builds the cookie:
  `__Host-rewardio_session`, `HttpOnly`, `SameSite=Strict`, `Secure`, `Path=/`. With
  `auth_cookie_secure = false` (plain HTTP other than localhost) it is `rewardio_session`
  without `Secure`.
- A session ends after 30 min idle or 12 h in all (`SESSION_*_TIMEOUT_SECS`). The user and their
  status are read on every request, so blocking a user ends their sessions at once.
- Sign-in ends the session the request came with (fixation). A password change ends every
  session of the user and issues a new one. Logout deletes the session row.
- Protected handlers take the `AuthUser` extractor; they never read the cookie themselves.

## Emailed links

- A link carries a `SecretToken`; `email_links` stores only its SHA-256, the purpose, and the
  address it went to. A link works once, expires (24 h to verify, 1 h to reset) and is refused if
  the user's address has changed since.
- Emails go through the queue `email_outbox`, whose rows hold no token: the token is made when the
  email is sent. A request never waits for the mail server, and a failed delivery is logged without
  the token.
- `EmailLimits::DEFAULT` limits emails per user and purpose, whatever addresses the requests come
  from. It counts rows of the queue, so nothing a user can do may delete those. It counts over the
  lifetime of a link; a longer window would let anyone keep an owner from resetting their password.
- `Email::parse` accepts plain ASCII addresses only, and the mailer builds an `Address` from them.
  Do not loosen either without checking that `x<victim@example.com>` cannot reach the victim.
- Forgot password answers 202 before the address is looked up, so neither the answer nor its timing
  says whether an account exists. Only a malformed address is a 400. Keep it that way.
- A reset checks the link before hashing and uses it up only after. In one transaction it sets the
  password, ends every session, deletes the links, verifies the email and clears the lockout. It
  starts no session. A password change deletes the reset links.
- Links point to `PUBLIC_URL` from the settings, never to the request's `Host`. The token goes
  in the URL fragment (`#token=`), which browsers do not send to servers. The pages take it out of
  the address bar at once, and the reset page sends nothing before the user submits.
- Plain `smtp://` is for a local catcher such as Mailpit only; production uses `smtps://` or
  `?tls=required`.

## Requests

- `reject_cross_site_writes` refuses writes from other sites (`Sec-Fetch-Site`, else `Origin`
  against `Host`), so a proxy must pass on the `Host` it received. There is no CORS layer: the
  browser reaches the API on the frontend's origin, through the Vite proxy in development and
  because the backend serves the site in production. If CORS is ever needed, list the origins; never
  allow any origin with credentials.
- `app::router` sets the security headers, a 16 KiB body limit and a 15 s timeout. A route added
  there gets them all. The site's pages have their own `Content-Security-Policy` (`frontend.rs`):
  own files only, no inline scripts or styles.

## Dependencies

`cargo audit` (RustSec) must pass; CI runs it on every push and pull request, and daily.
Its configuration, `.cargo/audit.toml`, also fails on unmaintained, unsound and yanked crates.

- `npm audit` in `frontend/` must be clean too; the same workflow runs it.
- Before adding a dependency, prefer a widely used, maintained crate and enable only the
  features you use. Run `cargo audit` after every change to a `Cargo.toml` or `Cargo.lock`.
- When an advisory appears, update first (`cargo update -p <crate>`, or a newer version of the
  crate that pulls it in). `cargo audit` reads `Cargo.lock` only, and the lockfile also lists
  crates that are never built (for example sqlx's sqlite and mysql drivers); check with
  `cargo tree -i <crate> --target all`.
- Ignore an advisory in `.cargo/audit.toml` only when no fixed version can be used, with a
  comment saying why it does not reach this service. Never ignore one just to make CI pass.
