use munin::{Kind, NewEntry, Scope, Store};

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
