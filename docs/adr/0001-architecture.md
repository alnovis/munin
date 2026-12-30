# ADR-0001 One local application with two adapters

## Context

The [specification](../SPEC.md) promises one binary and local storage.
CLI and MCP users share a database and expect identical validation.
The two interfaces have different presentation, limits and error formats.

## Decision

Keep the library and binary in one shipping package. The model owns
data types and field validation. Store owns SQL, transactions, scope and
ranking. CLI and MCP translate input and render results. The shared error
type can wrap a SQLite error. Development tools live in a separate,
unpublished package.

## Consequences

There is no service or network boundary between adapters and storage.
Splitting into crates would strengthen compile-time isolation at the cost
of additional public APIs. Revisit if a separate consumer needs an
independent library. Keep unsafe platform calls in the process module.
The SIGTERM integration test has its own narrow exception.

## Verification

Run `cargo xtask boundaries`. It checks direct dependency declarations
and syntax paths for storage, model, transport and SQLite references.
It cannot resolve re-exports, expand macros or prove absence of I/O.
Review transitive changes and new unsafe exceptions manually. The
`cli_contract` and `mcp_contract` tests exercise both adapters through
the binary. See [dependencies](../context/dependencies.md).
