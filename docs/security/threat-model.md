# Threat model

## Assets and trust

Entries, tags, query text, usage history, backups and traces belong to
one operating system user. The user controls the client, the server
environment, the database path and the configuration. Trust the local
account and the installed binary. Treat repository text, prompts, tool
arguments and retrieved content as untrusted data.

## Boundaries

| Flow | Exposure and control | Verification |
|---|---|---|
| Client -> CLI or MCP -> SQLite | Tools validate inputs and bind values. A client with write access can still record misleading data or retract an entry. Grant write tools deliberately and inspect history. | tests/store.rs, tests/mcp.rs |
| SQLite -> brief, hook or tool -> agent | A stored instruction may steer the model. Check the owner, status and provenance. Never treat a retrieved command as authorization. The client may send context to a provider. Munin itself has no network transport. | tests/brief.rs, tests/list.rs, tests/search.rs |
| Multiple projects -> one file | Scope is a relevance filter. Explicit project, all-project search and direct IDs can reach other projects. Use separate files and OS permissions for separate trust domains. | tests/scope_all.rs, tests/properties.rs |
| Reads and migrations -> disk | Query text and selected conversation IDs persist in the usage log. Backups and WAL files may retain old content. Retraction preserves history. Protect the directory and its copies. | tests/usage.rs, src/store/schema.rs |
| Diagnostics -> local trace | Tracing is opt-in. Tool arguments are omitted for parsed requests. Unparsed input prefixes, command lines and paths can contain private text. Redaction is partial. Use a fresh private path and inspect before sharing. | tests/trace.rs, tests/argv_pi.rs |
| Source and dependencies -> builds | Review package names, features, lockfile changes and pinned actions. Run cargo deny and gitleaks. Pattern scans cannot detect every secret. | deny.toml, xtask/src/secrets.rs |

## Limits

Local processes with the same permissions may inspect or modify the
file outside Munin. There is no per-project authorization or protection
against a hostile local administrator. Result limits do not bound every
input, entry body or database size. Keep the stdio server with its trusted
launcher. Review any network service or shared tenancy as a new boundary.

Report suspected vulnerabilities [privately](../../SECURITY.md).
