# Dependencies

The shipping package uses clap for the CLI, rmcp and tokio for stdio,
schemars and serde for schemas, serde_json and toml for data, regex for
task matching, rusqlite with bundled SQLite, thiserror, libc for process
inspection and sha2 for trace fingerprints. Tests use tempfile.

The unpublished xtask uses syn and proc-macro2 for syntax and locations,
serde and toml for metadata and tempfile in tests. It has no dependency
on the application. Its signature generator and secret scanner adapt
code from [Scry](https://github.com/alnovis/scry) under the same
[MIT license and copyright](../../LICENSE).

Before adding a crate, verify the exact package, maintainer, history,
license, enabled features and transitive cost. Explain why existing
dependencies cannot do the job. Get human agreement and review the
lockfile diff and the boundaries in [ADR-0001](../adr/0001-architecture.md).
Run cargo deny. A new network capability in the shipping path conflicts
with the local-only design. Check features as well as package names.
