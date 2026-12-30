# Module map

Paths are relative to the repository root.

| Change | Implementation | Start testing in |
|---|---|---|
| CLI, output, exit codes | src/main.rs, src/render.rs | tests/cli.rs, tests/scope_all.rs |
| Tool arguments, annotations, instructions | src/mcp.rs, src/protocol.rs | tests/mcp.rs |
| Configuration, project and task IDs | src/config.rs, src/project.rs, src/tasks.rs | tests/config.rs, module tests |
| Session and prompt hooks | src/hook.rs, integrations/ | tests/brief.rs, tests/list.rs, module tests |
| Process identification and tracing | src/process.rs, src/trace.rs | tests/argv_pi.rs, tests/trace.rs |
| Types, normalization, errors and time | src/model.rs, src/error.rs, src/time.rs | tests/store.rs, module tests |
| Transactions, owners, migration and backup | src/store/mod.rs, src/store/schema.rs | tests/store.rs, schema module tests |
| FTS, lists, scopes and brief | src/store/search.rs | tests/search.rs, tests/list.rs, tests/brief.rs, tests/eval.rs |
| Usage, statistics and maintenance | src/store/usage.rs, src/store/stat.rs, src/store/review.rs | tests/usage.rs, tests/stat.rs, tests/review.rs |
| Development tools | xtask/src/, scripts/mutations.py | xtask unit tests, tests/properties.rs |

Client extensions need separate live verification. A passing Rust suite
does not exercise the host application's hook lifecycle.
