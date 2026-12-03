use munin::{Kind, LoggedRead, NewEntry, ReadKind, ReadSource, Scope, Store};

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

#[test]
fn empty_project() {
    let store = Store::open_in_memory().unwrap();
    let review = store.review(Some("scry"), None, None, NOW).unwrap();
    assert_eq!(review.duplicates.total, 0);
    assert_eq!(review.fading.total, 0);
    assert_eq!(review.similar_tags.total, 0);
    assert_eq!(review.single_use_tags.total, 0);
    assert_eq!(review.untagged.total, 0);
}

// Check that a fact counts as unconfirmed once it is older than 90 days, that
// recording it again with supersedes confirms it, and that other kinds and
// other projects stay out of the section and of the stat line.
#[test]
fn facts_not_confirmed_for_90_days() {
    let mut store = Store::open_in_memory().unwrap();
    let mut add = |project: &str, kind: Kind, summary: &str, age_days: i64| {
        store
            .append(&entry(project, kind, summary, &[]), NOW - age_days * DAY)
            .unwrap()
    };
    let oldest = add("scry", Kind::Fact, "bench reads 400 MB/s", 200);
    let old = add("scry", Kind::Fact, "wal checkpoint takes 40 ms", 120);
    add("scry", Kind::Fact, "index build takes 3 s", 89);
    add("scry", Kind::Decision, "use wal", 300);
    add("other", Kind::Fact, "other bench", 300);
    let confirmed = NewEntry {
        supersedes: Some(oldest),
        ..entry("scry", Kind::Fact, "bench reads 410 MB/s", &[])
    };
    store.append(&confirmed, NOW - 10 * DAY).unwrap();

    let review = store.review(Some("scry"), None, None, NOW).unwrap();
    let ids: Vec<i64> = review
        .unconfirmed_facts
        .items
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, vec![old], "the replaced fact counts from its new date");
    assert_eq!(review.unconfirmed_facts.items[0].age_days, 120);

    let stat = store.stat(Some("scry"), None, NOW).unwrap();
    assert_eq!((stat.kinds.fact, stat.unconfirmed_facts), (3, 1));
}

// Check every section on one project: inactive entries and other projects
// stay out, and each section keeps its order.
#[test]
fn finds_each_kind_of_item() {
    let mut store = Store::open_in_memory().unwrap();
    let first = store
        .append(
            &entry(
                "scry",
                Kind::Decision,
                "Retry failed uploads three times",
                &["retry", "hooks"],
            ),
            NOW - 10 * DAY,
        )
        .unwrap();
    let second = store
        .append(
            &entry(
                "scry",
                Kind::Note,
                "retry failed uploads five times",
                &["retry", "hook"],
            ),
            NOW - 2 * DAY,
        )
        .unwrap();
    let stale = store
        .append(
            &entry("scry", Kind::Bugfix, "lock timeout", &[]),
            NOW - 45 * DAY,
        )
        .unwrap();
    let older = store
        .append(
            &entry("scry", Kind::Note, "slow ci runner", &["ci"]),
            NOW - 90 * DAY,
        )
        .unwrap();
    store
        .append(
            &entry("scry", Kind::Decision, "old rule", &[]),
            NOW - 200 * DAY,
        )
        .unwrap();
    let wrong = store
        .append(
            &entry(
                "scry",
                Kind::Note,
                "retry failed uploads five times",
                &["x"],
            ),
            NOW,
        )
        .unwrap();
    store.retract(wrong, "duplicate", NOW).unwrap();
    store
        .append(
            &entry("other", Kind::Note, "retry failed uploads three times", &[]),
            NOW,
        )
        .unwrap();

    let review = store.review(Some("scry"), None, None, NOW).unwrap();

    assert_eq!(review.duplicates.total, 1);
    let pair = &review.duplicates.items[0];
    assert_eq!((pair.newer.id, pair.older.id), (second, first));
    assert!((pair.similarity - 4.0 / 6.0).abs() < 1e-12);

    let fading: Vec<i64> = review.fading.items.iter().map(|e| e.id).collect();
    assert_eq!(
        fading,
        vec![older, stale],
        "oldest first, durable kinds never fade"
    );
    assert_eq!(review.fading.items[0].age_days, 90);

    assert_eq!(review.similar_tags.total, 1);
    let tags = &review.similar_tags.items[0];
    assert_eq!(
        (tags.more_used.tag.as_str(), tags.less_used.tag.as_str()),
        ("hook", "hooks")
    );

    let single: Vec<(&str, i64)> = review
        .single_use_tags
        .items
        .iter()
        .map(|t| (t.tag.as_str(), t.entry_id))
        .collect();
    assert_eq!(
        single,
        vec![("ci", older), ("hook", second), ("hooks", first)]
    );

    let untagged: Vec<i64> = review.untagged.items.iter().map(|e| e.id).collect();
    assert_eq!(untagged.len(), 2);
    assert_eq!(untagged[0], stale, "newest first");
}

#[test]
fn limit_caps_items_not_totals() {
    let mut store = Store::open_in_memory().unwrap();
    for i in 0..5 {
        store
            .append(
                &entry("scry", Kind::Note, &format!("untagged {i}"), &[]),
                NOW - i,
            )
            .unwrap();
    }
    let review = store.review(Some("scry"), None, Some(2), NOW).unwrap();
    assert_eq!(review.untagged.total, 5);
    assert_eq!(review.untagged.items.len(), 2);

    for bad in [0, 201] {
        let err = store
            .review(Some("scry"), None, Some(bad), NOW)
            .unwrap_err();
        assert!(err.to_string().contains("limit"), "{err}");
    }
}

#[test]
fn scope_all_needs_no_project() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .append(&entry("a", Kind::Note, "same words here", &[]), NOW - 1)
        .unwrap();
    store
        .append(&entry("b", Kind::Note, "same words here", &[]), NOW)
        .unwrap();
    let review = store.review(None, Some(&Scope::All), None, NOW).unwrap();
    assert_eq!(
        review.duplicates.total, 1,
        "duplicates are found across projects"
    );
    assert_eq!(review.untagged.total, 2);
}

fn search<'a>(query: &'a str, hits: &'a [i64]) -> LoggedRead<'a> {
    LoggedRead {
        session: None,
        source: ReadSource::Cli,
        kind: ReadKind::Search,
        query: Some(query),
        project: Some("scry"),
        results: hits.len(),
        hits,
        conversation: None,
    }
}

// Check that searches that found nothing are grouped by query, most
// frequent first, and that old ones and other projects' stay out.
#[test]
fn empty_searches_by_query() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .append(&entry("scry", Kind::Note, "wal mode", &["db"]), NOW)
        .unwrap();
    store.record_read(&search("kafka", &[]), NOW - 3).unwrap();
    store.record_read(&search("redis", &[]), NOW - 2).unwrap();
    store.record_read(&search("kafka", &[]), NOW - 1).unwrap();
    store.record_read(&search("wal", &[a]), NOW).unwrap();
    store
        .record_read(&search("ancient", &[]), NOW - 100 * DAY)
        .unwrap();
    store
        .record_read(
            &LoggedRead {
                project: Some("other"),
                ..search("elsewhere", &[])
            },
            NOW,
        )
        .unwrap();

    let review = store.review(Some("scry"), None, None, NOW).unwrap();
    let found: Vec<(&str, i64, i64)> = review
        .empty_searches
        .items
        .iter()
        .map(|s| (s.query.as_str(), s.times, s.last_ms))
        .collect();
    assert_eq!(found, vec![("kafka", 2, NOW - 1), ("redis", 1, NOW - 2)]);
}

// Check that unused entries wait until the log covers two half-lives, and
// then list old entries that nothing returned or read within them.
#[test]
fn unused_entries_once_the_log_is_old_enough() {
    let mut store = Store::open_in_memory().unwrap();
    let read = store
        .append(
            &entry("scry", Kind::Decision, "read lately", &["x"]),
            NOW - 90 * DAY,
        )
        .unwrap();
    let unused = store
        .append(
            &entry("scry", Kind::Decision, "never read", &["x"]),
            NOW - 80 * DAY,
        )
        .unwrap();
    let stale = store
        .append(
            &entry("scry", Kind::Decision, "read long ago", &["x"]),
            NOW - 85 * DAY,
        )
        .unwrap();
    store
        .append(
            &entry("scry", Kind::Decision, "too new", &["x"]),
            NOW - 10 * DAY,
        )
        .unwrap();

    store
        .record_read(&search("long ago", &[stale]), NOW - 70 * DAY)
        .unwrap();
    let young = store
        .review(Some("scry"), None, None, NOW - 60 * DAY)
        .unwrap();
    assert_eq!(young.unused.total, 0, "the log is 10 days old");
    assert_eq!(young.log_age_days, Some(10));
    assert_eq!(young.unused_after_days, 60);

    store
        .record_read(&search("lately", &[read]), NOW - DAY)
        .unwrap();
    let review = store.review(Some("scry"), None, None, NOW).unwrap();
    let ids: Vec<i64> = review.unused.items.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![stale, unused], "oldest first");
    assert_eq!(review.log_age_days, Some(70));

    let empty = Store::open_in_memory().unwrap();
    let review = empty.review(Some("scry"), None, None, NOW).unwrap();
    assert_eq!(review.log_age_days, None);
}
