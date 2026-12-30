# Project context

Start with the row for the change. [Project metadata](../../project.toml)
indexes the decisions and their evidence using [format 1](../METADATA.md).

| Question | Read |
|---|---|
| What behavior is promised? | [Specification](../SPEC.md) and [release compatibility](../RELEASING.md) |
| What calls what? | [Architecture](architecture.md), [modules](modules.md), [signatures](signatures.md) |
| What rules apply to code and dependencies? | [Conventions](conventions.md), [dependencies](dependencies.md) |
| What does a client see? | [Connecting](../CONNECTING.md), [MCP](../../tests/contracts/mcp.json), [CLI](../../tests/contracts/cli.json) |
| What can cross a trust boundary? | [Threat model](../security/threat-model.md) |
| How do I verify a change? | [Development](../DEVELOPMENT.md), [retrieval evaluation](../../eval/README.md) |
| How do I contribute? | [Contributing](../../CONTRIBUTING.md), [agent instructions](../../AGENTS.md) |

Use the generated signatures for navigation. Follow the actual callers
before editing. Keep the affected rows and their targets current in the
same change.
