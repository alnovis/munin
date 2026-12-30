use munin::model::normalize_tags;
use munin::{EventKind, Kind, NewEntry, Owner, Scope, SearchQuery, Status, Store};

const DAY: i64 = 86_400_000;

fn entry(project: &str, summary: String) -> NewEntry {
    NewEntry {
        project: project.into(),
        group: None,
        kind: Kind::Note,
        summary,
        body: String::new(),
        tags: Vec::new(),
        supersedes: None,
    }
}

fn query() -> SearchQuery {
    SearchQuery {
        text: "wal".into(),
        project: Some("app".into()),
        scope: None,
        include_inactive: false,
        deep_history: false,
        limit: Some(15),
    }
}

// Exhaust all short sequences of replacement, retraction and rejected
// foreign writes. Compare each prefix with an independent history.
#[test]
fn history_matches_operations() {
    for mut sequence in 0..3_usize.pow(4) {
        let mut db = Store::open_in_memory().unwrap();
        let mut ids = vec![db.append(&entry("app", "wal 0".into()), 0).unwrap()];
        let mut active = true;
        for step in 1..=4 {
            let last = *ids.last().unwrap();
            let operation = sequence % 3;
            sequence /= 3;
            if operation == 0 {
                assert_eq!(db.retract(last, "wrong", step).is_ok(), active);
                active = false;
            } else {
                let owner = if operation == 1 { "app" } else { "other" };
                let result = db.append(
                    &NewEntry {
                        supersedes: Some(last),
                        ..entry(owner, format!("wal {}", ids.len()))
                    },
                    step,
                );
                if active && operation == 1 {
                    ids.push(result.unwrap());
                } else {
                    assert!(result.is_err());
                }
            }
            for (i, &id) in ids.iter().enumerate() {
                let e = db.get(id).unwrap();
                assert_eq!(e.summary, format!("wal {i}"));
                assert_eq!(e.supersedes, i.checked_sub(1).map(|p| ids[p]));
                assert_eq!(e.superseded_by, ids.get(i + 1).copied());
                if let Some(&next) = ids.get(i + 1) {
                    assert_eq!(e.status, Status::Superseded);
                    assert_eq!(e.events.len(), 1);
                    assert_eq!(e.events[0].kind, EventKind::Superseded);
                    assert_eq!(e.events[0].related, Some(next));
                } else if active {
                    assert_eq!(e.status, Status::Active);
                    assert!(e.events.is_empty());
                } else {
                    assert_eq!(e.status, Status::Retracted);
                    assert_eq!(e.events.len(), 1);
                    assert_eq!(e.events[0].kind, EventKind::Retracted);
                }
            }
            let mut all = query();
            all.scope = Some(Scope::All);
            assert_eq!(db.search(&all, step).unwrap().len(), usize::from(active));
            all.include_inactive = true;
            assert_eq!(db.search(&all, step).unwrap().len(), ids.len());
        }
    }
}

#[test]
fn scope_and_limit_preserve_ranked_prefixes() {
    let mut db = Store::open_in_memory().unwrap();
    db.add_members("team", &["app".into(), "peer".into()])
        .unwrap();
    for i in 0..20 {
        for p in ["app", "peer", "remote"] {
            db.append(&entry(p, "wal".into()), (19 - i) * DAY).unwrap();
        }
    }
    for (scope, owners) in [
        (Some(Scope::Project), vec!["app"]),
        (None, vec!["app", "peer"]),
        (Some(Scope::Group(Some("team".into()))), vec!["app", "peer"]),
        (Some(Scope::All), vec!["app", "peer", "remote"]),
    ] {
        let mut q = SearchQuery { scope, ..query() };
        let ranked = db.search(&q, 20 * DAY).unwrap();
        assert_eq!(ranked.len(), 15);
        assert!(
            ranked
                .iter()
                .all(|c| matches!(&c.owner,Owner::Project(p) if owners.contains(&p.as_str())))
        );
        assert_eq!(ranked[0].age_days, 1);
        assert!(ranked.windows(2).all(|p| p[0].age_days <= p[1].age_days));
        for limit in 1..=15 {
            q.limit = Some(limit);
            assert_eq!(db.search(&q, 20 * DAY).unwrap(), ranked[..limit]);
        }
    }
}

#[test]
fn decay_is_monotone_and_deep_history_is_stable() {
    for kind in [
        Kind::Note,
        Kind::Bugfix,
        Kind::Decision,
        Kind::Architecture,
        Kind::Howto,
        Kind::Fact,
    ] {
        let mut db = Store::open_in_memory().unwrap();
        db.append(
            &NewEntry {
                kind,
                ..entry("app", "wal".into())
            },
            0,
        )
        .unwrap();
        let fresh = db.search(&query(), 0).unwrap()[0].score;
        let mut previous = fresh;
        for day in [1, 7, 29, 30, 31, 60, 90, 365] {
            let score = db.search(&query(), day * DAY).unwrap()[0].score;
            if matches!(kind, Kind::Bugfix | Kind::Note) {
                assert!(score < previous && score > 0.0);
            } else {
                assert_eq!(score, fresh);
            }
            let deep = SearchQuery {
                deep_history: true,
                ..query()
            };
            assert_eq!(db.search(&deep, day * DAY).unwrap()[0].score, fresh);
            previous = score;
        }
    }
}

#[test]
fn tag_normalization_is_idempotent() {
    let alphabet = ["X", " x ", "A-B", "A_B", "@org/pkg", "9", "test", "y"];
    for mask in 0..1 << alphabet.len() {
        let tags: Vec<_> = alphabet
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, s)| s.to_string())
            .collect();
        let distinct = tags.len() - usize::from(mask & 3 == 3);
        let result = normalize_tags(&tags);
        if distinct > 6 {
            assert!(result.is_err());
        } else {
            let normalized = result.unwrap();
            assert_eq!(normalized.len(), distinct);
            assert_eq!(normalize_tags(&normalized).unwrap(), normalized);
        }
    }
}
