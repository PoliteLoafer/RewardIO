---
paths:
  - "crates/infra/**"
  - "crates/api/migrations/**"
  - "crates/api/src/main.rs"
---

# Database rules

## Queries

- SQL lives only in `infra`. Always bind values (`$1` with `.bind(…)`); never `format!` a value
  into SQL.
- Use the runtime-checked `sqlx::query`, `query_as` and `query_scalar`. The compile-time
  `query!` macros need a database or prepared offline data at build time, and neither CI nor the
  Docker build has one.
- Read rows into `#[derive(FromRow)]` structs with named columns, not tuples, and turn them into
  domain types with `TryFrom` (`auth/rows.rs`). A value the domain does not know (such as a role
  other than `admin`/`user`) is `StoreError::Corrupt`, never a panic.
- Map sqlx errors with `error::store_error`. A unique violation (SQLSTATE `23505`) is
  `StoreError::Conflict`; anything else is `Unavailable`.
- A store holds a `PgPool`, which is a handle already; it needs no `Arc`.
- A store method follows a use case, not a table: whatever must happen together is one method and
  one transaction, as `reset_password` does.
- A read-modify-write that must not race runs in one transaction with `SELECT … FOR UPDATE`, as
  `admit_attempt` does. A change that depends on the current value is a conditional
  `UPDATE … WHERE`, as `change_password` does, and reports whether it applied.
- Transactions take locks in one order, or they deadlock: the user's row first, then what belongs
  to the user. `NO KEY UPDATE` is enough on `users`, and leaves inserts that reference it free.
- A task that works off a queue table takes rows with `FOR UPDATE SKIP LOCKED`, and a row it cannot
  handle is marked as failed, so that it does not hold up the rest (`claim_email`).
- `MemoryAuthStore` (`crates/testing`) keeps the same contract as `PostgresAuthStore`, because the
  other tests run against it. A new or changed store method gets a test in
  `crates/testing/src/contract.rs`, which runs on both. What only a database can show goes in
  `crates/infra/tests/postgres_store.rs`. The command to run it is in `README.md`.

## Migrations

- Migrations are in `crates/api/migrations/` as reversible pairs:
  `<timestamp>_<name>.up.sql` and `<timestamp>_<name>.down.sql`. The down file undoes exactly
  what the up file does.
- Never edit a migration that has been merged; add a new one. Databases that already ran it
  would not pick the change up, and sqlx refuses to start when a checksum changed.
- The backend runs pending migrations at startup (`MIGRATOR.run` in `main.rs`) against live
  data, so a migration must work on a filled table: add columns as nullable or with a default.
- `sqlx::migrate!` embeds the files at compile time; rebuild after adding one.
- New migrations follow the `add-migration` skill, whose script proves on a scratch database
  that the migration applies on existing rows and that its down file restores the schema.
