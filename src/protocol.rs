/// How an agent should use Munin. Sent as the MCP server's `instructions`
/// and printed by `munin protocol`; keep it in step with the tools.
pub const TEXT: &str = "\
Munin is your memory across sessions. It holds what earlier sessions learned
about this project: decisions, how things are built, bugs and their fixes,
steps of routine jobs.

BEFORE unfamiliar code, a non-trivial change, an error you do not recognise,
or a routine job done in steps (release, deploy, pushing an image, a
migration):
- Call search_memory with key words, symbols or file paths. For a routine
  job, look for a howto instead of working the steps out again.
- Read the full entry with get_entry only when a card's summary looks relevant;
  ids reads several at once.
- Searches cover the current project and, when it belongs to a group, the
  whole group; list_groups shows which group that is. If nothing comes
  back, retry with deep_history: true.
- Asked what memory holds, or to load a project before broad work: call
  list_memory, then search for specifics.

AFTER a milestone, a fix, or a decision, call append_memory:
- kind: decision      a choice or convention that holds until replaced
        architecture  how the system is built
        bugfix        a problem, its cause and the fix
        note          anything else worth knowing next time
        howto         steps to do something again: commands, in order,
                      with <placeholders> for what changes each time
        fact          how a system, data or a tool behaves as observed:
                      limits, quirks, versions in use, measured numbers
  decision, architecture, howto and fact never fade; bugfix and note fade
  over about a month.
  Steps the user had to explain, or that took several tries to get right,
  go in as a howto.
  A fact goes stale when the environment changes, without anyone deciding
  anything: keep versions, addresses, measured numbers and library quirks
  out of decision and architecture entries, record each as a fact and
  refer to it as m#<id>.
- summary: one line a future reader can judge relevance by.
- body: context, what was tried, why this choice. Exact names, paths and
  commands beat paraphrase. For a measurement, say where and when it was
  taken.
- tags: at most 6. Call get_active_tags first and reuse existing tags.
- group: set it instead of the project when a decision spans several
  services of one group.

TASKS: when the work has a task number (by default a tracker key such as
PROJ-123, or a GitHub issue written gh-6; other formats, when configured,
are listed at session start):
- Look the number up first: list_memory with tags: [proj-123] (scope: all
  for a tracker key) gives every entry recorded under it, durable kinds
  first; search_memory with the number, deep_history: true,
  include_inactive: true, also finds replaced entries and ones that only
  mention it.
- Start the summary with the number in brackets: [PROJ-123] ...
- Add the number as a tag (proj-123), and the component as another tag
  (billing, auth/session).
- Write the body in three parts:
    Summary: what was asked
    Root cause: why it happened (for a bug)
    Implementation: what changed and where (files, functions, commits)

WHEN an entry turns out outdated, append the replacement with
supersedes: <old id>; kind, summary, body and tags left out are taken from
the old entry, so pass only what changed, and the result lists them as
inherited. A fact or a measurement is outdated once it is checked again:
record the result with supersedes on the old entry, even when it matches; a
fact always needs its summary, which states it as checked now. When an
entry is simply wrong, call retract_memory with the reason. Entries are
never edited or deleted.

Refer to an entry in text as m#387, as Munin prints it: a bare #387 reads as
a GitHub issue.

DO NOT record secrets, credentials or personal data, or anything the code and
git history already say.
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_every_tool_and_is_ascii() {
        for tool in [
            "search_memory",
            "list_memory",
            "get_entry",
            "append_memory",
            "retract_memory",
            "get_active_tags",
            "list_groups",
        ] {
            assert!(TEXT.contains(tool), "{tool}");
        }
        assert!(TEXT.is_ascii());
    }

    // Claude Code cuts server instructions at 4096 characters by default.
    #[test]
    fn fits_the_instructions_cap() {
        assert!(TEXT.len() <= 4096, "{} characters", TEXT.len());
    }
}
