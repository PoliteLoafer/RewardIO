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

    Once there are real users, back the pepper up apart from the database: without it no stored
    password can be checked.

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
