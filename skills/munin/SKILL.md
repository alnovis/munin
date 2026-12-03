---
name: munin
description: Project memory across sessions through the munin CLI. Use before unfamiliar code, a non-trivial change, an error not seen before or a routine job done in steps (search), and after a decision, a fix, a measurement or steps worked out (record).
---

# Munin

Munin is memory across sessions: decisions, how the system is built, bugs
with their cause and fix, steps of routine jobs. It lives in one SQLite file and is shared with
other agents on this machine. The current project is the git root of the
working directory.

## Before the work

```bash
munin brief                       # what memory holds for this project
munin list                        # every entry, newest first; narrow with --kind decision or --tag proj-123
munin search <words> --json       # words are OR-ed; "quoted phrase" matches in order
munin show <id>... --json         # entries in full (up to 15), with their history
```

Search with key words, symbols or file paths. Read an entry in full only
when its summary looks relevant. If nothing comes back, retry with `--deep`
(ignores age). There is no stemming: `upload` does not find `uploads`.

Before a routine job done in steps (release, deploy, pushing an image, a
migration), search for a `howto` instead of working the steps out again.

## After the work

```bash
munin tags                        # reuse existing tags instead of inventing new ones
munin add --kind <kind> --summary "<one line>" --body-file - --tag <t> --tag <t> <<'EOF'
Context, what was tried, why this choice. Exact names, paths, commands.
For a measurement, where and when it was taken.
EOF
```

- `--kind`: `decision` (a choice that holds until replaced),
  `architecture` (how the system is built), `bugfix` (problem, cause, fix),
  `note` (anything else), `howto` (steps to do something again: commands in
  order, `<placeholders>` for what changes each time), `fact` (how a system,
  data or a tool behaves as observed: limits, quirks, versions in use,
  measured numbers). `decision`, `architecture`, `howto` and `fact` never
  fade; `bugfix` and `note` fade over about a month. Steps the user had to
  explain, or that took several tries to get right, go in as a `howto`.
  Keep versions, addresses, measured numbers and library quirks out of
  `decision` and `architecture` entries: record each as a `fact` and refer
  to it as m#<id>, so it can be confirmed or replaced on its own.
- `--summary`: one line, at most 200 characters.
- `--tag`: at most 6.
- `--group <name>` instead of the project, when a decision spans the
  services of one group (`munin group list --project <p>` shows groups).

## Tasks

When the work has a task number (PROJ-123; a GitHub issue as gh-6), look it
up first, history included, then record under it:

```bash
munin list --scope all --tag proj-123                # every entry recorded under it
munin search PROJ-123 --deep --inactive --scope all  # also replaced ones and mentions
munin add --kind bugfix --summary "[PROJ-123] <one line>" --tag proj-123 --tag <component> --body-file - <<'EOF'
Summary: what was asked
Root cause: why it happened (for a bug)
Implementation: what changed and where (files, functions, commits)
EOF
```

## When an entry is outdated or wrong

```bash
munin add --kind decision --summary "<new>" --supersedes <old-id>
munin add --supersedes <old-id> --summary "<the fact as checked now>" --body "<where and when>"   # fields left out are taken from the old entry; a fact always needs --summary
munin retract <id> --reason "<why it is wrong>"
```

Entries are never edited or deleted. A fact or a measurement is outdated
once it is checked again: record the result with `--supersedes` on the old
entry, even when it matches.

Refer to an entry in text as m#387, as Munin prints it: a bare #387 reads as
a GitHub issue. Commands take 387, #387 or m#387.

## Do not record

Secrets, credentials, personal data, or anything the code and git history
already say.
