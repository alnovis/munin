# Architecture

The CLI parses arguments and dispatches commands. The serve command
runs the MCP server over stdio. Both adapters build typed requests and
call the library in the same process. One server session shares a store
behind a mutex. Other processes can open the same SQLite file.

```text
CLI / hooks -> library requests -> Store -> SQLite + FTS5
MCP stdio   -> server           -> Store -> SQLite + FTS5
```

- [ADR-0001](../adr/0001-architecture.md) covers ownership of validation,
  transport, output and dependencies.
- [ADR-0002](../adr/0002-immutable-memory.md) covers state transitions
  and schema upgrades. Usage logging is best effort. A failed log write
  does not cancel a successful read.
- [ADR-0003](../adr/0003-search-and-ranking.md) covers visibility and
  ranking. CLI list is chronological. MCP list_memory returns an overview
  with durable kinds first, totals and a bounded page.

The agent runs outside this process. It decides when to use memory.
The protocol ships with the binary. Clients may also inject brief and
task context through hooks. See the [trust boundaries](../security/threat-model.md).
