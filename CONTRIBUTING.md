# Contributing to Munin

Start with the [context index](docs/context/index.md) and
[development guide](docs/DEVELOPMENT.md). Use one short-lived branch per
change. State the problem, acceptance criteria, exclusions and the issue
when there is one. Keep unrelated changes separate.

- Use Conventional Commits. Pick `feat`, `fix`, `docs`, `test`, `refactor`,
  `ci` or `chore`, an optional scope and a short imperative description.
  Explain the reason in the body. Mark breaking changes with `!` and
  explain the [upgrade path](docs/RELEASING.md).
- Update the specification, context, decision records and changelog where
  the change affects them. Follow the [metadata format](docs/METADATA.md).
- Exercise the failure and the successful path. Run `make check`. Include
  evidence for each acceptance criterion, compatibility impact and any
  checks skipped in the PR. Include eval results for changes to retrieval.
- AI-assisted work follows the same review process. Be able to explain
  every line. Include useful reproduction steps without private prompts,
  transcripts or credentials. Request human review before merging.
- Follow the [repository conventions](AGENTS.md). Keep third-party
  license notices with reused code. Report vulnerabilities through
  [private disclosure](SECURITY.md).
