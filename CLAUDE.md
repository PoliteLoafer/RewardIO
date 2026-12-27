# RewardIO

Rust backend (Axum, PostgreSQL through SQLx) and a React + TypeScript (Vite) frontend, run
together with Docker Compose. The backend is a workspace of four crates: `core` (domain),
`infra` (adapters), `api` (HTTP and startup) and `testing` (test support, never shipped).

## Commands

- Build: `cargo build --workspace`
- Test: `cargo test --workspace` (one crate: `cargo test -p rewardio-api`). The tests need no
  database, and the whole workspace runs in seconds. The PostgreSQL storage tests
  (`crates/infra/tests/postgres_store.rs`) are `ignored` without a server; run them with
  `DATABASE_URL` set and `-- --include-ignored`, as CI does (the command is in `README.md`).
- Frontend: `npm test` and `npm run build` in `frontend/`.
- Lint: `cargo clippy --workspace --all-targets -- -D warnings`
- Format: `cargo fmt --all`
- Dependency audit: `cargo audit` (install once with `cargo install cargo-audit --locked`)
- Run everything: `docker compose up --build`. The backend is on :3000, the frontend on :5173,
  and Mailpit, which catches every email the backend sends, on :8025.
  The backend refuses to start without `PASSWORD_PEPPER` in `.env` (see `.env.example`).
- Migrations need a running PostgreSQL; the commands are in `README.md` ("Database Migrations").

## Before a change is done

- Run fmt, clippy and the workspace tests. CI (`.github/workflows/ci.yml`) fails on any of
  them, and also checks the MSRV and the frontend's tests and build.
- After changing a `Cargo.toml` or `Cargo.lock`, also run `cargo audit`
  (`.github/workflows/audit.yml` runs it on every pull request and daily).
- The CI job names are required status checks on `master`. Renaming a job blocks every pull
  request until the branch protection lists the new name, so leave them as they are.
- A change to authentication (an endpoint, a status, a rule, a table) updates `docs/back/auth/`
  in the same change; `api.md` there is the contract the frontend is built against
  (`frontend/src/features/auth/api.ts`).
- `README.md` stays short: setup, commands and links. How a feature works goes in `docs/`
  (auth in `docs/back/auth/`), not in the README.
- A new feature comes with tests that check observable behaviour (status, body, stored state,
  side effects), not code that only runs for coverage.
- When a test fails, fix the code. Change the test only if the test itself is wrong, and say
  so: a weakened assertion hides the bug from CI.

## Conventions

- Rust code follows Microsoft's [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/).
  The lint set (the guideline baseline plus stricter project additions) is in the root
  `Cargo.toml`; clippy enforces it.
- Rust 1.100, edition 2024: `rust-version` in the root `Cargo.toml` and
  `rust:1.100-slim-bookworm` in `backend.Dockerfile`. Change both together.
- `Cargo.lock` is committed, and CI builds with `--locked`.
- When an instruction here names a file, command or type that no longer matches the code, trust
  the code and point out the mismatch, so the instruction can be fixed.

## Rules

`.claude/rules/` holds the detailed rules. `architecture.md` is always loaded; the others load
when a matching file is opened:

- `rust.md`: Microsoft guideline conventions that clippy cannot check, errors, logging, tests
- `api.md`: Axum handlers, DTOs, status codes and route tests in `crates/api`
- `database.md`: SQLx queries, repositories and migrations
- `security.md`: passwords, sessions, secrets, sensitive data and the dependency audit
- `frontend.md`: structure, API calls and tests of the React app
