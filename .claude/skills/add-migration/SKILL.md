---
name: add-migration
description: Adds a reversible SQLx migration to RewardIO (crates/api/migrations) and proves it applies on existing data, reverts to the exact previous schema and re-applies. Use it whenever a change needs a new table, column, index, constraint or data fix in PostgreSQL, even when the user only asks for the feature behind it (e.g. "store the user's avatar", "add a rewards table", "make email optional").
argument-hint: "<what the migration changes>"
---

# Add a migration

The backend runs pending migrations at startup against live data (`MIGRATOR.run` in
`crates/api/src/main.rs`), and `sqlx::migrate!` embeds the files at compile time. A migration
that fails on existing rows, or a down file that does not undo its up file, only shows up in a
real database, so prove both before calling the work done. `.claude/rules/database.md` applies.

## 1. Create the pair

- Never edit a migration that is already on `master` (check with
  `git log master --oneline -- crates/api/migrations/<file>`). Databases that ran it keep the old
  version, and sqlx refuses to start when an applied file's checksum changes. Add a new one.
- With sqlx-cli installed: `sqlx migrate add -r <snake_case_description> --source crates/api/migrations`.
  Without it, create `<version>_<description>.up.sql` and `.down.sql` in `crates/api/migrations/`,
  with the version from `date -u +%Y%m%d%H%M%S`. The version must be newer than every existing
  one; an older version would run out of order on databases that are already migrated.

## 2. Write up and down

- `up` must work on a table that already has rows: add columns as nullable or with a default.
  A `NOT NULL` column without a default needs a backfill before the constraint.
- `down` undoes exactly what `up` did, in reverse order. If that cannot happen without losing
  data (dropping a column that holds values), say so in a comment at the top of the down file
  and in the report.
- Follow the existing files: plain PostgreSQL, `IF NOT EXISTS` / `IF EXISTS` on create and drop,
  constraints declared with the table (like the `CHECK (role IN ...)` on `users`).
- If the change affects values that Rust maps (user roles, for example), change the mapping in
  the `infra` repository in the same change (`role_from_db`, `role_to_db`).

## 3. Prove it on a throwaway database

Run the bundled check from the repository root:

```bash
.claude/skills/add-migration/scripts/check_migration.sh [seed.sql]
```

It starts the Compose PostgreSQL and creates the scratch database `rewardio_migration_check`. It
migrates that database to the version before the newest one and, if you pass `seed.sql`, runs it
there, so the new migration meets existing rows. Then it applies the newest migration, reverts
it, checks that the schema matches the state before it, applies it again, and drops the scratch
database. It never touches the development database `rewardio`.

Write a small `seed.sql` (in the scratchpad, not the repo) whenever the migration alters a table
that has rows in real use, such as `users`.

The script needs Docker and sqlx-cli (`cargo install sqlx-cli --no-default-features --features rustls,postgres`).
If either is missing, do not guess the outcome: say in the report that the migration was not
run, and give the command so the user can run it.

## 4. Finish

- Code that reads or writes the changed tables: the PostgreSQL repository in `infra`, its
  in-memory twin in `infra/src/memory.rs` (the API tests use it), and
  `crates/infra/tests/postgres_tests.rs`, which runs against a database when
  `REWARDIO_TEST_DATABASE_URL` is set.
- `cargo build -p rewardio-api` (embeds the new files), then fmt, clippy and the workspace tests.
- Add the migration's name to the "Current migrations" list in `README.md`. What it changes
  and what its down file loses go in the feature's docs (for auth, `docs/back/auth/data.md`),
  not in the README.
- Report the schema change, whether the down file loses data, and the check's result.
