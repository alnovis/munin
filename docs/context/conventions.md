# Code conventions

- Validate fields at the library boundary and return a typed error
  naming the field. Keep CLI exit codes and MCP errors in their adapters.
  Keep diagnostics off MCP stdout.
- Pass time into storage operations explicitly. Use fixed milliseconds
  in tests. Bind SQL values. Keep a state transition and its event in
  the same transaction.
- Test observable behavior through the library, binary or MCP session.
  Include unsuccessful operations and assert what remains in storage.
  Use named cases for edge conditions. For small finite domains,
  enumerate inputs and compare to an independent rule.
- Keep generated artifacts reproducible. Review each changed result
  against [release rules](../RELEASING.md) before updating the snapshot.
  See [development](../DEVELOPMENT.md) for commands.
- Tests use synthetic inputs and scratch directories. Never copy a real
  database, session transcript or trace into a fixture.
