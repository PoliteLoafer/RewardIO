# Axum + React TS Project

![CI](https://github.com/<OWNER>/<REPOSITORY>/actions/workflows/ci.yml/badge.svg)

This project consists of a Rust backend (Axum) and a React TypeScript frontend (Vite), orchestrated with Docker Compose.

## Structure

- `/crates/core`: Pure business logic, models, and traits (domain).
- `/crates/infra`: Infrastructure implementations (database, external services).
- `/crates/api`: Axum web server (entry point).
- `/frontend`: React + TypeScript + Vite app.
- `docker-compose.yml`: Orchestration for both services.

## How to Run

Ensure you have Docker and Docker Compose installed.

1.  **Create `.env`** from the template and set the password pepper. The backend does not start
    without one:

    ```bash
    cp .env.example .env
    sed -i.bak "s|^PASSWORD_PEPPER=$|PASSWORD_PEPPER=v1:$(openssl rand -base64 32)|" .env && rm .env.bak
    ```

    Read [Authentication](#authentication) before using a pepper with real users.

2.  **Start the project:**

    ```bash
    docker compose up
    ```

    If you need to rebuild images (for example, after Dockerfile/dependency changes):

    ```bash
    docker compose up --build
    ```

3.  **Access the applications:**

    - **Frontend:** [http://localhost:5173](http://localhost:5173)
    - **Backend API:** [http://localhost:3000/api/hello](http://localhost:3000/api/hello)

## Running Tests

You can run all backend tests using Cargo:

```bash
cargo test
```

Or using the provided script:

```bash
./scripts/test.sh
```

The PostgreSQL repository tests (`crates/infra/tests/postgres_tests.rs`) need a database and
pass without checking anything when `REWARDIO_TEST_DATABASE_URL` is not set. CI sets it. To run
them locally against a scratch database in the Compose PostgreSQL:

```bash
docker compose up -d postgres
docker compose exec postgres psql -U rewardio -c "CREATE DATABASE rewardio_test"
REWARDIO_TEST_DATABASE_URL=postgres://rewardio:rewardio@localhost:5432/rewardio_test \
  cargo test -p rewardio-infra --test postgres_tests
```

To run tests for a specific crate:

```bash
cargo test -p rewardio-core
cargo test -p rewardio-infra
cargo test -p rewardio-api
```

### Running Tests in Docker

If you want to run tests within the Docker environment (to ensure consistency with production), you can use the following command:

```bash
docker compose run --rm backend cargo test
```

The frontend is configured to proxy `/api` requests to the backend service.

## Code Quality

The Rust code follows Microsoft's [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/).
CI runs these checks and fails on any warning:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo audit
```

The lint set is in the root `Cargo.toml` (`[workspace.lints]`). `cargo audit` checks `Cargo.lock`
against the RustSec advisory database. Install it once with `cargo install cargo-audit --locked`.

## Authentication

Sign-up, sign-in and sessions live in `crates/core/src/services/auth.rs`; the rules behind them
are in `.claude/rules/security.md`. The full description, with class, sequence, state and data
diagrams, is in [`docs/back/auth/`](docs/back/auth/README.md); the API contract for the frontend
is [`docs/back/auth/api.md`](docs/back/auth/api.md).

| Method | Path | Success | Errors |
| --- | --- | --- | --- |
| POST | `/api/signup` | 201, the user | 400 invalid input, 409 login or email taken |
| POST | `/api/signin` | 200, the user, session cookie | 401 (also for an unknown login), 403 blocked, 429 locked |
| GET | `/api/me` | 200, the user | 401 |
| POST | `/api/logout` | 204, session ended, cookie cleared (also without a session) | |
| POST | `/api/logout-all` | 204, every session of the user ended | 401 |
| PUT | `/api/me/password` | 204, other sessions ended, new cookie | 400, 401, 403 wrong current password, 429 |

Error bodies are `{ "error": "<message>" }`, and a 429 or 503 carries `Retry-After`. Any route
can answer 500 when storage fails. The routes that check a password also answer 429 past the
per-IP limit and 503 when hashing is saturated. A write from another site gets 403, and a body
that is not the expected JSON gets Axum's plain-text 400, 415 or 422.

- **Passwords** are hashed with Argon2id (64 MiB, 3 passes) keyed with a pepper. A new password
  has 15 to 128 characters.
- **The pepper** (`PASSWORD_PEPPER`) is kept out of the database, so a stolen database or backup
  cannot be used to guess passwords. Back it up apart from the database: if it is lost, no
  stored password can be checked again. Never change the secret of an id in use. To rotate, move
  the current value to `PASSWORD_PEPPER_PREVIOUS` and set a new one with a new id (`v2:…`);
  users move to the new pepper as they sign in.
- **Sessions** are random tokens in an `HttpOnly`, `SameSite=Strict` cookie; the database keeps
  only their SHA-256. A session ends after 30 minutes idle or 12 hours in all.
- **Guessing** is limited per login (5 free failures, then a lock from 30 s doubling to 15 min)
  and per IP (20 password requests a minute, counted in memory per instance). Behind a reverse
  proxy, set `TRUSTED_PROXY_HOPS` so the limit sees the client's address and not the proxy's.

## AI Collaboration Docs

Instructions for AI coding agents (Claude Code):

- `CLAUDE.md` — commands, checks before a change is done, and project conventions.
- `.claude/rules/` — detailed rules (architecture, Rust, API, database, security); the path-scoped
  ones load when Claude opens matching files.
- `.claude/skills/` — step-by-step procedures Claude uses on its own or via `/add-endpoint` and
  `/add-migration`. `add-migration/scripts/check_migration.sh` can also be run by hand to check
  the newest migration on a scratch database (needs Docker and sqlx-cli).

## Database Migrations (SQLx)

Migrations for the backend API are stored in `crates/api/migrations` and use SQLx reversible files:

- `*.up.sql` — apply migration
- `*.down.sql` — rollback migration

Current migrations:

- `20231027120000_create_users_and_roles`
- `20260515141300_create_hello_messages`
- `20261219074516_auth_sessions_and_lockout`: renames `users.password` to `password_hash`, adds
  `users.status` and lower-case checks on logins and emails, and creates `sessions` and
  `login_attempts`. It converts no data: there were no accounts before it. Its down file deletes
  all sessions, lockout state and statuses, and the code from before it cannot check Argon2id
  hashes.

### Prerequisites

1. Ensure Postgres is running (for local setup, via Docker Compose):

```bash
docker compose up -d postgres
```

2. Install SQLx CLI (once):

```bash
cargo install sqlx-cli --no-default-features --features rustls,postgres
```

### Apply migrations

```bash
sqlx migrate run --source crates/api/migrations --database-url postgres://rewardio:rewardio@localhost:5432/rewardio
```

### Rollback the latest migration

```bash
sqlx migrate revert --source crates/api/migrations --database-url postgres://rewardio:rewardio@localhost:5432/rewardio
```

### Check migration status

```bash
sqlx migrate info --source crates/api/migrations --database-url postgres://rewardio:rewardio@localhost:5432/rewardio
```
