# Munin -- specification v0.1 (draft)

Local, single-binary memory for AI coding agents. An agent searches it before
unfamiliar work and records what it learned after. Exposed as an MCP server
over stdio, plus a CLI for humans.

Named after Muninn, the raven of memory who flies out every day and brings
back what Odin needs.

## 1. Starting point

Munin is a Rust reimplementation of the ideas in
[larchanka/memo-mcp](https://github.com/larchanka/memo-mcp) (TypeScript, MIT,
v0.1.2). From it, Munin keeps:

- one SQLite file, WAL mode, FTS5 with BM25 ranking;
- two-stage retrieval: compact cards first, the full body by id on request;
- typed entries with time decay: `bugfix` and `note` fade, `decision` and
  `architecture` do not;
- a shared tag vocabulary that agents read before writing.

What Munin changes, and why:

| memo-mcp | Munin | Reason |
|---|---|---|
| Entries can never change | Entries can be superseded or retracted | A wrong `decision` never decays and keeps winning searches |
| No links between entries | `supersedes` field, chain visible on both ends | Knowledge evolves; the old entry must point to the new one |
| Project only by convention in the summary | `project` column, search scoped to it by default | Entries from other projects are noise |
| Decay applied after a top-30 cut by raw BM25 | Decay applied over all matches | An old immune `decision` can fall outside the cut |
| Invalid input silently coerced to `note` | Invalid input rejected with a clear error | A silent `note` decays away a `decision` the agent meant to keep |
| `npx -y` fetches latest on every start | One pinned binary | No unreviewed code runs on start |
| MCP only | MCP + CLI | Humans inspect and fix memory without `sqlite3` |

## 2. Goals and non-goals

Goals:

- Any MCP client (Claude Code, Codex, Cursor, OpenCode, ...) can read and
  write the same memory on one machine.
- Every change to memory is preserved: nothing is overwritten or deleted.
- A search returns few, relevant, current entries.

Non-goals for v1:

- Embeddings or vector search.
- Sync between machines or users; network access of any kind.
- Telemetry.
- A web UI.
- Import of other memory formats (memo-mcp, Claude Code memory files).

## 3. Data model

Entry:

| Field | Type | Notes |
|---|---|---|
| `id` | integer | Assigned on insert, never reused |
| `project` | text, nullable | Normalized like a tag; `all` is reserved for the scope |
| `group` | text, nullable | Name of an existing group |
| `kind` | enum | `decision`, `architecture`, `bugfix`, `note`, `howto`, `fact` |
| `summary` | text | One line, at most 200 characters |
| `body` | text | Markdown, may be empty |
| `tags` | set of text | 0-6 items, `[a-z0-9-_/@]`, lower case |
| `created_at` | integer | Unix milliseconds, UTC |
| `supersedes` | integer, nullable | Id of the entry this one replaces |
| `status` | enum | `active`, `superseded`, `retracted` |

Rules:

- Exactly one of `project` and `group` is set: the entry's owner. An entry
  owned by a group records a decision that spans its projects.
- `summary`, `body`, `kind`, `tags`, `project`, `group` and `supersedes` are
  immutable after insert.
- `status` is the only mutable field and only moves forward:
  `active -> superseded` (when a newer entry supersedes it) or
  `active -> retracted` (explicit retract with a reason).
- An entry may be superseded once. Superseding an entry that is not `active`
  is an error.
- `supersedes` must point to an entry with the same owner.

Group: a named set of projects that are worked on together, for example the
services of one microservice system. A project may belong to several groups.
Groups are defined by humans through the CLI (section 6); agents only read
them. Stored in a `groups` table (name) and a `group_members` table (group,
project). Membership in any group makes `group` the default search scope for
that project (section 4). A group that still owns entries cannot be deleted.
- Every status change is written to an `events` table: entry id, event,
  reason, timestamp. History is reconstructed from it.

### 3.1 Usage log

Munin records which entries are read, so `munin stat` and `munin review`
(section 6.2) can tell which entries are actually used and what agents
searched for without finding anything. The log stays in the same local
file; nothing leaves the machine.

- `sessions`: one row per `munin serve` process, written when the process
  starts: id, start time, and the project resolved from the server's
  working directory (null when it does not resolve). Then:
  - `launcher`: the nearest ancestor process recognised as a client by the
    base name of its first argument (`claude` -> `claude-code`, `codex`,
    `opencode`, `pi`), null when none is; `launcher_pid` and
    `launcher_started_at` (Unix seconds) are those of that ancestor, or of
    the direct parent when none is recognised. Command lines are never
    stored.
  - `client`: the name the client reports over the protocol, from
    `clientInfo` in `initialize` or from
    `io.modelcontextprotocol/clientInfo` in the `_meta` of a request,
    whichever comes first; null until then.
  - `first_call_at`: when the first `tools/call` arrived, whether it
    succeeded or not; `tools/list` and other requests do not count.
  - `ended_at`: when the process ended on end of input or on SIGTERM,
    SIGHUP or SIGINT; null when it was killed or crashed.

  A session is the lifetime of one server process, and what that covers
  depends on the client:
  - Claude Code: one run of `claude`; `/clear` keeps the process.
  - pi with its built-in MCP support: one conversation; `/new` starts a new
    process. With `pi-mcp-adapter` and its default lazy lifecycle, Munin
    starts at the first tool call, so every session has one and pi's share
    is 100% by construction, and stops after 10 minutes idle, so one
    conversation is cut into several sessions. `"lifecycle": "eager"`
    starts it with the session (see docs/CONNECTING.md).
  - Codex: one conversation (thread), started by its first tool call, under
    the Codex app-server rather than the `codex` command. A conversation
    that never calls Munin has no session.
  - OpenCode: every conversation the background service runs, until the
    service stops; the service starts it, not the `opencode` command.
- `reads`: one row per read: id, session (null outside `munin serve`),
  source (`mcp` or `cli`), what was read (`search`, `get`, `list`, `brief`),
  the query text for `search`, the current project, the number of results,
  the time, and the conversation id the client sent in the `_meta` of the
  request under a known key (`ai.opencode/sessionID` from OpenCode,
  `threadId` from Codex), null otherwise. The task lookup of the prompt
  hook is a `cli` list.
- `read_hits`: for `search`, every returned entry with its rank (1 first);
  for `get`, the one entry read. `list` and `brief` record no hits: being
  shown in an overview is not a sign that an entry was used.

A fourth table, `schema_migrations`, holds the version and time of each
migration from schema 4 on; `munin stat` starts its per-client figures at
the migration to schema 4.

`munin tags`, `munin stat` and `munin review` are not logged. Like `events`,
`reads` and `read_hits` are append-only and refuse updates and deletes.
`sessions` refuses deletes, and updates other than setting `client`,
`first_call_at` or `ended_at` once, from null. `schema_migrations` is
append-only too. Nothing prunes these tables. A search writes one row and up to 15 hits, so 100 searches a
day add about 10 MB a year; the database size is shown by `munin stat`.

Logging never changes a result: ranking does not use the log, and every tool
returns what it would return without it. A read whose log write fails (a
busy or read-only database) still returns its result; the read is just not
logged.

## 4. Search and ranking

- Query: free text. Unquoted words are OR-ed; quoted phrases match as
  phrases. Characters `-_/@` are part of a token, so `@scope/pkg` and
  `supersedes-51` match as one token. `.` is not, so a word at the end of a
  sentence still matches; `client.rs` matches as the phrase `client rs`.
- Scope, set by `scope`:
  - `project`: entries owned by the current project only;
  - `group`: entries owned by the current project, by every project that
    shares a group with it, and by those groups themselves; with
    `group: <name>`, that one group and its projects only;
  - `all`: every entry in the database.

  Default: `group` when the current project belongs to at least one group,
  `project` otherwise.

  Cards always carry their owner, so hits from different services stay
  distinguishable. Ranking does not favour the current project in wider
  scopes.
- Status: only `active` entries by default; `include_inactive: true` returns
  superseded and retracted entries too, marked as such.
- Score: `bm25_relevance x decay`, where decay is 1 for `decision`,
  `architecture`, `howto` and `fact`, and `0.5 ^ (age_days / half_life)` for `bugfix` and `note`
  (half-life 30 days, configurable). `deep_history: true` sets decay to 1 for
  all kinds.
- Ranking is computed over all matches before the limit is applied.
- Limit: default 5, maximum 15.

Card returned per hit: `id`, `owner` (`{"project": ...}` or
`{"group": ...}`), `kind`, `summary`, `tags`, `age_days`, `score`, `status`
and `superseded_by` (`null` unless superseded).

## 5. MCP tools

| Tool | Input | Result |
|---|---|---|
| `search_memory` | `query`, `scope?`, `group?`, `project?`, `include_inactive?`, `deep_history?`, `limit?` | Cards |
| `list_memory` | `scope?`, `group?`, `project?`, `kind?`, `tags?`, `include_inactive?`, `limit?` | `total`, `returned` and the entries in scope, durable kinds first |
| `list_groups` | `project?` | Groups the project belongs to, with their members |
| `get_entry` | `id`, or `ids` (1 to 15) | Full entry plus `supersedes`, `superseded_by`, `events`; with `ids`, a list in the order given |
| `append_memory` | `kind?`, `summary?`, `body?`, `tags?`, `supersedes?`, `project?` or `group?` | The new entry without `body`, `superseded_by` and `events`; `inherited` lists the fields taken from the replaced entry |
| `retract_memory` | `id`, `reason` | The retracted entry without `body`, `superseded_by` and `events` |
| `get_active_tags` | `project?`, `scope?`, `group?`, `limit?` | Tags of active entries in scope: uses in the last 60 days, then total uses (default 40, max 200) |

`project` is optional everywhere; when omitted it is resolved as in section 7.
`append_memory` takes `group` instead of `project` to record a decision that
spans a group; the current project must belong to that group.
`retract_memory` needs only a reason: it marks an entry as wrong without
replacing it. To replace an entry, append a new one with `supersedes`: of
`kind`, `summary`, `body` and `tags`, the ones left out are taken from the
replaced entry, so changing one field needs only that field; an empty `tags`
list drops the tags. The answer names the fields taken over in `inherited`,
left out when there are none, so a summary that no longer matches a new body
is visible. When the new entry is a `fact`, its own `kind` or the replaced
one's, `summary` is required: the summary states the fact, and a re-check
states it again. Without `supersedes`, `kind` and `summary` are required.
`append_memory` and `retract_memory` answer without the body, which the
caller already has.
`list_memory` shows what memory holds without a query, for an agent that has
to load a project before it knows what to search for. Scope and status work
as in section 4. Entries come in three parts: `decision`, `architecture` and
`howto` first, then `fact`, then `bugfix` and `note`, each part newest first,
so a limit cuts fading entries before durable ones and a run of facts does
not push decisions out. Limit: default 50, maximum 200.
`tags` keeps only entries that carry every tag given, lower-cased and
checked as on write. `total` counts every entry that matches; when it
exceeds `returned`, narrow with `kind`, `tags` or `scope`. An entry carries the fields of a search card
(section 4) except `score`.
`munin list` keeps its own order, newest first, for reading in a terminal.

Every tool declares all four MCP annotations, so hosts can decide when to
ask the user for confirmation. `openWorldHint` is false everywhere: the
server touches only the local database. `destructiveHint` is false
everywhere: nothing is overwritten (section 3). `append_memory` and
`retract_memory` are not read-only; the rest are. Every tool except
`append_memory` is idempotent: a second `retract_memory` of the same entry
fails with a conflict and changes nothing. The reading tools write to the
usage log (section 3.1) and still count as read-only, because the log never
changes what any tool returns; if ranking ever uses the log, these hints
have to be revisited.

Errors are returned as MCP tool errors with a message the agent can act on:
which field is wrong and what is allowed.

## 6. CLI

```
munin serve                       # MCP server on stdio
munin search <word>... [--scope project|group|all] [--group G] [--project P] [--inactive] [--deep] [--limit N]
munin show <id>...                # entries (up to 15), chain, events
munin add --kind K --summary S [--body B | --body-file F] [--tag T]... [--supersedes ID] [--project P] [--group G]
                                  # with --supersedes, kind, summary, body and tags left out come from the replaced entry (a fact needs --summary)
munin retract <id> --reason R
munin tags [--scope ...] [--group G] [--project P] [--limit N]
munin list [--scope ...] [--group G] [--project P] [--kind K] [--tag T]... [--inactive] [--limit N]   # newest first, no query
munin brief [--project P]         # counts, tags, newest decisions; for a SessionStart hook
munin stat [--scope ...] [--group G] [--project P]               # what memory holds, how it grows (6.2)
munin review [--scope ...] [--group G] [--project P] [--limit N] # what needs a human look (6.2)
munin protocol                    # print the agent protocol (section 6.1)
munin config                      # task number formats in effect; reports a broken config
munin hook stop|pre-compact|prompt   # Claude Code hooks, input on stdin
munin group add <group> <project>...     # create the group if needed, add members
munin group remove <group> <project>...
munin group delete <group>               # refused while the group owns entries
munin group list [--project P]
```

Global flags: `--db PATH` overrides `$MUNIN_DB`; `--json` prints JSON
instead of text. `--body-file -` reads the body from standard input. In
search and tags, `--group G` alone means `--scope group --group G`.

Text output, the brief included, names an entry `m#<id>`, so a task-number
rule for GitHub issues (`#6`) does not take it for one when the text comes
back in a prompt; JSON keeps the plain number. `<id>` and `--supersedes`
accept `387`, `#387` and `m#387`. Entry bodies are stored as written, so
older ones may still say `#387`.

Exit codes: 0 on success, 1 on an error Munin reports (invalid input, not
found, conflict), 2 on a malformed command line.

### 6.1 Agent protocol

The protocol tells an agent when to search, when to write, and how to pick
`kind`, tags and owner. It is compiled into the binary, so it always matches
the tools of the installed version.

- The MCP server sends it in the `instructions` field on connect; clients
  that support the field put it into the model's context with no setup.
- `munin protocol` prints the same text, for clients that ignore
  `instructions`. It prints only and never edits files.

### 6.2 Statistics and review

`munin stat` and `munin review` are for the human who owns the memory, not
for agents: they are CLI only, with no MCP tool, and print text only. Both
take scope as in section 4. Their text output may change in any release, so
`--json` is refused with an error rather than ignored.

Both share these definitions:

- **Fading**: an active `bugfix` or `note` whose decay (section 4) is below
  0.5, that is, older than one half-life.
- **Single-use tag**: a tag carried by exactly one active entry in scope.
- **Similar tags**: two tags in use that become equal once `-` and `_` are
  removed and one trailing `s` is dropped (`hook`, `hooks`; `claude-code`,
  `claudecode`), or, when both are at least 5 characters long, differ by one
  edit (`schema`, `shema`) that does not touch a digit, so task tags such as
  `gh-12` and `gh-13` stay apart.
- **Possible duplicates**: two active entries in scope whose summaries share
  at least 60% of their words (Jaccard over the sets of words, split as in
  search, lower case, words shorter than 3 characters ignored).

`munin stat` prints:

- the scope, the size of the database file, and the dates of the oldest and
  newest entry in scope with the number of days they span;
- entries by status (`active`, `superseded`, `retracted`), and active
  entries by kind;
- how many of the active `bugfix` and `note` entries are fading, and the
  half-life that is measured against;
- how many of the active `fact` entries are not confirmed: recorded more
  than 90 days ago and not replaced since;
- entries recorded today (since 00:00 UTC) and in the last 7 days, any
  status;
- entries recorded in each of the last 8 periods of 7 days, any status.
  The periods follow UTC days and the last one ends with today, so every
  period is 7 days long and today's entries are in the last one. The chart
  starts at the period of the oldest entry in scope, so a drop to zero
  after it is visible;
- tags in use, single-use tags, active entries without tags, and the 5 most
  used tags;
- with `--scope all` or a group, one line per owner (project or group),
  most active entries first: active entries and the date of the newest
  one. When more than 11 owners have active entries, the first 10 get a
  line each and the rest share one, with their number and their active
  entries summed;
- from the usage log (section 3.1), for the same 8 periods: searches that
  returned nothing, also as a share of all searches; how many active
  entries in scope were read with `get` at least once, out of all active
  entries in scope; the 5 entries read most often with `get`, each line cut
  to 80 characters; and, per client, how often the agent looked into
  memory.
  Sessions are counted by the project they started in, searches and the
  most read entries by the current project of the call, and the entries
  read at least once by the project or group that owns them.

  How often the agent looked counts only sessions written by schema 4 or
  later; older rows lack what it needs, so the line says
  `since <date of the migration>`. A session looked when it has at least
  one `search`, `list` or `get` read with source `mcp`; command-line reads,
  those of the brief and the hooks included, never count. Each client gets its own line naming its
  unit; there is no figure across clients. A session belongs to the client
  in its `launcher`; when that is null, to the name it reported over the
  protocol, read as `claude-code` -> Claude Code, `codex-mcp-client` ->
  Codex, `opencode` -> OpenCode, `pi` -> pi, any other name as itself; and
  to `unknown` when it reported none.
  - Claude Code (per run), pi (per conversation) and every other client
    (per server process, unverified): closed sessions and how many of them
    looked, also as a percentage. A session is closed when it has
    `ended_at`, or when more than 30 minutes have passed since its last
    activity, the latest of its start, its first call and its reads; one
    closed without `ended_at` is counted and shown as having no end
    recorded, idle 30+ minutes: it may still be running. A session still
    in use but idle that long is closed only for that run, since
    `munin stat` works it out again each time. A session shorter than 60 seconds with no `first_call_at` is
    a probe, such as `claude mcp list` or `pi mcp list`, and is not
    counted.
  - Codex and OpenCode (per conversation): only the number of
    conversations, by conversation id, that looked; 0 when the client had
    sessions in the window but no conversation looked. A conversation that
    never calls Munin is not visible to it, so there is no share, and the
    probe rule does not apply.

`munin review` lists, in this order, up to `--limit` items per section
(default 20, maximum 200), each with the ids involved:

1. Possible duplicates, newest pair first, with the command that retracts
   the newer one: `munin retract <newer> --reason "duplicate of <older>"`.
2. Fading entries, oldest first. One that still holds should be recorded
   again with `--supersedes <id>`: as `decision` for a choice, as `fact`
   for how a system, data or a tool behaves.
3. Facts not confirmed for 90 days, oldest first: active `fact` entries
   recorded more than 90 days ago. A fact is confirmed by checking it again
   and recording the result with `--supersedes <id>`, which also resets its
   age; one that no longer holds is retracted.
4. Similar tags, with the use count of each, so the more used one can be
   preferred from now on.
5. Single-use tags and active entries without tags.
6. Searches that found nothing in the last 8 weeks, most frequent query
   first: what memory lacks, or words it is recorded under that agents do
   not use.
7. Unused entries: active entries older than two half-lives (60 days by
   default) that no search returned and no `get` read within that window.
   The section stays empty until the usage log is that old, so entries are
   not reported as unused only because logging started recently.

Tags are immutable (section 3), so sections 4 and 5 report how well agents
keep the tag vocabulary rather than offer a fix; correcting one entry means
superseding it. `munin review` exits 0 whatever it finds: it is a report,
not a check.

## 7. Storage and configuration

- Database: `$MUNIN_DB` if set, otherwise `~/.munin/munin.db`. A debug
  build (`cargo build` without `--release`) uses `~/.munin/dev.db` instead,
  so it opens the real database only when `MUNIN_DB` names it. The
  directory and the file are created on first use.
- Project: resolved per call, first match wins:
  1. the `project` argument of the call;
  2. `$MUNIN_PROJECT`;
  3. the server's working directory, which stdio clients set to the
     workspace they start the server for.

  MCP roots are not used: SEP-2577 deprecates them and rmcp will remove
  them.

  A directory resolves to the name of its git root (the nearest ancestor with
  `.git`), or to its own name outside git, normalized like a tag. Two
  repositories with the same directory name share a project; pass `project`
  explicitly to separate them.
- SQLite pragmas: `journal_mode=WAL`, `foreign_keys=ON`,
  `busy_timeout=5000`.
- Schema version kept in `PRAGMA user_version`; migrations are forward-only
  and run on open. The MCP server checks the version again before every
  tool call and refuses the call once another process has migrated the
  database past what it knows.
- Migrating takes the write lock first (`BEGIN IMMEDIATE`) and reads the
  version again under it, so when several processes open an old database
  at once (a server and a hook at the start of a session), one migrates and
  the others wait and find it done.
- Before the first migration of a database that already has a schema, Munin
  saves a copy next to it, `<file>.schema-<N>-<YYYYMMDDTHHMMSSZ>.bak`, and
  says so on standard error. A second connection makes the copy with
  `VACUUM INTO` while the migrating one holds the lock (in WAL mode a reader
  does not wait for the writer); the copy is a plain file, not in WAL mode,
  and is checked before the migration starts. If the copy cannot be made
  or does not check out, nothing is migrated. The copy opens in the release
  that wrote it, so going back means stopping the clients, putting the copy
  in place of the database, removing its `-wal` and `-shm` files and
  installing that release. Munin never deletes these copies. A new, empty
  database gets no copy.
- Configuration from environment variables (database, project, half-life),
  plus one optional file, `$MUNIN_CONFIG` or `~/.munin/config.toml`, for
  task number formats: `[[task]]` rules with a regex `pattern`, an optional
  `tag` template (`gh-$1`; default: the match lower-cased) and a `scope`
  (`all` or `project`). Without the file, or without `[[task]]` rules, the
  built-in formats apply: tracker keys (`PROJ-123`, all projects) and GitHub
  issues (`#6`, `gh-6` -> tag `gh-6`, current project). An invalid file is an
  error for `munin config` and silence for hooks.

## 8. Implementation

- Rust, edition 2024, one package: a library target holding all logic, so
  integration tests in `tests/` can use it, and a thin binary on top.
- `rusqlite` with the `bundled` feature (SQLite built in, FTS5 included).
- `rmcp` for MCP over stdio.
- `clap` for the CLI.
- Decay computed in SQL through a registered scalar function, so ranking and
  limit happen in one query.

## 9. Testing

- Unit: input validation, query formatting, decay.
- Integration on a temporary database: append, search ranking with decay,
  supersede chains in both directions, retract, project scoping, schema
  migration from an empty file.
- MCP: each tool called through the server with valid and invalid input.

## 10. Open questions

- A server started by its first tool call (Codex threads, pi with a lazy
  `pi-mcp-adapter`) shows as a session whose `first_call_at` is nearly its
  `started_at`. Whether `munin stat` should use that sign, to flag such
  sessions or leave them out of a share, is not decided.
