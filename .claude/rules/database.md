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
- Turn rows into domain types in the repository. A value the domain does not know (such as a
  role other than `admin`/`user`) is an `InfraError::DataMapping`, which becomes
  `RepositoryError::Validation`, never a panic.
- Map sqlx errors through `InfraError` into `RepositoryError`. A unique violation (SQLSTATE
  `23505`) is `RepositoryError::Conflict`, as `PostgresUserRepository::map_sqlx_error` does.
- `UserRepository::save` is an upsert keyed by `login`. `JsonUserRepository` must keep the same
  contract as `PostgresUserRepository`, because the API tests run against it.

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
