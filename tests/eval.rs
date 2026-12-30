use std::collections::BTreeSet;
use std::time::Instant;

use munin::{NewEntry, Owner, Scope, SearchQuery, Status, Store};
use serde::Deserialize;

const NOW: i64 = 1_800_000_000_000;
const K: usize = 5;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Corpus {
    entries: Vec<Seed>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seed {
    project: String,
    summary: String,
    kind: String,
    age: i64,
    supersedes: Option<i64>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    retracted: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    query: String,
    relevant: Vec<i64>,
    #[serde(default)]
    deep: bool,
    #[serde(default)]
    local: bool,
}

fn scores(ids: &[i64], relevant: &[i64]) -> [f64; 3] {
    let hits = ids.iter().filter(|id| relevant.contains(id)).count() as f64;
    let rr = ids
        .iter()
        .position(|id| relevant.contains(id))
        .map_or(0.0, |i| 1.0 / (i + 1) as f64);
    [hits / K as f64, hits / relevant.len() as f64, rr]
}

#[test]
fn scoring_counts_empty_slots_and_misses() {
    assert_eq!(scores(&[1, 2, 3], &[2, 4]), [0.2, 0.5, 0.5]);
    assert_eq!(scores(&[], &[1]), [0.0; 3]);
}

#[test]
fn retrieval_baseline() {
    let corpus: Corpus = serde_json::from_str(include_str!("../eval/cases.json")).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    store
        .add_members("team", &["app".into(), "peer".into()])
        .unwrap();
    for (i, seed) in corpus.entries.into_iter().enumerate() {
        let id = store
            .append(
                &NewEntry {
                    project: seed.project,
                    group: None,
                    kind: seed.kind.parse().unwrap(),
                    summary: seed.summary,
                    body: String::new(),
                    tags: seed.tags,
                    supersedes: seed.supersedes,
                },
                NOW - seed.age * 86_400_000,
            )
            .unwrap();
        assert_eq!(id, i as i64 + 1);
        if seed.retracted {
            store.retract(id, "obsolete", NOW).unwrap();
        }
    }

    let mut total = [0.0; 3];
    let mut bytes = 0;
    let mut names = BTreeSet::new();
    let mut report = String::new();
    let mut elapsed = std::time::Duration::ZERO;
    for case in &corpus.cases {
        assert!(names.insert(&case.name));
        assert!(!case.relevant.is_empty());
        assert_eq!(
            case.relevant.iter().collect::<BTreeSet<_>>().len(),
            case.relevant.len()
        );
        let visible = |owner: &Owner| matches!(owner, Owner::Project(p) if p == "app" || (!case.local && p == "peer"));
        for &id in &case.relevant {
            let e = store.get(id).unwrap();
            assert!(
                visible(&e.owner) && e.status == Status::Active,
                "bad label {}: {id}",
                case.name
            );
        }
        let query = SearchQuery {
            text: case.query.clone(),
            project: Some("app".into()),
            scope: case.local.then_some(Scope::Project),
            include_inactive: false,
            deep_history: case.deep,
            limit: Some(K),
        };
        let start = Instant::now();
        let cards = store.search(&query, NOW).unwrap();
        elapsed += start.elapsed();
        assert!(cards.len() <= K);
        let ids: Vec<_> = cards.iter().map(|card| card.id).collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
        for card in &cards {
            let entry = store.get(card.id).unwrap();
            assert!(
                visible(&entry.owner) && entry.status == Status::Active,
                "{}: {}",
                case.name,
                card.id
            );
        }
        bytes += serde_json::to_vec(&cards).unwrap().len();
        let metrics = scores(&ids, &case.relevant);
        for (sum, value) in total.iter_mut().zip(metrics) {
            *sum += value;
        }
        report.push_str(&format!("{} {ids:?}\n", case.name));
    }
    assert!(!names.is_empty());
    let [precision, recall, mrr] = total.map(|s| s / names.len() as f64);
    report.push_str(&format!(
        "P@5 {precision:.4} R@5 {recall:.4} MRR@5 {mrr:.4} scope violations 0\n"
    ));
    println!(
        "{report}{} JSON bytes, {:?} for {} searches",
        bytes,
        elapsed,
        names.len()
    );
    assert_eq!(
        report,
        include_str!("../eval/baseline.txt"),
        "review changes to ranked results"
    );
}
