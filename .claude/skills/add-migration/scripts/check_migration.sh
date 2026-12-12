#!/usr/bin/env bash
# Proves that the newest migration in crates/api/migrations applies on top of the previous
# schema, reverts to exactly that schema, and applies again. It uses a scratch database in the
# Compose PostgreSQL and drops it afterwards; the development database is never touched.
#
# Usage: check_migration.sh [seed.sql]
#   seed.sql  optional SQL run after the previous migrations, so the new one meets existing rows.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

MIGRATIONS=crates/api/migrations
SCRATCH_DB=rewardio_migration_check
URL="postgres://rewardio:rewardio@localhost:5432/$SCRATCH_DB"
SEED="${1:-}"

fail() { echo "check_migration: $*" >&2; exit 1; }

command -v docker >/dev/null ||
    fail "docker is not on PATH (Docker Desktop puts it in ~/.docker/bin; add that to PATH)"
command -v sqlx >/dev/null ||
    fail "sqlx-cli is missing: cargo install sqlx-cli --no-default-features --features rustls,postgres"
[ -z "$SEED" ] || [ -f "$SEED" ] || fail "seed file not found: $SEED"

for up in "$MIGRATIONS"/*.up.sql; do
    [ -f "${up%.up.sql}.down.sql" ] || fail "missing down file for $(basename "$up")"
done

versions=$(find "$MIGRATIONS" -name '*.up.sql' -exec basename {} \; | cut -d_ -f1 | sort -n)
newest=$(echo "$versions" | tail -n 1)
previous=$(echo "$versions" | tail -n 2 | head -n 1)

# Notices such as "database does not exist, skipping" are noise here; errors still show.
admin_psql() {
    docker compose exec -T -e PGOPTIONS=--client-min-messages=warning postgres \
        psql -v ON_ERROR_STOP=1 -U rewardio -d rewardio "$@"
}
# `\restrict` lines carry a random key in recent pg_dump versions, so they are left out.
schema() {
    docker compose exec -T postgres pg_dump -U rewardio --schema-only --no-owner "$SCRATCH_DB" |
        grep -v -E '^\\(un)?restrict '
}
migrate() {
    echo "+ sqlx migrate $*"
    sqlx migrate "$@" --source "$MIGRATIONS" --database-url "$URL"
}

docker compose up -d postgres
for _ in $(seq 1 30); do
    admin_psql -c 'SELECT 1' >/dev/null 2>&1 && break
    sleep 1
done
admin_psql -c 'SELECT 1' >/dev/null || fail "PostgreSQL did not become ready"

admin_psql -c "DROP DATABASE IF EXISTS $SCRATCH_DB" -c "CREATE DATABASE $SCRATCH_DB" >/dev/null
trap 'admin_psql -c "DROP DATABASE IF EXISTS $SCRATCH_DB" >/dev/null' EXIT

if [ "$previous" != "$newest" ]; then
    migrate run --target-version "$previous"
fi
if [ -n "$SEED" ]; then
    echo "+ seed $SEED"
    docker compose exec -T postgres psql -v ON_ERROR_STOP=1 -U rewardio -d "$SCRATCH_DB" <"$SEED"
fi
before=$(schema)

migrate run
migrate info
migrate revert
after_revert=$(schema)
if [ "$before" != "$after_revert" ]; then
    diff <(echo "$before") <(echo "$after_revert") || true
    fail "the down file of $newest does not restore the previous schema (diff above)"
fi
migrate run
migrate info

echo "check_migration: OK, $newest applies, reverts to the schema of $previous and applies again"
