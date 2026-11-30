use munin::{Kind, LoggedRead, NewEntry, ReadKind, ReadSource, SessionStart, Store};
use rusqlite::Connection;

const NOW: i64 = 1_800_000_000_000;

fn entry(summary: &str) -> NewEntry {
    NewEntry {
        project: "scry".to_owned(),
        group: None,
        kind: Kind::Note,
        summary: summary.to_owned(),
        body: String::new(),
        tags: Vec::new(),
        supersedes: None,
    }
}

fn read<'a>(kind: ReadKind, query: Option<&'a str>, hits: &'a [i64]) -> LoggedRead<'a> {
    LoggedRead {
        session: None,
        source: ReadSource::Cli,
        kind,
        query,
        project: Some("scry"),
        results: hits.len(),
        hits,
        conversation: None,
    }
}

// Rows of the usage log, read back through a second connection.
fn rows(path: &std::path::Path, sql: &str) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

// Check that sessions, reads and hits are written as the log describes them:
// hits in rank order for a search, one for a get, none for list and brief.
#[test]
fn records_sessions_reads_and_hits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("munin.db");
    let mut store = Store::open(&path).unwrap();
    let a = store.append(&entry("wal mode"), NOW).unwrap();
    let b = store.append(&entry("busy timeout"), NOW).unwrap();

    let first = store
        .start_session(
            &SessionStart {
                project: Some("scry"),
                ..SessionStart::default()
            },
            NOW,
        )
        .unwrap();
    store.set_session_client(first, "claude-code").unwrap();
    let second = store
        .start_session(&SessionStart::default(), NOW + 1)
        .unwrap();
    assert!(second > first);

    store
        .record_read(
            &LoggedRead {
                session: Some(first),
                source: ReadSource::Mcp,
                ..read(ReadKind::Search, Some("wal busy"), &[b, a])
            },
            NOW + 2,
        )
        .unwrap();
    store
        .record_read(&read(ReadKind::Get, None, &[a]), NOW + 3)
        .unwrap();
    store
        .record_read(
            &LoggedRead {
                results: 2,
                ..read(ReadKind::List, None, &[])
            },
            NOW + 4,
        )
        .unwrap();
    store
        .record_read(&read(ReadKind::Search, Some("nothing"), &[]), NOW + 5)
        .unwrap();

    assert_eq!(
        rows(
            &path,
            "SELECT id || ' ' || IFNULL(client, '-') || ' ' || IFNULL(project, '-') FROM sessions ORDER BY id"
        ),
        vec![format!("{first} claude-code scry"), format!("{second} - -")]
    );
    assert_eq!(
        rows(
            &path,
            "SELECT IFNULL(session_id, '-') || ' ' || source || ' ' || tool || ' ' \
             || IFNULL(query, '-') || ' ' || results FROM reads ORDER BY id"
        ),
        vec![
            format!("{first} mcp search wal busy 2"),
            "- cli get - 1".to_owned(),
            "- cli list - 2".to_owned(),
            "- cli search nothing 0".to_owned(),
        ]
    );
    assert_eq!(
        rows(
            &path,
            "SELECT read_id || ' ' || entry_id || ' ' || rank FROM read_hits ORDER BY read_id, rank"
        ),
        vec![format!("1 {b} 1"), format!("1 {a} 2"), format!("2 {a} 1")]
    );
}

// Check that a session keeps its launcher from the start, and that its
// client, first call and end are each set by the first call only.
#[test]
fn session_fields_are_set_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("munin.db");
    let mut store = Store::open(&path).unwrap();
    let id = store
        .start_session(
            &SessionStart {
                project: Some("scry"),
                launcher: Some("pi"),
                launcher_pid: Some(4242),
                launcher_started_at: Some(1_800_000_000),
            },
            NOW,
        )
        .unwrap();
    for (client, at) in [("pi", NOW + 1), ("other", NOW + 2)] {
        store.set_session_client(id, client).unwrap();
        store.set_session_first_call(id, at).unwrap();
        store.end_session(id, at + 10).unwrap();
    }
    assert_eq!(
        rows(
            &path,
            "SELECT launcher || ' ' || launcher_pid || ' ' || launcher_started_at || ' ' \
             || client || ' ' || (first_call_at - started_at) || ' ' || (ended_at - started_at) \
             FROM sessions"
        ),
        vec!["pi 4242 1800000000 pi 1 11"]
    );
}

// Check that a read that cannot be logged whole leaves no partial row.
#[test]
fn failed_read_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("munin.db");
    let mut store = Store::open(&path).unwrap();
    let a = store.append(&entry("wal mode"), NOW).unwrap();

    let missing = a + 100;
    assert!(
        store
            .record_read(&read(ReadKind::Search, Some("wal"), &[a, missing]), NOW)
            .is_err()
    );
    assert!(rows(&path, "SELECT id FROM reads").is_empty());
    assert!(rows(&path, "SELECT read_id FROM read_hits").is_empty());
}
