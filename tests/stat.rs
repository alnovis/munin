use munin::time::day_start_ms;
use munin::{
    ClientConversations, ClientShare, Kind, KindCounts, LoggedRead, NewEntry, Owner, ReadKind,
    ReadSource, Scope, SessionStart, Store, TagCount,
};

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

fn entry(project: &str, kind: Kind, summary: &str, tags: &[&str]) -> NewEntry {
    NewEntry {
        project: project.to_owned(),
        group: None,
        kind,
        summary: summary.to_owned(),
        body: String::new(),
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        supersedes: None,
    }
}

fn tag(tag: &str, count: i64) -> TagCount {
    TagCount {
        tag: tag.to_owned(),
        count,
    }
}

#[test]
fn empty_project() {
    let store = Store::open_in_memory().unwrap();
    let stat = store.stat(Some("scry"), None, NOW).unwrap();
    assert_eq!((stat.oldest_ms, stat.newest_ms), (None, None));
    assert_eq!((stat.active, stat.superseded, stat.retracted), (0, 0, 0));
    assert_eq!(stat.kinds, KindCounts::default());
    assert_eq!((stat.decaying, stat.fading), (0, 0));
    assert_eq!(stat.weeks.len(), 8);
    assert!(stat.weeks.iter().all(|w| w.recorded == 0));
    assert_eq!(stat.weeks[7].start_ms, day_start_ms(NOW) - 6 * DAY);
    assert_eq!(stat.recorded_today, 0);
    assert_eq!(
        (stat.tags_in_use, stat.single_use_tags, stat.untagged),
        (0, 0, 0)
    );
    assert!(stat.top_tags.is_empty() && stat.owners.is_empty());
}

// Check statuses, kinds, fading, weekly counts and tags in project scope,
// with another project's entries left out.
#[test]
fn counts_in_project_scope() {
    let mut store = Store::open_in_memory().unwrap();
    let old = store
        .append(
            &entry(
                "scry",
                Kind::Decision,
                "retry three times",
                &["retry", "net"],
            ),
            NOW - 70 * DAY,
        )
        .unwrap();
    store
        .append(
            &NewEntry {
                supersedes: Some(old),
                ..entry(
                    "scry",
                    Kind::Decision,
                    "retry five times",
                    &["retry", "net"],
                )
            },
            NOW - 8 * DAY,
        )
        .unwrap();
    store
        .append(
            &entry("scry", Kind::Note, "slow ci", &["ci"]),
            NOW - 40 * DAY,
        )
        .unwrap();
    store
        .append(&entry("scry", Kind::Bugfix, "flaky test", &[]), NOW - DAY)
        .unwrap();
    let wrong = store
        .append(&entry("scry", Kind::Note, "myth", &["retry"]), NOW)
        .unwrap();
    store.retract(wrong, "not true", NOW).unwrap();
    store
        .append(
            &entry("other", Kind::Note, "elsewhere", &["x"]),
            NOW - 90 * DAY,
        )
        .unwrap();

    let stat = store.stat(Some("scry"), None, NOW).unwrap();
    assert_eq!(
        (stat.oldest_ms, stat.newest_ms),
        (Some(NOW - 70 * DAY), Some(NOW))
    );
    assert_eq!((stat.active, stat.superseded, stat.retracted), (3, 1, 1));
    assert_eq!(
        stat.kinds,
        KindCounts {
            decision: 1,
            bugfix: 1,
            note: 1,
            ..KindCounts::default()
        }
    );
    assert_eq!(
        (stat.decaying, stat.fading),
        (2, 1),
        "only the 40-day note fades"
    );

    let recorded: u64 = stat.weeks.iter().map(|w| w.recorded).sum();
    assert_eq!(recorded, 4, "the 70-day decision is older than 8 weeks");
    let week_of = |at: i64| {
        stat.weeks
            .iter()
            .find(|w| w.start_ms <= at && at < w.start_ms + 7 * DAY)
            .unwrap()
            .recorded
    };
    assert_eq!(week_of(NOW - 40 * DAY), 1);
    assert_eq!(week_of(NOW), 2, "the last 7 days end with today");
    assert_eq!(stat.recorded_today, 1, "yesterday's bugfix is not today's");

    assert_eq!(
        (stat.tags_in_use, stat.single_use_tags, stat.untagged),
        (3, 3, 1)
    );
    assert_eq!(
        stat.top_tags,
        vec![tag("ci", 1), tag("net", 1), tag("retry", 1)]
    );
    assert!(stat.owners.is_empty());
}

// Check that a group scope lists every owner with active entries, most
// entries first, and that the top tags are ordered by use.
#[test]
fn owners_in_group_scope() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .add_members("platform", &["billing".to_owned(), "auth".to_owned()])
        .unwrap();
    for (i, summary) in ["one", "two", "three"].into_iter().enumerate() {
        store
            .append(
                &entry("billing", Kind::Note, summary, &["sql"]),
                NOW - i as i64,
            )
            .unwrap();
    }
    store
        .append(
            &entry("auth", Kind::Decision, "tokens", &["sql", "jwt"]),
            NOW - 5,
        )
        .unwrap();
    store
        .append(
            &NewEntry {
                group: Some("platform".to_owned()),
                ..entry("auth", Kind::Decision, "one database", &[])
            },
            NOW - 9,
        )
        .unwrap();
    store
        .append(&entry("lonely", Kind::Note, "outside", &[]), NOW)
        .unwrap();

    let stat = store
        .stat(Some("billing"), Some(&Scope::Group(None)), NOW)
        .unwrap();
    assert_eq!(stat.active, 5);
    let owners: Vec<(Owner, i64, i64)> = stat
        .owners
        .iter()
        .map(|o| (o.owner.clone(), o.active, o.newest_ms))
        .collect();
    assert_eq!(
        owners,
        vec![
            (Owner::Project("billing".to_owned()), 3, NOW),
            (Owner::Project("auth".to_owned()), 1, NOW - 5),
            (Owner::Group("platform".to_owned()), 1, NOW - 9),
        ]
    );
    assert_eq!(stat.top_tags, vec![tag("sql", 4), tag("jwt", 1)]);

    let all = store.stat(None, Some(&Scope::All), NOW).unwrap();
    assert_eq!(all.active, 6);
    assert_eq!(all.owners.len(), 4);
}

fn session(store: &mut Store, client: Option<&str>, project: &str, at: i64) -> i64 {
    let start = SessionStart {
        project: Some(project),
        ..SessionStart::default()
    };
    let id = store.start_session(&start, at).unwrap();
    if let Some(client) = client {
        store.set_session_client(id, client).unwrap();
    }
    id
}

fn logged<'a>(
    session: Option<i64>,
    kind: ReadKind,
    project: &'a str,
    results: usize,
    hits: &'a [i64],
) -> LoggedRead<'a> {
    LoggedRead {
        session,
        source: if session.is_some() {
            ReadSource::Mcp
        } else {
            ReadSource::Cli
        },
        kind,
        query: (kind == ReadKind::Search).then_some("words"),
        project: Some(project),
        results,
        hits,
        conversation: None,
    }
}

// Check the usage part of stat: searches that found nothing, the most read
// entries, and that reads from another project or before the window stay
// out.
#[test]
fn usage_from_the_log() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .append(&entry("scry", Kind::Decision, "retry", &[]), NOW)
        .unwrap();
    let b = store
        .append(&entry("scry", Kind::Note, "flaky", &[]), NOW)
        .unwrap();

    let searched = session(&mut store, Some("claude-code"), "scry", NOW);
    session(&mut store, Some("claude-code"), "scry", NOW);
    session(&mut store, None, "scry", NOW);
    session(&mut store, Some("codex"), "other", NOW);
    let old = session(&mut store, Some("cursor"), "scry", NOW - 100 * DAY);

    for read in [
        logged(Some(searched), ReadKind::Search, "scry", 2, &[a, b]),
        logged(Some(searched), ReadKind::Search, "scry", 0, &[]),
        logged(None, ReadKind::Search, "scry", 0, &[]),
        logged(Some(searched), ReadKind::Get, "scry", 1, &[b]),
        logged(None, ReadKind::Get, "scry", 1, &[b]),
        logged(None, ReadKind::Get, "scry", 1, &[a]),
        logged(None, ReadKind::Get, "other", 1, &[a]),
        logged(None, ReadKind::List, "scry", 2, &[]),
    ] {
        store.record_read(&read, NOW).unwrap();
    }
    store
        .record_read(
            &logged(Some(old), ReadKind::Search, "scry", 0, &[]),
            NOW - 100 * DAY,
        )
        .unwrap();
    let stale = store
        .append(&entry("scry", Kind::Note, "stale", &[]), NOW - 100 * DAY)
        .unwrap();
    store
        .record_read(
            &logged(None, ReadKind::Get, "scry", 1, &[stale]),
            NOW - 100 * DAY,
        )
        .unwrap();

    let usage = store.stat(Some("scry"), None, NOW).unwrap().usage;
    assert_eq!((usage.searches, usage.empty_searches), (3, 2));
    let read: Vec<(i64, i64)> = usage.most_read.iter().map(|r| (r.id, r.reads)).collect();
    assert_eq!(read, vec![(b, 2), (a, 1)]);
    assert_eq!(
        usage.read_entries, 2,
        "stale was read before the window only"
    );

    let all = store.stat(None, Some(&Scope::All), NOW).unwrap().usage;
    assert_eq!(all.most_read[0].reads, 2);
}

// A schema 4 session: launcher and client as given, then the first call and
// the end at these offsets from its start, when given.
fn run(
    store: &mut Store,
    who: (Option<&str>, Option<&str>),
    started: i64,
    first_call: Option<i64>,
    ended: Option<i64>,
) -> i64 {
    let start = SessionStart {
        project: Some("scry"),
        launcher: who.0,
        ..SessionStart::default()
    };
    let id = store.start_session(&start, started).unwrap();
    if let Some(client) = who.1 {
        store.set_session_client(id, client).unwrap();
    }
    if let Some(after) = first_call {
        store.set_session_first_call(id, started + after).unwrap();
    }
    if let Some(after) = ended {
        store.end_session(id, started + after).unwrap();
    }
    id
}

// A search over MCP in `session`, with the conversation id the client sent.
fn mcp_search(store: &mut Store, session: i64, conversation: Option<&str>, at: i64) {
    let read = LoggedRead {
        conversation,
        ..logged(Some(session), ReadKind::Search, "scry", 1, &[])
    };
    store.record_read(&read, at).unwrap();
}

// Check how often the agent looked into memory, per client: only closed
// sessions since the migration count, probes and open sessions do not, an
// idle one counts as aborted, command-line searches do not count, a session
// with no launcher goes by the name it reported (codex-mcp-client is Codex),
// and Codex and OpenCode give only the conversations that looked.
#[test]
fn looked_per_client() {
    const MIN: i64 = 60_000;
    let mut store = Store::open_in_memory().unwrap();
    let t0 = munin::time::now_ms();
    let claude = (Some("claude-code"), Some("claude-code"));

    let done = run(&mut store, claude, t0, Some(MIN), Some(10 * MIN));
    mcp_search(&mut store, done, None, t0 + MIN);
    run(&mut store, claude, t0, None, Some(MIN / 2));
    let idle = run(&mut store, claude, t0, None, None);
    let cli = LoggedRead {
        session: Some(idle),
        ..logged(None, ReadKind::Search, "scry", 0, &[])
    };
    store.record_read(&cli, t0 + MIN).unwrap();
    run(&mut store, claude, t0 + 119 * MIN, None, None);
    run(&mut store, claude, t0 - DAY, Some(MIN), Some(2 * MIN));
    run(
        &mut store,
        (Some("pi"), Some("pi")),
        t0,
        None,
        Some(5 * MIN),
    );
    let other = run(&mut store, (None, None), t0, Some(MIN), Some(2 * MIN));
    mcp_search(&mut store, other, None, t0 + MIN);

    let unnamed = run(
        &mut store,
        (None, Some("codex-mcp-client")),
        t0,
        Some(0),
        None,
    );
    mcp_search(&mut store, unnamed, Some("th-1"), t0);
    mcp_search(&mut store, unnamed, Some("th-1"), t0 + 1);
    let codex = run(&mut store, (Some("codex"), None), t0, Some(0), Some(MIN));
    mcp_search(&mut store, codex, Some("th-2"), t0);
    let opencode = run(&mut store, (Some("opencode"), None), t0, Some(0), None);
    mcp_search(&mut store, opencode, Some("ses_a"), t0);

    let usage = store
        .stat(Some("scry"), None, t0 + 120 * MIN)
        .unwrap()
        .usage;
    let since = usage.looked_since_ms.unwrap();
    assert!(since <= t0 && since > t0 - DAY, "{since} vs {t0}");
    assert_eq!(
        usage.shares,
        vec![
            ClientShare {
                client: "claude-code".to_owned(),
                sessions: 2,
                looked: 1,
                aborted: 1
            },
            ClientShare {
                client: "pi".to_owned(),
                sessions: 1,
                looked: 0,
                aborted: 0
            },
            ClientShare {
                client: "unknown".to_owned(),
                sessions: 1,
                looked: 1,
                aborted: 0
            },
        ]
    );
    assert_eq!(
        usage.conversations,
        vec![
            ClientConversations {
                client: "codex".to_owned(),
                looked: 2
            },
            ClientConversations {
                client: "opencode".to_owned(),
                looked: 1
            },
        ]
    );
}

// Check that listing or opening an entry over MCP counts as looking into
// memory like a search does, and that a client counted by conversation is
// listed with zero when it had a session but no conversation looked.
#[test]
fn list_and_get_count_as_looking() {
    const MIN: i64 = 60_000;
    let mut store = Store::open_in_memory().unwrap();
    let t0 = munin::time::now_ms();
    let pi = run(
        &mut store,
        (Some("pi"), Some("pi")),
        t0,
        Some(0),
        Some(5 * MIN),
    );
    store
        .record_read(&logged(Some(pi), ReadKind::Get, "scry", 1, &[]), t0)
        .unwrap();
    let opencode = run(&mut store, (Some("opencode"), None), t0, Some(0), None);
    let list = LoggedRead {
        conversation: Some("ses_a"),
        ..logged(Some(opencode), ReadKind::List, "scry", 3, &[])
    };
    store.record_read(&list, t0).unwrap();
    run(&mut store, (Some("codex"), None), t0, Some(0), Some(MIN));

    let usage = store.stat(Some("scry"), None, t0 + 10 * MIN).unwrap().usage;
    assert_eq!(
        usage.shares,
        vec![ClientShare {
            client: "pi".to_owned(),
            sessions: 1,
            looked: 1,
            aborted: 0
        }]
    );
    assert_eq!(
        usage.conversations,
        vec![
            ClientConversations {
                client: "codex".to_owned(),
                looked: 0
            },
            ClientConversations {
                client: "opencode".to_owned(),
                looked: 1
            },
        ]
    );
}
