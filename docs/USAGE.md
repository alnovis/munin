# Usage

What Munin stores, how search finds it, and the command line around it.
Agents use the same operations through MCP tools; the tool names are given
next to each command.

## Table of Contents

- [Entries](#entries)
- [Search](#search)
- [Superseding and retracting](#superseding-and-retracting)
- [Groups](#groups)
- [Looking after memory](#looking-after-memory)
- [Command line](#command-line)
- [Configuration](#configuration)
- [Tasks](#tasks)
- [Backups](#backups)

---

## Entries

An entry is one thing worth knowing next time: a one-line `summary`, an
optional Markdown `body`, up to 6 tags and a kind.

| Kind | For | Fades with age |
|------|-----|----------------|
| `decision` | a choice or convention that holds until replaced | no |
| `architecture` | how the system is built | no |
| `bugfix` | a problem, its cause and the fix | yes, half its weight every 30 days |
| `note` | anything else | yes, half its weight every 30 days |
| `howto` | steps to do something again: commands in order, `<placeholders>` for what changes | no |
| `fact` | how a system, data or a tool behaves as observed: limits, quirks, versions in use, measured numbers | no; `munin review` lists facts not confirmed for 90 days |

Every entry belongs to a project, or to a group of projects (see
[Groups](#groups)). The content of an entry never changes after it is
written.

### Facts

A `fact` keeps what was observed rather than decided: a library quirk, the
version a host runs, a measured throughput. Such a fact goes stale without
anyone deciding anything, when the data grows or a version changes, so it
gets its own entry with where and when it was observed, and a decision or
architecture entry refers to it as `m#<id>` instead of carrying the number
itself. Checking a fact again means recording the result with
`--supersedes`, even when it matches; `munin review` lists the facts nobody
has confirmed for 90 days.

```bash
munin add --kind fact --tag sqlite --tag measurement \
  --summary "WAL checkpoint of a 2 GB database takes 40 ms on the bench host" \
  --body "Measured 2026-11-30 on the bench host, SQLite 3.47, NVMe disk."
```

### How-tos

A `howto` keeps steps that are repeated now and then and forgotten in
between: the commands in order, with `<placeholders>` for what changes each
time, so the next run does not copy last time's version or job id. Name the
variable that holds a token, never the token itself.

```bash
munin add --kind howto --tag docker --tag registry --tag mirror \
  --summary "Push an amd64 image to the registry mirror for CI" \
  --body-file - <<'EOF'
Log in (the token is in $CI_TOKEN):

    docker logout <registry>
    printf '%s' "$CI_TOKEN" | docker login <registry> -u <user> --password-stdin

Push:

1. docker pull --platform linux/amd64 <image>:<tag>
2. docker tag <image>:<tag> <registry>/<mirror-path>/<image>:<tag>
3. docker push <registry>/<mirror-path>/<image>:<tag>
4. docker pull --platform linux/arm64 <image>:<tag>
   (puts the local tag back on arm64, so local tests keep working)
5. glab ci retry <job-id> -R <project-url>
EOF
```

`munin search registry mirror` finds it later. Search has no stemming, so
English words in the summary and tags matter more than the body's wording.

## Search

`munin search` / `search_memory` returns compact cards: id, kind, owner, age,
summary and tags. Read the full entry with `munin show <id>` / `get_entry`;
several at once with `munin show <id> <id>...` / `get_entry` with `ids`.

- Words are OR-ed and matched case-insensitively against summary, body and
  tags. A phrase in double quotes matches in order.
- `-`, `_`, `/` and `@` are part of a word, so `supersedes-51`, `@scope/pkg`
  and `src/db` match as one token. `.` is not: `client.rs` matches as the
  phrase `client rs`.
- There is no stemming: `upload` does not find `uploads`. Search with the
  form you expect, or rely on tags.
- Ranking is text relevance (BM25) times the age factor of the kind. It is
  applied to every match before the limit, so one old `decision` is not
  pushed out by many stale fixes.
- `--deep` (`deep_history`) ignores age and ranks on text alone.
- `--inactive` (`include_inactive`) also returns superseded and retracted
  entries.
- `--limit` takes 1 to 15; the default is 5.

Scope decides whose entries are searched:

| Scope | Entries of |
|-------|------------|
| `project` | the current project |
| `group` | the current project, every project that shares a group with it, and those groups |
| `group` with `--group G` | group `G` and its projects |
| `all` | everything |

The default is `group` when the current project belongs to a group, and
`project` otherwise.

Without a query, `munin list` shows every entry in scope, newest first.
Agents get the same over MCP as `list_memory`, ordered for a limit instead:
`decision`, `architecture` and `howto` first, then `fact`, then `bugfix` and
`note`, each newest first. Its limit is 1 to 200, 50 by default, and `total` tells how
many entries matched before the limit. Both take tags to keep only entries
that carry all of them (`--tag`, repeated; `tags` over MCP), such as every
entry of one task.

## Superseding and retracting

Knowledge changes, but Munin never edits an entry:

- When an entry is **outdated**, write the replacement with
  `--supersedes <id>` (`supersedes` in `append_memory`). The old entry becomes
  `superseded` and points to the new one; the new one points back. Kind,
  summary, body and tags left out are taken from the old entry, so
  `munin add --supersedes 12 --kind decision` changes only the kind; the
  answer names the fields it kept (`inherited` in JSON). A fact is the
  exception: its summary states the fact, so a replacement that is a fact
  always gives `--summary`.
- When an entry is **wrong**, retract it with a reason: `munin retract <id>
  --reason "..."` (`retract_memory`).

Only active entries can be superseded or retracted, and an entry can only
supersede one with the same owner. Superseded and retracted entries stay
readable and show their history in `munin show`.

## Groups

A group is a set of projects worked on together, such as the services of one
microservice system. Groups are managed by people through the command line;
agents can only list them (`list_groups`).

```bash
munin group add platform billing auth gateway   # creates the group if needed
munin group remove platform gateway
munin group list                                # all groups
munin group list --project billing              # groups billing belongs to
munin group delete platform                     # refused while it owns entries
```

A decision that spans the services is recorded on the group, so every member
sees it in its default search:

```bash
munin add --group platform --kind decision \
  --summary "Events between services are JSON with a schema version field"
```

The current project has to be a member of the group.

## Looking after memory

Memory is only as good as what agents put in it. Two commands show how it is
going; they are for people, so agents have no MCP tool for them, and both
take the scope flags of search.

`munin stat` shows what memory holds and how it grows: entries by status and
kind, how many `bugfix` and `note` entries are fading (older than one
half-life), how many facts nobody has confirmed for 90 days, entries recorded in each of the last 8 weeks, and tag use. With
`--scope all` or a group it adds a line per project and group. A week with
no entries after a change to the agent setup is the first sign that agents
stopped recording.

It also shows the usage log for the same 8 weeks: searches that found
nothing, the entries read most often, and, per client, how often the agent
looked into memory: searched it, listed it or opened an entry. Little
looking means agents do not check memory first, whatever it holds. What one
unit is depends on the client:

| Client | Unit | Shown as |
|--------|------|----------|
| Claude Code | one run of `claude`; `/clear` keeps it | looked in N of M sessions |
| pi | one conversation | looked in N of M sessions |
| Codex, OpenCode | one conversation | N conversations that looked |
| any other | one run of `munin serve` (unverified) | looked in N of M sessions |

Codex starts Munin only when a conversation first calls it, and OpenCode
keeps one server for every conversation, so a conversation that never
looked is invisible to Munin: for them `stat` gives a count, not a share,
and 0 when the client ran Munin but no conversation looked.
A session counts once it has ended, or after 30 minutes without activity
(then shown as aborted); one shorter than a minute without a tool call, such
as `claude mcp list`, does not count. Only what the agent called over MCP
(`search_memory`, `list_memory`, `get_entry`) counts, not the brief or the
hooks, which run from the command line. The figures start with the
upgrade to 0.4 (`since <date>`): older sessions lack what they need.

`munin review` lists what needs a look, up to `--limit` items per section
(default 20):

| Section | What to do |
|---------|------------|
| Possible duplicates: summaries sharing 60% of their words | retract the newer one; the command is printed |
| Fading entries | if one still holds, record it again with `--supersedes`: as `decision` for a choice, as `fact` for how a system, data or a tool behaves |
| Facts not confirmed for 90 days | check each again and record the result as `fact` with `--supersedes`, or retract it |
| Similar tags (`relay` and `relays`) | prefer the more used one from now on |
| Single-use tags, entries without tags | nothing to run; a sign that agents do not reuse the tag vocabulary |
| Searches that found nothing, most frequent first | record what is missing, or add the words agents search with as tags |
| Unused entries: nothing returned or read them in two half-lives (60 days) | retract the ones no longer true; the rest may just be rare |

Tags cannot be changed on an existing entry, so tag findings are a signal
about how agents record rather than something to fix one by one. Unused
entries appear only once the usage log is two half-lives old, so a fresh
upgrade does not report all of memory as unused. Both commands print text
only and refuse `--json`: their output may change in any release.

### The usage log

Searches, reads of one entry (`get_entry`, `munin show`), lists and briefs
are logged into the database itself: what was read, when, by which session
and client, the query text, the conversation id Codex and OpenCode send with
a tool call, and which entries a search returned. A session is written when
`munin serve` starts, with the client process that launched it, and records
its first tool call and its end. Command lines and environment variables
are never stored. Nothing leaves the machine, the log never changes what a
search returns, and a read that cannot be logged still returns its result.
The log is append-only and is not pruned; about 10 MB a year at 100
searches a day.

## Command line

The current project is resolved as described in
[CONNECTING.md](CONNECTING.md#which-project-an-entry-lands-in); `--project`
overrides it for one command. Every command takes `--db PATH` for another
database file, and every command except `stat` and `review` takes `--json`
for JSON output.

```bash
# Record
munin add --kind decision --summary "Use WAL mode" --tag sqlite \
  --body "Readers must not block the writer."
munin add --kind bugfix --summary "Flaky socket test" --body-file notes.md
git log -1 --format=%B | munin add --kind note --summary "Release notes" --body-file -

# Find and read
munin search wal mode
munin search '"busy timeout"' --scope all --limit 10
munin show 12
munin show 12 15 18                         # several at once

# Change what is known
munin add --kind decision --summary "Use WAL with 5 s busy timeout" --supersedes 12
munin retract 7 --reason "Measured: the cache never helped"

# Tags in use, most recently used first
munin tags

# What memory holds for this project: counts, tags, newest decisions
munin brief

# Every entry, newest first, without a query
munin list                                  # current project (or its group)
munin list --scope all --kind decision      # all decisions in every project
munin list --inactive --limit 20            # include superseded and retracted
munin list --scope all --tag proj-123       # every entry of one task

# How memory grows, and what needs a look
munin stat --scope all
munin review --limit 50

# What agents are told
munin protocol

# Task number formats in effect (from ~/.munin/config.toml or built in)
munin config
```

Exit codes: 0 on success, 1 when Munin rejects the request (invalid input,
not found, conflict), 2 on a malformed command line.

## Configuration

| Variable | Default | Meaning |
|----------|---------|---------|
| `MUNIN_DB` | `~/.munin/munin.db` | Database file; created with its directory on first use. A debug build uses `~/.munin/dev.db` |
| `MUNIN_PROJECT` | git root or directory name | Current project |
| `MUNIN_HALF_LIFE_DAYS` | `30` | Age at which `bugfix` and `note` lose half their weight |
| `MUNIN_CONFIG` | `~/.munin/config.toml` | Optional config file; today it holds [task number formats](#task-number-formats) |
| `MUNIN_TRACE` | not set | File `munin serve` traces its messages to; see [docs/CONNECTING.md](CONNECTING.md#tracing-a-client) |

## Tasks

Work that has a task number is recorded under it, so the next session finds
its history by the number alone:

- the number in brackets at the start of the summary: `[PROJ-123] ...`;
- the number and the component as tags: `proj-123`, `billing`;
- the body in three parts: `Summary:` what was asked, `Root cause:` why it
  happened (for a bug), `Implementation:` what changed and where.

```bash
munin add --kind bugfix --summary "[PROJ-123] Session lost after the login redirect" \
  --tag proj-123 --tag auth/session --body-file notes.md
munin search PROJ-123 --deep --inactive --scope all     # the whole history
```

With the `munin hook prompt` hook (see
[CONNECTING.md](CONNECTING.md#claude-code)), a prompt that mentions a task number
brings the entries tagged with that number into the agent's context by
itself, durable kinds first.

### Task number formats

Built in, without a config file:

- tracker keys as trackers print them -- upper-case letters or digits
  starting with a letter, a dash, digits (`PROJ-123`, `PROJ2-7`); tagged as
  the number lower-cased (`proj-123`) and looked up across all projects;
- GitHub issues, `#6` or `gh-6`; tagged `gh-6` (`#` is not part of a word,
  so `#6` itself is not searchable) and looked up only in the current
  project, since every repository has its own `#6`.

Other formats go in `~/.munin/config.toml` (or the file `$MUNIN_CONFIG`
names). Its `[[task]]` rules **replace** the built-in ones, so a file that
adds a tracker should also list the formats still wanted, such as the GitHub
ones below:

```toml
# Jira keys: unique across projects
[[task]]
pattern = '\b[A-Z][A-Z0-9]{1,9}-[0-9]+\b'
scope = "all"

# ServiceNow incidents
[[task]]
pattern = '\bINC[0-9]{7}\b'

# GitHub issues: every repository has its own numbers
[[task]]
pattern = '(?:^|[^\w#])#([0-9]+)\b'
tag = "gh-$1"
scope = "project"

[[task]]
pattern = '\bgh-([0-9]+)\b'
tag = "gh-$1"
scope = "project"
```

- `pattern` is a regular expression ([Rust regex syntax](https://docs.rs/regex/latest/regex/#syntax));
  start it with `(?i)` to match a number typed in any case
  (`(?i)\bPROJ-[0-9]+\b` also catches `proj-123`);
- `tag` is the tag the number is recorded under; `$1`, `$2` refer to the
  pattern's groups. Without it, the matched text lower-cased. A tag may use
  only `a-z`, `0-9`, `-`, `_`, `/`, `@`; matches that do not fit are skipped;
- `scope` is `all` (default) or `project`.

`munin config` shows the formats in effect and reports a broken file. When
the file defines formats, `munin brief` lists them at session start, so the
agent knows how to tag numbers.

## Backups

The database is a single SQLite file in WAL mode. `VACUUM INTO` copies it
safely even while an agent is using it, through a read-only connection:

```bash
sqlite3 -readonly ~/.munin/munin.db "VACUUM INTO '$HOME/.munin/munin-backup.db'"
```

The copy is a plain file, not in WAL mode, so `sqlite3 -readonly` opens it
too. A copy made with `.backup` keeps the WAL flag, and `-readonly` refuses
such a file while it has no `-wal` and `-shm` files next to it.

A backup keeps the schema it was made with, so one taken after a migration
does not open in an older release. Munin makes that copy itself: before it
migrates a database to a newer schema, it saves it next to the file as
`munin.db.schema-<N>-<time>.bak`, checks the copy, and prints where it is.
If the copy cannot be made, nothing is migrated. Munin never deletes these
copies.

To go back to the release that wrote such a copy: stop every agent that
uses Munin, put the copy in place of `munin.db`, delete `munin.db-wal` and
`munin.db-shm`, and install that release.

To look inside without any risk of changing it:

```bash
sqlite3 -readonly ~/.munin/munin.db \
  "SELECT id, kind, status, summary FROM entries ORDER BY id DESC LIMIT 20"
```
