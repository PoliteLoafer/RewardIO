# Axum + React TS Project

![CI](https://github.com/<OWNER>/<REPOSITORY>/actions/workflows/ci.yml/badge.svg)

This project consists of a Rust backend (Axum) and a React TypeScript frontend (Vite), orchestrated with Docker Compose.

## Structure

- `/crates/core`: Pure business logic, models, and traits (domain).
- `/crates/infra`: Infrastructure implementations (database, external services).
- `/crates/api`: Axum web server (entry point).
- `/crates/testing`: Test support: in-memory implementations and the contract tests for storage.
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

    Once there are real users, back the pepper up apart from the database: without it no stored
    password can be checked.

2.  **Start the project:**

    ```bash
    docker compose up
    ```

    If you need to rebuild images (for example, after Dockerfile/dependency changes):

    ```bash
    docker compose up --build --renew-anon-volumes
    ```

    (`--renew-anon-volumes` makes the frontend container pick up new npm packages.)

3.  **Access the applications:**

    - **Frontend:** [http://localhost:5173](http://localhost:5173)
    - **Backend:** [http://localhost:3000](http://localhost:3000), the API under `/api` and the
      site as built into the image (the emails link to the one on port 5173)
    - **Mailpit** (catches every email the backend sends): [http://localhost:8025](http://localhost:8025)

## Running Tests

You can run all backend tests using Cargo:

```bash
cargo test
```

Or using the provided script:

```bash
./scripts/test.sh
```

The tests of the PostgreSQL storage (`crates/infra/tests/postgres_store.rs`) need a server and are
reported as `ignored` without one. CI runs them. To run them locally on the Compose PostgreSQL
(each test creates a database of its own and drops it):

```bash
docker compose up -d postgres
DATABASE_URL=postgres://rewardio:rewardio@localhost:5432/postgres \
  cargo test -p rewardio-infra --test postgres_store -- --include-ignored
```

The frontend tests need no backend:

```bash
cd frontend && npm ci && npm test
```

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

## Documentation

How each part of the project works is in [`docs/`](docs/):

- [`docs/back/auth/`](docs/back/auth/README.md): sign-up, sign-in, sessions, email verification
  and password reset. Its [`api.md`](docs/back/auth/api.md) is the API contract for the frontend.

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
- `20261219074516_auth_sessions_and_lockout`
- `20261222201037_email_verification_and_password_reset`
- `20261222204903_drop_hello_messages`
- `20261222205210_email_outbox_and_password_version`

What a migration changes, and what its down file loses, is in the migration files and in the
docs of the feature (for auth, [`docs/back/auth/data.md`](docs/back/auth/data.md)).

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
