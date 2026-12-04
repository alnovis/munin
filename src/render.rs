use std::fmt::Write;

use munin::store::{FACT_CONFIRMED_DAYS, IDLE_CLOSE_MS, STAT_WEEKS};
use munin::time::format_utc;
use munin::{
    Brief, Card, ClientConversations, ClientShare, Entry, EventKind, Group, Listed, Review,
    ReviewEntry, Section, Stat, Status, TagUse,
};

/// Longest bar in the weekly chart of `stat`.
const BAR_WIDTH: u64 = 40;
/// Owners `stat` lists one per line; the rest share one line.
const OWNERS_SHOWN: usize = 10;
/// Lines of `most read` in `stat` are cut to this many characters.
const LINE_WIDTH: usize = 80;
const DAY_MS: i64 = 86_400_000;

pub fn listed(listed: &[Listed]) -> String {
    if listed.is_empty() {
        return "no entries\n".to_owned();
    }
    let mut out = String::new();
    for (i, item) in listed.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let _ = write!(
            out,
            "m#{}  {}  {}  {}d",
            item.id, item.kind, item.owner, item.age_days
        );
        if item.status != Status::Active {
            let _ = write!(out, "  [{}]", item.status);
        }
        let _ = writeln!(out, "\n    {}", item.summary);
        if !item.tags.is_empty() {
            let _ = writeln!(out, "    tags: {}", item.tags.join(", "));
        }
        if let Some(next) = item.superseded_by {
            let _ = writeln!(out, "    superseded by m#{next}");
        }
    }
    out
}

// Plain statements, not instructions: a SessionStart hook passes this text to
// the agent as context.
pub fn brief(brief: &Brief) -> String {
    let mut out = String::new();
    let scope = if brief.groups.is_empty() {
        format!("project {}", brief.project)
    } else {
        format!(
            "project {} and its group {}",
            brief.project,
            brief.groups.join(", ")
        )
    };
    let total = brief.active.total();
    if total == 0 {
        let _ = writeln!(out, "Munin has no entries for {scope} yet.");
        out.push_str(
            "Memory for this project starts with this session: decisions, causes of bugs and \
             measurements recorded with append_memory are what later sessions will find.\n",
        );
        return out;
    }
    let a = &brief.active;
    let _ = writeln!(
        out,
        "Munin holds {total} active entries for {scope}: {} decision, {} architecture, {} bugfix, {} note, {} howto, {} fact.",
        a.decision, a.architecture, a.bugfix, a.note, a.howto, a.fact
    );
    if !brief.tags.is_empty() {
        let _ = writeln!(out, "Tags in use: {}.", brief.tags.join(", "));
    }
    if !brief.durable.is_empty() {
        out.push_str("Newest decisions and architecture:\n");
        for e in &brief.durable {
            let _ = writeln!(out, "  m#{} {} ({}): {}", e.id, e.kind, e.owner, e.summary);
        }
    }
    out.push_str(
        "search_memory finds entries by words, symbols or file paths; get_entry reads one in full.\n",
    );
    out.push_str(
        "New decisions, causes of bugs and measurements go in with append_memory; an outdated \
         entry is replaced with supersedes.\n",
    );
    out
}

pub fn cards(cards: &[Card]) -> String {
    if cards.is_empty() {
        return "no matches\n".to_owned();
    }
    let mut out = String::new();
    for (i, card) in cards.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let _ = write!(
            out,
            "m#{}  {}  {}  {}d",
            card.id, card.kind, card.owner, card.age_days
        );
        if card.status != Status::Active {
            let _ = write!(out, "  [{}]", card.status);
        }
        let _ = writeln!(out, "\n    {}", card.summary);
        if !card.tags.is_empty() {
            let _ = writeln!(out, "    tags: {}", card.tags.join(", "));
        }
        if let Some(next) = card.superseded_by {
            let _ = writeln!(out, "    superseded by m#{next}");
        }
    }
    out
}

pub fn entry(entry: &Entry) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "m#{}  {}  {}", entry.id, entry.kind, entry.status);
    let _ = writeln!(out, "owner:   {}", entry.owner);
    let _ = writeln!(out, "created: {}", format_utc(entry.created_at));
    if !entry.tags.is_empty() {
        let _ = writeln!(out, "tags:    {}", entry.tags.join(", "));
    }
    if let Some(old) = entry.supersedes {
        let _ = writeln!(out, "supersedes m#{old}");
    }
    if let Some(next) = entry.superseded_by {
        let _ = writeln!(out, "superseded by m#{next}");
    }
    let _ = writeln!(out, "\n{}", entry.summary);
    if !entry.body.is_empty() {
        let _ = writeln!(out, "\n{}", entry.body);
    }
    if !entry.events.is_empty() {
        out.push_str("\nevents:\n");
        for event in &entry.events {
            let _ = write!(out, "  {}  ", format_utc(event.at));
            match (event.kind, event.related, &event.reason) {
                (EventKind::Superseded, Some(next), _) => {
                    let _ = writeln!(out, "superseded by m#{next}");
                }
                (EventKind::Retracted, _, Some(reason)) => {
                    let _ = writeln!(out, "retracted: {reason}");
                }
                (kind, _, _) => {
                    let _ = writeln!(out, "{}", kind.as_str());
                }
            }
        }
    }
    out
}

pub fn tags(tags: &[TagUse]) -> String {
    if tags.is_empty() {
        return "no tags\n".to_owned();
    }
    let width = tags.iter().map(|t| t.tag.len()).max().unwrap_or(0);
    let mut out = String::new();
    for tag in tags {
        let _ = writeln!(
            out,
            "{:width$}  {} recent, {} total",
            tag.tag, tag.recent, tag.total
        );
    }
    out
}

/// `scope` names what was counted; `db_bytes` is the size of the database file.
pub fn stat(stat: &Stat, scope: &str, db_bytes: u64) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "scope     {scope}");
    let _ = writeln!(out, "database  {}", size(db_bytes));
    let (Some(oldest), Some(newest)) = (stat.oldest_ms, stat.newest_ms) else {
        out.push_str("no entries\n");
        return out;
    };
    let _ = writeln!(
        out,
        "entries   {} active, {} superseded, {} retracted",
        stat.active, stat.superseded, stat.retracted
    );
    let days = newest / DAY_MS - oldest / DAY_MS + 1;
    let _ = writeln!(
        out,
        "span      {} .. {}, {}",
        date(oldest),
        date(newest),
        count(days, "day", "days")
    );
    let last_week = stat.weeks.last().map_or(0, |w| w.recorded);
    let _ = writeln!(
        out,
        "recorded  {} today, {} in the last 7 days",
        stat.recorded_today, last_week
    );
    let k = &stat.kinds;
    let _ = writeln!(
        out,
        "kinds     {} decision, {} architecture, {} howto, {} fact, {} bugfix, {} note",
        k.decision, k.architecture, k.howto, k.fact, k.bugfix, k.note
    );
    let _ = writeln!(
        out,
        "fading    {} of {} older than one half-life ({} days)",
        stat.fading,
        count(
            stat.decaying,
            "bugfix and note entry",
            "bugfix and note entries"
        ),
        stat.half_life_days
    );
    let _ = writeln!(
        out,
        "facts     {} of {} not confirmed for {FACT_CONFIRMED_DAYS} days",
        stat.unconfirmed_facts,
        count(stat.kinds.fact, "fact", "facts")
    );
    let _ = writeln!(
        out,
        "tags      {} in use, {} used once, {} untagged",
        stat.tags_in_use,
        stat.single_use_tags,
        count(stat.untagged, "active entry", "active entries")
    );
    if !stat.top_tags.is_empty() {
        let top: Vec<String> = stat
            .top_tags
            .iter()
            .map(|t| format!("{} {}", t.tag, t.count))
            .collect();
        let _ = writeln!(out, "top tags  {}", top.join(", "));
    }

    let first = stat
        .weeks
        .iter()
        .position(|w| w.start_ms + 7 * DAY_MS > oldest)
        .unwrap_or(0);
    let weeks = &stat.weeks[first..];
    out.push_str("\nrecorded per 7 days (UTC), the last ending today");
    if first > 0 {
        out.push_str(", from the first entry");
    }
    out.push('\n');
    let most = weeks.iter().map(|w| w.recorded).max().unwrap_or(0);
    for week in weeks {
        let bar = if most == 0 {
            0
        } else {
            (week.recorded * BAR_WIDTH).div_ceil(most)
        };
        let line = format!(
            "  {} .. {}  {:>4}  {}",
            date(week.start_ms),
            date(week.start_ms + 6 * DAY_MS),
            week.recorded,
            "#".repeat(bar as usize)
        );
        let _ = writeln!(out, "{}", line.trim_end());
    }

    if !stat.owners.is_empty() {
        let shown = if stat.owners.len() > OWNERS_SHOWN + 1 {
            OWNERS_SHOWN
        } else {
            stat.owners.len()
        };
        let (shown, rest) = stat.owners.split_at(shown);
        let names: Vec<String> = shown.iter().map(|o| o.owner.to_string()).collect();
        let more = count(rest.len() as i64, "more owner", "more owners");
        let width = names
            .iter()
            .map(String::len)
            .chain([more.len(), "owner".len()])
            .max()
            .unwrap_or(0);
        out.push_str("\nactive entries by owner\n");
        let _ = writeln!(out, "  {:width$}  active  newest", "owner");
        for (o, name) in shown.iter().zip(&names) {
            let _ = writeln!(
                out,
                "  {name:width$}  {:>6}  {}",
                o.active,
                date(o.newest_ms)
            );
        }
        if !rest.is_empty() {
            let active: i64 = rest.iter().map(|o| o.active).sum();
            let _ = writeln!(out, "  {more:width$}  {active:>6}");
        }
    }

    let usage = &stat.usage;
    let any_client = !usage.shares.is_empty() || !usage.conversations.is_empty();
    if !any_client && usage.searches == 0 && usage.most_read.is_empty() {
        let _ = writeln!(
            out,
            "\nusage log (last {STAT_WEEKS} weeks): nothing logged yet"
        );
        return out;
    }
    out.push_str("\nusage log\n");
    if let Some(since) = usage.looked_since_ms
        && any_client
    {
        let _ = writeln!(
            out,
            "  looked     since {}, per client: search, list or get",
            date(since)
        );
        let shares: Vec<(String, &ClientShare)> = usage
            .shares
            .iter()
            .map(|s| {
                let label = format!("{} ({})", client_label(&s.client), client_unit(&s.client));
                (label, s)
            })
            .collect();
        let conversations: Vec<(String, &ClientConversations)> = usage
            .conversations
            .iter()
            .map(|c| (format!("{} (per conversation)", client_label(&c.client)), c))
            .collect();
        let width = shares
            .iter()
            .map(|(label, _)| label.len())
            .chain(conversations.iter().map(|(label, _)| label.len()))
            .max()
            .unwrap_or(0);
        for (label, s) in &shares {
            let aborted = if s.aborted > 0 {
                format!(
                    ", {} with no end recorded, idle {}+ min",
                    s.aborted,
                    IDLE_CLOSE_MS / 60_000
                )
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "    {label:width$}  {} of {} ({}){aborted}",
                s.looked,
                count(s.sessions, "session", "sessions"),
                percent(s.looked, s.sessions)
            );
        }
        for (label, c) in &conversations {
            let _ = writeln!(
                out,
                "    {label:width$}  {}",
                count(
                    c.looked,
                    "conversation that looked",
                    "conversations that looked"
                )
            );
        }
    }
    let empty = if usage.searches > 0 {
        format!(" ({})", percent(usage.empty_searches, usage.searches))
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        "  searches   last {STAT_WEEKS} weeks: {}, {} found nothing{empty}",
        usage.searches, usage.empty_searches
    );
    if stat.active > 0 {
        let _ = writeln!(
            out,
            "  read       last {STAT_WEEKS} weeks: {} of {} with get ({})",
            usage.read_entries,
            count(stat.active, "active entry", "active entries"),
            percent(usage.read_entries, stat.active)
        );
    }
    if !usage.most_read.is_empty() {
        let _ = writeln!(out, "  most read  last {STAT_WEEKS} weeks, with get");
        let ids: Vec<String> = usage
            .most_read
            .iter()
            .map(|r| format!("m#{}", r.id))
            .collect();
        let id_width = ids.iter().map(String::len).max().unwrap_or(0);
        let reads_width = usage
            .most_read
            .iter()
            .map(|r| r.reads.to_string().len() + 1)
            .max()
            .unwrap_or(0);
        for (read, id) in usage.most_read.iter().zip(&ids) {
            let line = format!(
                "    {id:id_width$}  {:>reads_width$}  {}",
                format!("{}x", read.reads),
                read.summary
            );
            let _ = writeln!(out, "{}", cut(&line, LINE_WIDTH));
        }
    }
    out
}

/// `scope` names what was reviewed.
pub fn review(review: &Review, scope: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "review of {scope}");
    let empty = review.duplicates.total
        + review.fading.total
        + review.similar_tags.total
        + review.single_use_tags.total
        + review.untagged.total
        + review.empty_searches.total
        + review.unused.total
        == 0;
    if empty {
        out.push_str("nothing to review\n");
    }

    let d = &review.duplicates;
    if d.total > 0 {
        let _ = writeln!(out, "\npossible duplicates ({})", d.total);
        for pair in &d.items {
            let _ = writeln!(
                out,
                "  m#{} and m#{}, {:.0}% of words shared",
                pair.newer.id,
                pair.older.id,
                pair.similarity * 100.0
            );
            review_entry(&mut out, &pair.newer, "    ");
            review_entry(&mut out, &pair.older, "    ");
            let _ = writeln!(
                out,
                "    munin retract {} --reason \"duplicate of m#{}\"",
                pair.newer.id, pair.older.id
            );
        }
        more(&mut out, d);
    }

    let f = &review.fading;
    if f.total > 0 {
        let _ = writeln!(
            out,
            "\nfading entries ({}): one that still holds should be recorded again with \
             --supersedes <id>, as --kind decision for a choice or --kind fact for how a \
             system, data or a tool behaves",
            f.total
        );
        for e in &f.items {
            review_entry(&mut out, e, "  ");
        }
        more(&mut out, f);
    }

    let u = &review.unconfirmed_facts;
    if u.total > 0 {
        let _ = writeln!(
            out,
            "\nfacts not confirmed for {FACT_CONFIRMED_DAYS} days ({}): check each again and \
             record the result with --kind fact --supersedes <id>, or retract it",
            u.total
        );
        for e in &u.items {
            review_entry(&mut out, e, "  ");
        }
        more(&mut out, u);
    }

    let s = &review.similar_tags;
    if s.total > 0 {
        let _ = writeln!(
            out,
            "\nsimilar tags ({}): prefer the more used one from now on",
            s.total
        );
        for pair in &s.items {
            let _ = writeln!(
                out,
                "  {} ({})  ~  {} ({})",
                pair.more_used.tag, pair.more_used.count, pair.less_used.tag, pair.less_used.count
            );
        }
        more(&mut out, s);
    }

    let t = &review.single_use_tags;
    if t.total > 0 {
        let _ = writeln!(out, "\nsingle-use tags ({})", t.total);
        let width = t.items.iter().map(|x| x.tag.len()).max().unwrap_or(0);
        for tag in &t.items {
            let _ = writeln!(out, "  {:width$}  on m#{}", tag.tag, tag.entry_id);
        }
        more(&mut out, t);
    }

    let u = &review.untagged;
    if u.total > 0 {
        let _ = writeln!(out, "\nactive entries without tags ({})", u.total);
        for e in &u.items {
            review_entry(&mut out, e, "  ");
        }
        more(&mut out, u);
    }

    if s.total + t.total + u.total > 0 {
        out.push_str(
            "\ntags are immutable: fixing one entry's tags means superseding it with a new entry\n",
        );
    }

    let q = &review.empty_searches;
    if q.total > 0 {
        let _ = writeln!(
            out,
            "\nsearches that found nothing ({}): what memory lacks, or words agents do not \
             find it by",
            q.total
        );
        let width = q
            .items
            .iter()
            .map(|x| x.query.chars().count())
            .max()
            .unwrap_or(0)
            + 2;
        for search in &q.items {
            let _ = writeln!(
                out,
                "  {:width$}  {} times, last {}",
                format!("\"{}\"", search.query),
                search.times,
                date(search.last_ms)
            );
        }
        more(&mut out, q);
    }

    let n = &review.unused;
    if n.total > 0 {
        let _ = writeln!(
            out,
            "\nunused entries ({}): no search returned them and no one read them in {} days",
            n.total, review.unused_after_days
        );
        for e in &n.items {
            review_entry(&mut out, e, "  ");
        }
        more(&mut out, n);
    }
    if let Some(age) = review.log_age_days
        && age < review.unused_after_days
    {
        let _ = writeln!(
            out,
            "\nunused entries are listed once the usage log is {} days old; it is {age} now",
            review.unused_after_days
        );
    }
    out
}

fn review_entry(out: &mut String, e: &ReviewEntry, indent: &str) {
    let _ = writeln!(
        out,
        "{indent}m#{}  {}  {}  {}d  {}",
        e.id, e.kind, e.owner, e.age_days, e.summary
    );
}

fn more<T>(out: &mut String, section: &Section<T>) {
    if section.total > section.items.len() {
        let _ = writeln!(
            out,
            "  ... and {} more; raise --limit to see them",
            section.total - section.items.len()
        );
    }
}

/// `n` with the form of the noun that agrees with it: `1 session`,
/// `0 sessions`, `2 sessions`.
fn count(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `part` as a whole percentage of `whole`, which must not be zero.
fn percent(part: i64, whole: i64) -> String {
    format!("{}%", (part * 100 + whole / 2) / whole)
}

/// `line` cut to `width` characters, the cut marked with `...`.
fn cut(line: &str, width: usize) -> String {
    if line.chars().count() <= width {
        return line.to_owned();
    }
    let kept: String = line.chars().take(width - 3).collect();
    format!("{}...", kept.trim_end())
}

fn client_label(client: &str) -> &str {
    match client {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        other => other,
    }
}

/// What one session is for a client whose share `stat` shows.
fn client_unit(client: &str) -> &'static str {
    match client {
        "claude-code" => "per run",
        "pi" => "per conversation",
        _ => "per server process, unverified",
    }
}

fn date(ms: i64) -> String {
    format_utc(ms)[..10].to_owned()
}

fn size(bytes: u64) -> String {
    const KB: u64 = 1024;
    match bytes {
        b if b < KB => format!("{b} B"),
        b if b < KB * KB => format!("{:.1} KB", b as f64 / KB as f64),
        b => format!("{:.1} MB", b as f64 / (KB * KB) as f64),
    }
}

pub fn groups(groups: &[Group]) -> String {
    if groups.is_empty() {
        return "no groups\n".to_owned();
    }
    let mut out = String::new();
    for group in groups {
        let _ = writeln!(out, "{}: {}", group.name, group.members.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use munin::{KindCounts, Owner, OwnerStat, ReadCount, TagCount, Usage, WeekCount};

    const FIRST: i64 = 20_000 * DAY_MS;

    fn sample() -> Stat {
        let recorded = [0, 0, 0, 0, 0, 0, 3, 12];
        let weeks = (0..8)
            .map(|i| WeekCount {
                start_ms: FIRST + i as i64 * 7 * DAY_MS,
                recorded: recorded[i],
            })
            .collect();
        let owners = (0..12)
            .map(|i| OwnerStat {
                owner: Owner::Project(format!("p{i:02}")),
                active: 20 - i,
                newest_ms: FIRST + 50 * DAY_MS,
            })
            .collect();
        Stat {
            oldest_ms: Some(FIRST + 43 * DAY_MS),
            newest_ms: Some(FIRST + 55 * DAY_MS),
            active: 180,
            superseded: 4,
            retracted: 1,
            kinds: KindCounts {
                fact: 12,
                ..KindCounts::default()
            },
            decaying: 10,
            fading: 2,
            half_life_days: 30.0,
            unconfirmed_facts: 3,
            recorded_today: 5,
            weeks,
            tags_in_use: 7,
            single_use_tags: 2,
            untagged: 1,
            top_tags: vec![TagCount {
                tag: "cli".to_owned(),
                count: 9,
            }],
            owners,
            usage: Usage {
                looked_since_ms: Some(FIRST + 50 * DAY_MS),
                shares: vec![
                    ClientShare {
                        client: "claude-code".to_owned(),
                        sessions: 17,
                        looked: 8,
                        aborted: 1,
                    },
                    ClientShare {
                        client: "zed".to_owned(),
                        sessions: 6,
                        looked: 2,
                        aborted: 0,
                    },
                ],
                conversations: vec![ClientConversations {
                    client: "codex".to_owned(),
                    looked: 1,
                }],
                searches: 40,
                empty_searches: 6,
                read_entries: 18,
                most_read: vec![
                    ReadCount {
                        id: 387,
                        summary: "word ".repeat(30),
                        reads: 12,
                    },
                    ReadCount {
                        id: 4,
                        summary: "short".to_owned(),
                        reads: 2,
                    },
                ],
            },
        }
    }

    #[test]
    fn stat_lays_out_every_section() {
        let out = stat(&sample(), "all projects and groups", 2048);
        let day = |n: i64| date(FIRST + n * DAY_MS);
        for line in [
            format!("span      {} .. {}, 13 days\n", day(43), day(55)),
            "recorded  5 today, 12 in the last 7 days\n".to_owned(),
            "fading    2 of 10 bugfix and note entries older than one half-life (30 days)\n"
                .to_owned(),
            "facts     3 of 12 facts not confirmed for 90 days\n".to_owned(),
            "tags      7 in use, 2 used once, 1 active entry untagged\n".to_owned(),
            "recorded per 7 days (UTC), the last ending today, from the first entry\n".to_owned(),
            format!("  {} .. {}     3  ##########\n", day(42), day(48)),
            "  owner          active  newest\n".to_owned(),
            format!("  project p09        11  {}\n", day(50)),
            "  2 more owners      19\n".to_owned(),
            format!(
                "  looked     since {}, per client: search, list or get\n",
                day(50)
            ),
            "    Claude Code (per run)                 8 of 17 sessions (47%), \
             1 with no end recorded, idle 30+ min\n"
                .to_owned(),
            "    zed (per server process, unverified)  2 of 6 sessions (33%)\n".to_owned(),
            "    Codex (per conversation)              1 conversation that looked\n".to_owned(),
            "  searches   last 8 weeks: 40, 6 found nothing (15%)\n".to_owned(),
            "  read       last 8 weeks: 18 of 180 active entries with get (10%)\n".to_owned(),
            "    m#4     2x  short\n".to_owned(),
        ] {
            assert!(out.contains(&line), "missing {line:?} in\n{out}");
        }
        assert!(
            !out.contains(&day(0)),
            "weeks before the first entry\n{out}"
        );
        assert!(!out.contains("project p10"), "{out}");
        let long = out.lines().find(|l| l.contains("m#387")).unwrap();
        assert_eq!(long.chars().count(), LINE_WIDTH);
        assert!(long.starts_with("    m#387  12x  word word") && long.ends_with("..."));
    }

    #[test]
    fn stat_without_a_log_or_a_tail() {
        let mut sample = sample();
        sample.oldest_ms = Some(FIRST - DAY_MS);
        sample.owners.truncate(11);
        sample.usage = Usage::default();
        let out = stat(&sample, "all projects and groups", 2048);
        assert!(out.contains(&format!("  {} .. ", date(FIRST))), "{out}");
        assert!(!out.contains("from the first entry"), "{out}");
        assert!(
            out.contains("project p10") && !out.contains("more owner"),
            "{out}"
        );
        assert!(
            out.ends_with("\nusage log (last 8 weeks): nothing logged yet\n"),
            "{out}"
        );
    }

    #[test]
    fn count_agrees_with_the_number() {
        assert_eq!(count(1, "session", "sessions"), "1 session");
        assert_eq!(count(0, "session", "sessions"), "0 sessions");
        assert_eq!(count(2, "time", "times"), "2 times");
    }

    #[test]
    fn percent_rounds_to_whole() {
        assert_eq!(percent(8, 17), "47%");
        assert_eq!(percent(1, 200), "1%");
        assert_eq!(percent(0, 3), "0%");
    }

    #[test]
    fn cut_marks_the_cut() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("exactly 10", 10), "exactly 10");
        assert_eq!(cut("one two three", 10), "one two...");
        assert_eq!(cut("one two  three", 11), "one two...");
    }
}
