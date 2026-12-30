# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html),
with the rules for what counts as breaking in [docs/RELEASING.md](docs/RELEASING.md).

## [Unreleased]

### Added
- A project context index and decision records for contributors and agents.
  `make check` verifies metadata, boundaries, generated signatures, CLI and
  MCP contracts, retrieval results, dependencies and secrets.

### Fixed
- MCP integration tests no longer append to the caller's `MUNIN_TRACE` file.

## [0.7.1] - 2026-12-04

### Added
- A pi extension, `integrations/pi/munin.ts`: puts Munin's instructions
  into pi's system prompt from the installed binary, adds the brief to the
  first prompt and entries for task numbers to every prompt. It replaces
  the copy of `munin protocol` in `~/.pi/agent/AGENTS.md`, which went stale
  on every upgrade
- An OpenCode 2 plugin, `integrations/opencode/munin.ts`: adds the brief to
  a session's instructions on its first prompt and entries for task
  numbers on every prompt
- `docs/CONNECTING.md` covers Zed: its agent drops server instructions, so
  they go into `~/.config/zed/AGENTS.md`; it has no hooks for the brief or
  task entries

### Changed
- The `query` description of `search_memory` says that words match as
  written, without stemming, so agents search in the language and word
  forms of the entries
- `munin stat` counts per client how often the agent looked into memory:
  `list_memory` and `get_entry` over MCP count like `search_memory`, so an
  agent that lists memory as the instructions ask is no longer shown as not
  searching. The line is now `looked since ...`
- `munin stat` lists Codex and OpenCode with 0 conversations when they ran
  Munin but no conversation looked, instead of leaving them out as if they
  were not connected

## [0.7.0] - 2026-12-03

### Added
- `append_memory` with `supersedes` answers with `inherited`, the fields
  taken from the replaced entry, and `munin add --supersedes` prints them,
  so a summary kept next to a new body is visible

### Changed
- A replacement that is a `fact` needs its own `summary`: the summary
  states the fact, so a re-check states it again instead of keeping the
  old value. `append_memory` and `munin add` reject it without one. This
  makes a parameter required in a case that worked before, so it is a
  breaking change

## [0.6.0] - 2026-12-03

### Added
- `get_entry` takes `ids` (1 to 15) to read several entries in one call,
  and `munin show` takes several ids
- A replacement takes what it leaves out from the replaced entry:
  `append_memory` with `supersedes` (and `munin add --supersedes`) needs
  only the fields that change, so `kind` and `summary` are required only
  without `supersedes`
- `MUNIN_TRACE` records the answer to `server/discover`: the protocol
  versions offered and the length of the instructions, not their text

### Changed
- `append_memory` and `retract_memory`, and `munin add` and `munin retract`
  with `--json`, answer without `body`, `superseded_by` and `events`: the
  caller already has the body, and the echo cost context on every write.
  `get_entry` and `munin show` still return the full entry. This removes
  fields from a result, so it is a breaking change

## [0.5.0] - 2026-12-03

### Added
- Kind `fact`: how a system, data or a tool behaves as observed -- limits,
  quirks, versions in use, measured numbers. It does not fade with age;
  instead `munin review` lists facts not confirmed for 90 days, and
  `munin stat` counts them. A fact is confirmed by recording the result of
  a new check with `--supersedes`
- The instructions for agents ask to keep versions, addresses, measured
  numbers and library quirks out of `decision` and `architecture` entries
  and to record each as a `fact`, to say where and when a measurement was
  taken, and to record a repeated check as a replacement of the old entry

### Changed
- `architecture` is again described as how the system is built: the 0.4.4
  wording that added how systems behave and measured limits mixed facts
  into `architecture`, where nothing shows them going stale
- `munin review` advises recording a fading entry that still holds again
  as `decision` for a choice or as `fact` for how something behaves
- `list_memory` and `munin hook prompt` list facts after decisions,
  architecture and howtos and before bugfixes and notes, so a run of facts
  does not push decisions out of a limit

### Migration
- Schema 5 rebuilds the `entries` table to allow kind `fact`; ids, links,
  tags, events and the usage log are kept. Once 0.5 opens the database, 0.4
  releases refuse it. Munin saves a copy of the schema 4 database next to it
  first (`munin.db.schema-4-<time>.bak`); to go back to 0.4, see
  docs/USAGE.md#backups

## [0.4.4] - 2026-12-03

### Added
- `list_memory` takes `tags` and `munin list` takes `--tag` (repeated):
  only entries that carry every tag given are listed, such as every entry
  of one task

### Changed
- `munin hook prompt` prints the tags of each entry and, when a task number
  has more than five entries, a line saying how many more and how to list
  them
- `munin hook prompt` takes the entries tagged with the task number instead
  of searching for it as text: active entries only, decisions, architecture
  and howtos first, so superseded entries, other tasks that mention the
  number and a long series of notes no longer take the five places
- The instructions for agents describe `architecture` as how a system is
  built or behaves, ask for a kind that does not fade for facts that will
  still matter later, and look a task number up with `list_memory` and its
  tag first
- `munin review` advises recording a fading entry that still holds again as
  `decision` or `architecture`, not only `decision`

## [0.4.3] - 2026-12-03

### Added
- `munin stat` shows how many active entries were read with `get` at
  least once in the last 8 weeks, out of all active entries in scope
- `munin stat` shows how many entries were recorded today and in the last
  7 days

### Changed
- `munin stat` counts entries per 7 days ending today instead of per
  calendar week starting Monday, so the current period is never a partial
  week and every bar covers 7 days; the usage log covers the same 8
  periods
- `munin stat` reads more easily: the date range moves to its own `span`
  line with the number of days; the fading line names the half-life;
  shares of sessions that searched and of searches that found nothing are
  given as percentages; each usage line names its own window; sessions
  closed by the idle rule read `with no end recorded, idle 30+ min`
  instead of `aborted`, since such a session may still be running; the
  chart starts at the period of the first entry; past 10 owners the rest
  share one line; `most read` lines are cut to 80 characters

### Fixed
- `pin-project-lite` 0.2.19 replaces 0.2.18, which was yanked from crates.io

## [0.4.2] - 2026-12-02

### Added
- Release archives come with signed build provenance, the `.intoto.jsonl`
  file next to each; `gh attestation verify <archive> --repo alnovis/munin`
  checks that an archive was built by this repository

### Fixed
- `sha2` 0.11.3 replaces 0.11.2, which was yanked from crates.io

## [0.4.1] - 2026-12-01

### Fixed
- `munin stat` agrees nouns with their numbers: `1 of 1 session`,
  `read 1 time`, `1 conversation with a search`, `1 active entry without
  tags`, `1 bugfix and note entry of 97 is older than one half-life`

## [0.4.0] - 2026-12-01

### Added
- `MUNIN_TRACE=<file>` makes `munin serve` write one JSON line per message
  to and from the client -- method, protocol version, client and tool name,
  the names of `_meta` and `initialize` keys, never tool arguments -- and,
  at start, its working directory, the names of its environment variables
  and the processes that started it, with values in their command lines
  that may be secrets redacted. The `sessionId` and `threadId` that Codex
  sends in `_meta` are written as short hashes salted per trace file, so
  conversations can be told apart within one file without their ids. For
  finding out why a client does not connect; the file is readable by its
  owner only

### Changed
- Text output names entries `m#387` instead of `#387`: `show`, `search`,
  `list`, `stat`, `review`, `add`, `retract` and the session brief. A
  task-number rule for GitHub issues (`#6`, built in and in the example in
  docs/USAGE.md) took `#387` for issue 387 when such text came back in a
  prompt.
  `show`, `retract` and `--supersedes` accept `387`, `#387` and `m#387`;
  the agent protocol and the skill tell agents to write `m#387`. JSON output
  keeps the plain number, and entry bodies written earlier keep their
  `#387` as is
- `munin stat` shows how often the agent searched per client, naming what
  one unit is for each: a run of Claude Code, a conversation of pi, any
  other client's server process; for Codex and OpenCode, which start no
  server for a conversation that never calls Munin, only the number of
  conversations that searched. Sessions count once ended or idle for 30
  minutes, probes such as `claude mcp list` do not, and only searches over
  MCP count. The figures start at the upgrade (`since <date>`)
- The usage log writes a session when `munin serve` starts, not on
  `initialize`, which Claude Code no longer sends: 0.3 logged no Claude Code
  sessions. A session records the client process that launched it, its
  first tool call and its end; a read records the conversation id Codex and
  OpenCode send
- A debug build (`cargo build` without `--release`) uses `~/.munin/dev.db`
  when `MUNIN_DB` is not set, so code under development never migrates the
  real database by accident. Release builds still use `~/.munin/munin.db`

### Migration
- Schema 4 adds columns to the usage log and a table with the migration
  time; entries and logged reads are kept. Once 0.4 opens the database, 0.3
  releases refuse it. Munin saves a copy of the schema 3 database next to it
  first (`munin.db.schema-3-<time>.bak`); to go back to 0.3, see
  docs/USAGE.md#backups

## [0.3.0] - 2026-12-01

### Added
- Usage log: searches, reads of one entry, lists and briefs, over MCP and
  the command line, are logged into the same database -- the session and
  client, the query text and the entries a search returned. Nothing leaves
  the machine, and the log never changes what a tool returns
- `munin stat` shows the usage log for the last 8 weeks: sessions by client
  and how many searched, searches that found nothing, the most read entries
- `munin review` lists searches that found nothing, most frequent first, and
  unused entries that nothing returned or read in two half-lives (60 days by
  default); the latter appear once the log is that old

### Migration
- Schema 3 adds the usage log tables; entries are not touched. Once 0.3
  opens the database, 0.2 releases refuse it. Munin saves a copy of the
  schema 2 database next to it first (`munin.db.schema-2-<time>.bak`); to go
  back, see docs/USAGE.md#backups

## [0.2.8] - 2026-11-30

### Added
- Before migrating a database to a newer schema, Munin saves a copy next to
  it (`munin.db.schema-<N>-<time>.bak`), checks it and prints where it is;
  if the copy cannot be made, nothing is migrated. Going back to an older
  release no longer needs a backup made by hand. No release has migrated
  since 0.2.0, so the first copy comes with the next schema change

### Fixed
- Two processes opening a database that did not exist yet at the same time
  (an agent's MCP server and its session start hook on a new machine) could
  fail with "database is locked"
- Migrations run in one transaction under the write lock: a failure leaves
  the database in its old schema, and processes that open an old database
  at once migrate it once

## [0.2.7] - 2026-11-30

### Added
- `munin stat`: what memory holds and how it grows -- entries by status and
  kind, fading `bugfix` and `note` entries, entries recorded in each of the
  last 8 weeks, tag use, and a line per owner in a group or `--scope all`
- `munin review`: what needs a human look -- possible duplicates with the
  command that retracts one, fading entries, similar tags (`relay` and
  `relays`), single-use tags and entries without tags. Both commands are
  CLI only and print text only; `--json` is refused
- Listed in the MCP Registry as `io.github.alnovis/munin`; each release
  publishes the new version there after crates.io

## [0.2.6] - 2026-11-30

### Added
- MCP tools declare annotations (`readOnlyHint`, `destructiveHint`,
  `idempotentHint`, `openWorldHint`), so hosts can tell the five read-only
  tools from `append_memory` and `retract_memory` when deciding whether to
  ask for confirmation

## [0.2.5] - 2026-11-28

### Added
- Published on crates.io as `munin-mcp` (the name `munin` was taken):
  `cargo install --locked munin-mcp` installs the `munin` binary
- MCP tool `list_memory`: what memory holds for a project without a search
  query, for an agent that has to load a project before it knows what to
  search for. Decisions, architecture and how-tos come first, then bug fixes
  and notes, so a limit (default 50, at most 200) cuts fading entries first;
  `total` shows how many matched. The agent protocol tells agents to call it
  when asked what memory holds; the CLI skill points to `munin list`
- docs/CONNECTING.md: setting up Claude Code, Codex, Cursor, OpenCode and pi
  -- connection, permissions, where Munin's instructions go, which hooks
  work -- moved out of docs/INSTALL.md and extended to the agents that had
  only a config snippet; pi now through its built-in MCP or the CLI skill

## [0.2.3] - 2026-11-27

### Fixed
- A running MCP server whose database a newer munin has migrated since it
  started refuses every tool call with a message to reconnect the server in
  the agent (for example `/mcp` in Claude Code) or restart the session; it
  used to keep serving and fail on entries of a kind it did not know

## [0.2.2] - 2026-11-27

### Fixed
- `--project all` (and `project: "all"` in MCP tools) is refused with a
  pointer to `--scope all`; it used to search a project named `all` and
  return nothing, which read as an empty database

## [0.2.1] - 2026-11-27

### Changed
- The agent protocol and the CLI skill say when to use a `howto`: search for
  one before a routine job done in steps (release, deploy, a migration), and
  record steps the user had to explain or that took several tries

## [0.2.0] - 2026-11-27

### Added
- Entry kind `howto`: steps to do something again -- commands in order,
  `<placeholders>` for what changes each time. Like `decision` and
  `architecture`, it never fades. Accepted by `munin add --kind`,
  `munin list --kind` and `append_memory`

### Migration
- Schema 2 rebuilds the `entries` table to allow the new kind; ids, links,
  tags and events are kept. Once 0.2 opens the database, 0.1 releases refuse
  it: back up `~/.munin/munin.db` before upgrading if a downgrade may be
  needed (see docs/USAGE.md#backups)

## [0.1.2] - 2026-11-27

### Added
- `munin hook stop` and `munin hook pre-compact` for Claude Code hooks: after
  a turn that edited files and recorded nothing, the agent is asked once to
  record what it found; before compaction, the summary keeps a list of
  findings not yet in Munin
- docs/INSTALL.md: load Munin's tools at session start with `alwaysLoad`,
  since deferred MCP tools were rarely used
- Tasks: work with a task number (`PROJ-123`, `gh-6`) is recorded under it --
  number in the summary and as a tag, body as Summary / Root cause /
  Implementation -- in the protocol, the CLI skill and docs/USAGE.md
- `munin hook prompt` for a UserPromptSubmit hook: a prompt that mentions a
  task number gets that task's entries, history included, as context;
  tracker keys are looked up in all projects, GitHub numbers in the current one
- Config file `~/.munin/config.toml` (or `$MUNIN_CONFIG`), optional: task
  number formats as `[[task]]` rules (regex `pattern`, `tag` template, `scope`
  all or project), replacing the built-in tracker-key and GitHub formats;
  `munin config` shows the formats in effect, and `munin brief` lists
  configured ones for the agent

### Changed
- `munin brief` also says that findings are recorded with `append_memory`,
  including when the project has no entries yet
- The agent protocol grew a TASKS section; it is still under Claude Code's
  4096-character cap for server instructions, which a test now checks

### Fixed
- `list`, `search` and `tags` with `--scope all` (and the MCP tools
  `search_memory` and `get_active_tags` with `scope: all`) no longer fail in
  a directory that names no project, such as `/`: that scope does not depend
  on the current project, so it is no longer resolved

## [0.1.1] - 2026-11-27

### Added
- `munin list`: every entry in scope, newest first, without a search query;
  filters `--scope`, `--group`, `--kind`, `--inactive`, `--limit`

## [0.1.0] - 2026-11-27

### Added
- Memory store in one SQLite file (`~/.munin/munin.db`, or `$MUNIN_DB`):
  entries of kind `decision`, `architecture`, `bugfix` and `note`, owned by a
  project or by a group of projects
- Nothing is overwritten: an entry is replaced by a new one that supersedes it,
  or retracted with a reason; triggers in the database refuse edits and deletes
- Full-text search ranked by BM25 times age decay (30-day half-life for
  `bugfix` and `note`, none for `decision` and `architecture`), applied to every
  match before the limit
- Search scopes `project`, `group` and `all`; a project in a group searches the
  whole group by default
- Tag listing by recent use, so agents reuse tags instead of inventing synonyms
- CLI: `search`, `show`, `add`, `retract`, `tags`, `group`, `protocol`, with
  text or `--json` output
- MCP server over stdio (`munin serve`) with `search_memory`, `get_entry`,
  `append_memory`, `retract_memory`, `get_active_tags` and `list_groups`; the
  agent protocol is sent as the server's `instructions`
- Release archives for `aarch64-apple-darwin` and `x86_64-unknown-linux-musl`
- `munin brief`: what memory holds for the current project (counts by kind,
  tags in use, newest decisions), worded as context for a SessionStart hook
- `skills/munin/SKILL.md` for agents without MCP, such as pi: the same
  protocol, written as munin CLI commands
