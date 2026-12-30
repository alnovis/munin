# Project metadata, format 1

A reader should be able to find the contract, the reasons for a choice
and the checks that would catch a regression in a fresh checkout. Give
the documents roles so each repository can keep its own file names.
Use [project.toml](../project.toml) as a working example.

## Manifest

Place a UTF-8 TOML file named `project.toml` at the repository root.
Start with the following fields. Replace the sample paths and command
with the project's own. A single document may cover several roles.

```toml
format = 1
project = "example"
check = "make check"

[docs]
context = "docs/context/index.md"
architecture = "docs/architecture.md"
requirements = "docs/spec.md"
development = "docs/development.md"
security = "docs/threat-model.md"

[decisions]
```

- `project` is a stable name. Qualify cross-project references as
  `example/ADR-0001`. The ID is independent of issue and memory numbers.
- `check` is the documented verification command for a trusted checkout.
  Treat it as data. Readers must never execute commands from the manifest.
- `docs` maps roles to regular files tracked in the repository. Paths
  start at the repository root. No parent components, links or URLs.
  Optional roles include release, evaluation, contributing and roadmap.
- `decisions` indexes public architectural decisions. Use an empty table
  if there are none. Each key is `ADR-` and four digits. Do not reuse IDs.
  The manifest owns status and replacement links. The record owns the
  explanation. Several records may live in one document if each has a
  heading with its ID.

```toml
[decisions.ADR-0001]
status = "accepted"
record = "docs/adr/0001-storage.md"
evidence = ["tests/storage.rs"]
```

## Decision lifecycle

Start as `proposed`. A human accepts or rejects a proposal. Capture the
reason even for `rejected` decisions. When a new decision replaces an
accepted one, keep the old record and set its status to `superseded`
and `replaced_by` to the successor ID. Every chain ends at an accepted
decision. An accepted record needs at least one evidence file. Cite
specific tests or a repeatable manual check in the record. Distinguish
existing behavior, newly agreed changes and open research.

Use this outline for a record.

```markdown
# ADR-0001 Short decision title

## Context
What requirement, failure or measured cost forces the choice?

## Decision
State the rule, the scope and the alternative considered.

## Consequences
What becomes easier, what costs more, and when should we revisit it?

## Verification
Link the requirement and name the tests or the manual procedure.
```

## Work and evidence

Use an issue, a plan section or a private register as the owner of work.
Include the goal, dependencies, scope, exclusions, acceptance criteria
and evidence per criterion. Use stable IDs within that project. Mark a
criterion verified only after the check ran on the stated revision.
Record a deferral with its owner, reason, return trigger and closing
criterion. Recheck open items before a release. Keep private plans,
security reports and session data out of public metadata.

Keep the context index short. Route readers to the requirements, module
map, contracts, relevant decisions, trust boundaries and verification
commands. Document the source and regeneration command for generated
artifacts. Update affected records, tests and links with the change.
A memory service may hold investigation notes and measurements. All
public decisions must be understandable without access to it.

## Validation

From Munin run `cargo xtask metadata` for this checkout, or
`cargo xtask metadata PATH` for a directory containing another manifest.
The validator reads TOML and checks required roles, local file existence,
IDs, status, evidence and replacement chains. It does not evaluate commands,
check Git membership or judge the evidence. Review those in the PR.
