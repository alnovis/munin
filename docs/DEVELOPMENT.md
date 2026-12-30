# Development

How to check a change to Munin and get it into `main`. Releases are in
[RELEASING.md](RELEASING.md).

## Prerequisites

- Rust, stable toolchain (edition 2024).
- A C compiler: `rusqlite` builds SQLite from source.
- Make, Git, [cargo-deny](https://github.com/EmbarkStudios/cargo-deny)
  and gitleaks 8.30.1 for the full check. Use a full checkout for the
  history scan. Python 3 is needed only for the mutation experiment.

## Checks

From the repository root run `make check`. It stops on failure. CI
splits these checks across jobs so coverage and macOS can run in parallel.

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked
cargo test --locked -p xtask
cargo deny --locked check
cargo xtask secrets
```

`make lint test` runs the first three. `make check-local` adds the
development tool tests, which need gitleaks. Set `CARGO_NET_OFFLINE=true`
to use cached dependencies only. The full check refreshes advisories.
The secret scan covers regular working files known to Git and unignored
new files, the index and history reachable from HEAD. It skips symbolic
links. Run it in a trusted, stationary checkout. A shallow clone can
only check its local history.

A pull request needs all of them green, and the CodeQL job too. `cargo deny`
([cargo-deny](https://github.com/EmbarkStudios/cargo-deny)) covers what the
compiler cannot see: RustSec advisories, yanked and unmaintained crates,
licenses that do not fit MIT distribution, and crates from outside crates.io.
A duplicate version of a crate is a warning.

Coverage, with [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov)
and the `llvm-tools` component of rustup:

```bash
cargo llvm-cov --locked
```

It includes the tests that run the binary. There is no threshold; CI keeps
the LCOV report as the `coverage` artifact of the run.

A finding is fixed, not silenced. An exception is narrow -- one lint on one
item, one advisory or one license in `deny.toml` -- and carries its reason
next to it; a CodeQL alert is dismissed with the reason in its comment.

Tests never touch `~/.munin`: tests that run the binary give it its own
`HOME`, `MUNIN_DB` and working directory, and remove `MUNIN_*` from its
environment. A new test that runs the binary must do the same.

## Maintaining checks

- `cargo xtask signatures` updates [the signature index](context/signatures.md).
  Names are counted syntactically. Methods with the same name share
  counts. Macro bodies other than expression lists may be skipped.
- `cargo xtask metadata` validates [project metadata](METADATA.md).
  `cargo xtask boundaries` checks [ADR-0001](adr/0001-architecture.md).
- `make contracts` records JSON examples and MCP tool definitions from
  isolated processes. Inspect [CLI](../tests/contracts/cli.json) and
  [MCP](../tests/contracts/mcp.json) diffs against [release
  rules](RELEASING.md). Timestamps and scores are normalized. The tests
  compare examples, not every possible response. CI never updates them.
- `make eval` runs [retrieval evaluation](../eval/README.md).
- `python3 scripts/mutations.py` runs a clean control and seven faults
  in an isolated copy using cached crates. Each fault must fail the
  designated property test. A compilation failure is insufficient.
  Run this when changing the history and search invariants.

The root package is the default member for build, test and publication.
The unpublished xtask contains the tooling. Its tests check the
committed signature index as well as the metadata and boundary rules.

## Branches

- `main` is always releasable: every commit on it has passed CI.
- Work happens on short-lived branches named by intent (`feat/...`, `fix/...`,
  `docs/...`, `chore/...`) and reaches `main` through a pull request with green
  CI.
- There is no `develop` branch and no release branch. A release is a tag on
  `main`; a fix to a release is a new patch release from `main`.
- Each pull request that changes behaviour adds a line under `## [Unreleased]`
  in [CHANGELOG.md](../CHANGELOG.md).

## CI Workflows

| Workflow | Trigger | What it does |
|----------|---------|--------------|
| `build.yml` | push to `main`, pull request | Formatting, clippy, xtask and secret scanning on Linux; tests on Linux (with coverage) and macOS (Apple Silicon); SonarQube Cloud when the repository variable `SONAR_ENABLED` is `true` |
| `dependencies.yml` | push to `main`, pull request, weekly | cargo-deny |
| `codeql.yml` | push to `main`, pull request, weekly | CodeQL for the Rust code and for the workflows |
| `scorecard.yml` | push to `main`, branch protection change, weekly | OpenSSF Scorecard: how the repository itself is kept |
| `release.yml` | tag `v*.*.*` | Checks the tag against `Cargo.toml`, `server.json` and `CHANGELOG.md`, runs the checks, builds, smoke-tests and attests the archives, creates the GitHub release, publishes the crate to crates.io and `server.json` to the MCP Registry |

Actions are pinned to commit SHAs with the version in a comment; Dependabot
updates both monthly. SonarQube Cloud is skipped for pull requests from forks
and from Dependabot, which have no access to its token.

## Running Locally

```bash
cargo run -- --help
MUNIN_DB=/tmp/munin-dev.db cargo run -- add --kind note --summary "hello"
MUNIN_DB=/tmp/munin-dev.db cargo run -- search hello
```

Point `MUNIN_DB` at a scratch file while developing, so experiments stay out
of the memory you use for real work. Without it, a debug build uses
`~/.munin/dev.db`, not `~/.munin/munin.db`: code with a new migration never
opens the real database unless `MUNIN_DB` names it.

## README Cover

```bash
node scripts/cover.mjs
```

Draws the cover from `docs/images/logo.svg` (the lettering and the raven;
`docs/images/emblem.svg` is the raven alone) in two variants: `cover` (ink on parchment, for the light GitHub theme) and
`cover-dark` (parchment on ink, for the dark one). Each is written as
`docs/images/<name>.svg` and rendered to `<name>.png` at 2560x640 with
headless Chrome (`CHROME` overrides the path). The README picks one with a
`<picture>` element and `prefers-color-scheme`. Node and Chrome are needed
for this only, not for building Munin. Colours: parchment `#ece3cf`, ink
`#1d1a17`.
