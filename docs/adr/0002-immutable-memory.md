# ADR-0002 Preserve entries through replacement and migration

## Context

A durable decision can be wrong. Editing it in place would erase the
reason an earlier task used it. An old binary cannot safely interpret
a newer database.

## Decision

Keep entry content immutable. Only an active entry can be replaced
by the same owner or retracted with a reason. Write the event and state
change together. Append migrations in order. Take the write lock,
recheck the version and preserve a checked backup before upgrading a
nonempty schema. See [specification sections 3 and 7](../SPEC.md).

## Consequences

History and backup files grow and retain sensitive data. Restoring a
backup discards later writes unless preserved separately. There is no
in-place downgrade. A migration is a breaking release.

## Verification

`history_matches_operations` checks transition sequences and failed writes.
`database_enforces_immutability` checks SQLite guards. Schema tests cover
backup failures, concurrent opens and preservation of old data.
`released_migrations_are_unchanged` pins the SQL bytes in order. Append
a digest when releasing a new migration. Never regenerate old digests.
