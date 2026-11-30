use munin::time::week_start_ms;
use munin::{
    ClientSessions, Kind, KindCounts, LoggedRead, NewEntry, Owner, ReadKind, ReadSource, Scope,
    Store, TagCount,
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
    assert_eq!(stat.weeks[7].start_ms, week_start_ms(NOW));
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
            .find(|w| w.start_ms == week_start_ms(at))
            .unwrap()
            .recorded
    };
    assert_eq!(week_of(NOW - 40 * DAY), 1);
    assert_eq!(
        week_of(NOW),
        1 + u64::from(week_start_ms(NOW - DAY) == week_start_ms(NOW))
    );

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
    }
}

// Check the usage part of stat: sessions by client with those that searched,
// searches that found nothing, the most read entries, and that reads from
// another project or before the window stay out.
#[test]
fn usage_from_the_log() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .append(&entry("scry", Kind::Decision, "retry", &[]), NOW)
        .unwrap();
    let b = store
        .append(&entry("scry", Kind::Note, "flaky", &[]), NOW)
        .unwrap();

    let searched = store
        .start_session(Some("claude-code"), Some("scry"), NOW)
        .unwrap();
    store
        .start_session(Some("claude-code"), Some("scry"), NOW)
        .unwrap();
    store.start_session(None, Some("scry"), NOW).unwrap();
    store
        .start_session(Some("codex"), Some("other"), NOW)
        .unwrap();
    let old = store
        .start_session(Some("cursor"), Some("scry"), NOW - 100 * DAY)
        .unwrap();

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

    let usage = store.stat(Some("scry"), None, NOW).unwrap().usage;
    assert_eq!(
        usage.sessions,
        vec![
            ClientSessions {
                client: Some("claude-code".to_owned()),
                sessions: 2,
                searched: 1
            },
            ClientSessions {
                client: None,
                sessions: 1,
                searched: 0
            },
        ]
    );
    assert_eq!((usage.searches, usage.empty_searches), (3, 2));
    let read: Vec<(i64, i64)> = usage.most_read.iter().map(|r| (r.id, r.reads)).collect();
    assert_eq!(read, vec![(b, 2), (a, 1)]);

    let all = store.stat(None, Some(&Scope::All), NOW).unwrap().usage;
    assert_eq!(all.sessions.len(), 3, "codex comes in, cursor is too old");
    assert_eq!(all.most_read[0].reads, 2);
}
