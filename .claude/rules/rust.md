---
paths:
  - "**/*.rs"
  - "**/Cargo.toml"
  - "clippy.toml"
---

# Rust conventions

The project follows Microsoft's Pragmatic Rust Guidelines. The full text, written for agents, is
at <https://microsoft.github.io/rust-guidelines/agents/all.txt>; the IDs (`M-…`) below can be
looked up there. Clippy enforces the mechanical rules (for example `Debug` on public types,
`#[must_use]`, `# Errors` and `# Panics` doc sections, casts, and no `unwrap`, `println!` or
`unsafe`). This file covers what it cannot check.

## Lint overrides

- Fix the cause first. If a lint is wrong for one item, put `#[expect(lint, reason = "…")]` on
  the smallest item (M-LINT-OVERRIDE-EXPECT). An attribute on a macro-call statement is ignored,
  so wrap the call in a small function, as `logger::report_before_logging` does.
- Workspace-wide opt-outs go in the "Project opt-outs" block of the root `Cargo.toml`, with a
  comment saying why.

## Workspace

- Versions are declared once in the root `[workspace.dependencies]`. Members write
  `foo.workspace = true` and add only the features they use (M-CARGO-WORKSPACE).
- Crates inherit `version`, `edition`, `rust-version`, `license`, `repository` and `publish`
  from `[workspace.package]`, and end with `[lints] workspace = true`.

## Panics and errors

- Input from a request, the database, the environment or the filesystem is handled as a
  `Result`. `expect` is only for invariants, and its message states the invariant, as in
  `expect("valid auth cookie header")` (M-PANIC-ON-BUG, M-PANIC-MESSAGE). A panic in a handler
  drops the request, and nothing may rely on catching it (M-PANIC-IS-STOP).
- `core` uses `thiserror` enums (`StoreError`, `AuthError`). Extend them before adding an error
  type, and convert at the layer boundaries: sqlx → `StoreError` → service error → `ApiError`.
- `api` startup code returns `Box<dyn std::error::Error>`. Do not add a second application error
  type such as `anyhow` (M-APP-ERROR).

## Code

- A type that holds a secret gets a hand-written `Debug` that prints `<redacted>`, plus a test
  (see `security.md`).
- Magic values are named constants or carry a comment saying where they come from, like
  `HashCost::RECOMMENDED` or SQLSTATE `23505` (M-DOCUMENTED-MAGIC).
- New names leave out filler words such as `Manager`, `Service` and `Impl` (M-WEASEL-WORDS). Do
  not rename existing items as a drive-by.
- New log calls are structured (M-LOG-STRUCTURED): values go in named fields and the message
  stays constant, e.g. `tracing::warn!(attempt, error = %error, "failed to connect to postgres")`.
  Existing calls that format values into the message are the older style.
- Async code must not block: use `tokio::fs` and `tokio::time::sleep`. CPU-heavy work runs in
  `spawn_blocking` behind a limit, as `Argon2Hasher::run` does with password hashing.
- `core` reads the time only through the `Clock` trait, so tests can move it.

## Tests

- Unit tests sit next to the code in `#[cfg(test)] mod tests`; integration tests live in
  `crates/<crate>/tests/`.
- `crates/testing` has the shared doubles: `MemoryAuthStore`, `FakeHasher`, `RecordingMailer`,
  `ManualClock`. Add to them rather than writing another mock. `core` services are tested against
  them in `crates/core/tests/`; HTTP behaviour in `crates/api/tests/` through `app::router` and
  `tower::ServiceExt::oneshot`.
- Storage is tested by the contract in `crates/testing/src/contract.rs`, on the in-memory store and,
  in `crates/infra/tests/postgres_store.rs`, on PostgreSQL. A test that needs a server is
  `#[ignore]`d with a reason, so that it is never mistaken for passed.
- Tests do not wait for real time: they move the `ManualClock`, or pause tokio's clock
  (`#[tokio::test(start_paused = true)]`).
- Assert against known values (status codes, bodies, error variants), not against the code's
  own output (M-TAUTOLOGICAL-TESTS).
- To test configuration, pass variables with `config::Environment::source`, as the `config.rs`
  tests do (`env::set_var` needs `unsafe`, which the workspace forbids). Tests write no files
  into the working directory.
