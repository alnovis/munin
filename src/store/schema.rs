/// Forward-only migrations; migration `i` brings the schema to version `i + 1`.
/// Never edit a migration that has been released: append a new one.
/// They run with foreign keys off, so a migration may rebuild a table.
pub(crate) const MIGRATIONS: &[&str] = &[V1, V2, V3, V4, V5];

const V1: &str = r#"
CREATE TABLE groups (
    name TEXT PRIMARY KEY
) STRICT;

CREATE TABLE group_members (
    group_name TEXT NOT NULL REFERENCES groups(name) ON DELETE CASCADE,
    project TEXT NOT NULL,
    PRIMARY KEY (group_name, project)
) STRICT;

CREATE INDEX group_members_project ON group_members(project);

CREATE TABLE entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT,
    group_name TEXT REFERENCES groups(name),
    kind TEXT NOT NULL CHECK (kind IN ('decision', 'architecture', 'bugfix', 'note')),
    summary TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    supersedes INTEGER UNIQUE REFERENCES entries(id),
    status TEXT NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'superseded', 'retracted')),
    CHECK ((project IS NULL) != (group_name IS NULL))
) STRICT;

CREATE INDEX entries_project ON entries(project);
CREATE INDEX entries_group ON entries(group_name);

CREATE TABLE entry_tags (
    entry_id INTEGER NOT NULL REFERENCES entries(id),
    tag TEXT NOT NULL,
    PRIMARY KEY (entry_id, tag)
) STRICT;

CREATE INDEX entry_tags_tag ON entry_tags(tag);

CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL REFERENCES entries(id),
    kind TEXT NOT NULL CHECK (kind IN ('superseded', 'retracted')),
    reason TEXT,
    related_id INTEGER REFERENCES entries(id),
    at INTEGER NOT NULL
) STRICT;

CREATE INDEX events_entry ON events(entry_id);

CREATE VIRTUAL TABLE entries_fts USING fts5(
    summary,
    body,
    tags,
    tokenize = "unicode61 tokenchars '-_/@'"
);

CREATE TRIGGER entries_no_delete BEFORE DELETE ON entries
BEGIN
    SELECT RAISE(ABORT, 'entries are never deleted');
END;

CREATE TRIGGER entries_immutable
BEFORE UPDATE OF id, project, group_name, kind, summary, body, created_at, supersedes
ON entries
BEGIN
    SELECT RAISE(ABORT, 'entry content is immutable');
END;

CREATE TRIGGER entries_status_forward
BEFORE UPDATE OF status ON entries
WHEN OLD.status != 'active' OR NEW.status = 'active'
BEGIN
    SELECT RAISE(ABORT, 'entry status only moves away from active');
END;

CREATE TRIGGER entry_tags_no_update BEFORE UPDATE ON entry_tags
BEGIN
    SELECT RAISE(ABORT, 'entry tags are immutable');
END;

CREATE TRIGGER entry_tags_no_delete BEFORE DELETE ON entry_tags
BEGIN
    SELECT RAISE(ABORT, 'entry tags are immutable');
END;

CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN
    SELECT RAISE(ABORT, 'events are append-only');
END;

CREATE TRIGGER events_no_delete BEFORE DELETE ON events
BEGIN
    SELECT RAISE(ABORT, 'events are append-only');
END;
"#;

// Kind `howto`. SQLite cannot change a CHECK constraint in place, so
// `entries` is rebuilt; ids, the AUTOINCREMENT counter, indexes and triggers
// carry over.
const V2: &str = r#"
CREATE TABLE entries_v2 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT,
    group_name TEXT REFERENCES groups(name),
    kind TEXT NOT NULL
        CHECK (kind IN ('decision', 'architecture', 'bugfix', 'note', 'howto')),
    summary TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    supersedes INTEGER UNIQUE REFERENCES entries(id),
    status TEXT NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'superseded', 'retracted')),
    CHECK ((project IS NULL) != (group_name IS NULL))
) STRICT;

INSERT INTO entries_v2 (id, project, group_name, kind, summary, body, created_at, supersedes, status)
SELECT id, project, group_name, kind, summary, body, created_at, supersedes, status
FROM entries ORDER BY id;

UPDATE sqlite_sequence
SET seq = (SELECT seq FROM sqlite_sequence WHERE name = 'entries')
WHERE name = 'entries_v2';

DROP TABLE entries;
ALTER TABLE entries_v2 RENAME TO entries;

CREATE INDEX entries_project ON entries(project);
CREATE INDEX entries_group ON entries(group_name);

CREATE TRIGGER entries_no_delete BEFORE DELETE ON entries
BEGIN
    SELECT RAISE(ABORT, 'entries are never deleted');
END;

CREATE TRIGGER entries_immutable
BEFORE UPDATE OF id, project, group_name, kind, summary, body, created_at, supersedes
ON entries
BEGIN
    SELECT RAISE(ABORT, 'entry content is immutable');
END;

CREATE TRIGGER entries_status_forward
BEFORE UPDATE OF status ON entries
WHEN OLD.status != 'active' OR NEW.status = 'active'
BEGIN
    SELECT RAISE(ABORT, 'entry status only moves away from active');
END;
"#;

// Usage log: which entries are read, by whom and for which query.
const V3: &str = r#"
CREATE TABLE sessions (
    id INTEGER PRIMARY KEY,
    started_at INTEGER NOT NULL,
    client TEXT,
    project TEXT
) STRICT;

CREATE TABLE reads (
    id INTEGER PRIMARY KEY,
    session_id INTEGER REFERENCES sessions(id),
    source TEXT NOT NULL CHECK (source IN ('mcp', 'cli')),
    tool TEXT NOT NULL CHECK (tool IN ('search', 'get', 'list', 'brief')),
    query TEXT,
    project TEXT,
    results INTEGER NOT NULL,
    at INTEGER NOT NULL
) STRICT;

CREATE INDEX reads_at ON reads(at);
CREATE INDEX reads_session ON reads(session_id);

CREATE TABLE read_hits (
    read_id INTEGER NOT NULL REFERENCES reads(id),
    entry_id INTEGER NOT NULL REFERENCES entries(id),
    rank INTEGER NOT NULL,
    PRIMARY KEY (read_id, entry_id)
) STRICT;

CREATE INDEX read_hits_entry ON read_hits(entry_id);

CREATE TRIGGER sessions_no_update BEFORE UPDATE ON sessions
BEGIN
    SELECT RAISE(ABORT, 'the usage log is append-only');
END;

CREATE TRIGGER sessions_no_delete BEFORE DELETE ON sessions
BEGIN
    SELECT RAISE(ABORT, 'the usage log is append-only');
END;

CREATE TRIGGER reads_no_update BEFORE UPDATE ON reads
BEGIN
    SELECT RAISE(ABORT, 'the usage log is append-only');
END;

CREATE TRIGGER reads_no_delete BEFORE DELETE ON reads
BEGIN
    SELECT RAISE(ABORT, 'the usage log is append-only');
END;

CREATE TRIGGER read_hits_no_update BEFORE UPDATE ON read_hits
BEGIN
    SELECT RAISE(ABORT, 'the usage log is append-only');
END;

CREATE TRIGGER read_hits_no_delete BEFORE DELETE ON read_hits
BEGIN
    SELECT RAISE(ABORT, 'the usage log is append-only');
END;
"#;

// A session is written when the server process starts, with the client
// process that launched it, and gains its client name, first tool call and
// end once each; a read keeps the conversation id the client sent. The time
// of this migration marks where sessions with these fields begin.
const V4: &str = r#"
ALTER TABLE sessions ADD COLUMN launcher TEXT;
ALTER TABLE sessions ADD COLUMN launcher_pid INTEGER;
ALTER TABLE sessions ADD COLUMN launcher_started_at INTEGER;
ALTER TABLE sessions ADD COLUMN first_call_at INTEGER;
ALTER TABLE sessions ADD COLUMN ended_at INTEGER;

ALTER TABLE reads ADD COLUMN conversation TEXT;

DROP TRIGGER sessions_no_update;

CREATE TRIGGER sessions_write_once BEFORE UPDATE ON sessions
WHEN NEW.id IS NOT OLD.id
    OR NEW.started_at IS NOT OLD.started_at
    OR NEW.project IS NOT OLD.project
    OR NEW.launcher IS NOT OLD.launcher
    OR NEW.launcher_pid IS NOT OLD.launcher_pid
    OR NEW.launcher_started_at IS NOT OLD.launcher_started_at
    OR (OLD.client IS NOT NULL AND NEW.client IS NOT OLD.client)
    OR (OLD.first_call_at IS NOT NULL AND NEW.first_call_at IS NOT OLD.first_call_at)
    OR (OLD.ended_at IS NOT NULL AND NEW.ended_at IS NOT OLD.ended_at)
BEGIN
    SELECT RAISE(ABORT, 'a session only gains client, first_call_at and ended_at, once each');
END;

CREATE TABLE schema_migrations (
    version INTEGER PRIMARY KEY,
    at INTEGER NOT NULL
) STRICT;

INSERT INTO schema_migrations VALUES (4, CAST(unixepoch('subsec') * 1000 AS INTEGER));

CREATE TRIGGER schema_migrations_no_update BEFORE UPDATE ON schema_migrations
BEGIN
    SELECT RAISE(ABORT, 'the migration history is append-only');
END;

CREATE TRIGGER schema_migrations_no_delete BEFORE DELETE ON schema_migrations
BEGIN
    SELECT RAISE(ABORT, 'the migration history is append-only');
END;
"#;

// Kind `fact`. Rebuilt like V2: ids, the AUTOINCREMENT counter, indexes and
// triggers carry over.
const V5: &str = r#"
CREATE TABLE entries_v5 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT,
    group_name TEXT REFERENCES groups(name),
    kind TEXT NOT NULL
        CHECK (kind IN ('decision', 'architecture', 'bugfix', 'note', 'howto', 'fact')),
    summary TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    supersedes INTEGER UNIQUE REFERENCES entries(id),
    status TEXT NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'superseded', 'retracted')),
    CHECK ((project IS NULL) != (group_name IS NULL))
) STRICT;

INSERT INTO entries_v5 (id, project, group_name, kind, summary, body, created_at, supersedes, status)
SELECT id, project, group_name, kind, summary, body, created_at, supersedes, status
FROM entries ORDER BY id;

UPDATE sqlite_sequence
SET seq = (SELECT seq FROM sqlite_sequence WHERE name = 'entries')
WHERE name = 'entries_v5';

DROP TABLE entries;
ALTER TABLE entries_v5 RENAME TO entries;

CREATE INDEX entries_project ON entries(project);
CREATE INDEX entries_group ON entries(group_name);

CREATE TRIGGER entries_no_delete BEFORE DELETE ON entries
BEGIN
    SELECT RAISE(ABORT, 'entries are never deleted');
END;

CREATE TRIGGER entries_immutable
BEFORE UPDATE OF id, project, group_name, kind, summary, body, created_at, supersedes
ON entries
BEGIN
    SELECT RAISE(ABORT, 'entry content is immutable');
END;

CREATE TRIGGER entries_status_forward
BEFORE UPDATE OF status ON entries
WHEN OLD.status != 'active' OR NEW.status = 'active'
BEGIN
    SELECT RAISE(ABORT, 'entry status only moves away from active');
END;

INSERT INTO schema_migrations VALUES (5, CAST(unixepoch('subsec') * 1000 AS INTEGER));
"#;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rusqlite::Connection;

    use super::MIGRATIONS;
    use crate::error::Error;
    use crate::model::{EventKind, Kind, NewEntry, Owner, Status};
    use crate::store::{Store, copy_before_migration, migrate_with};

    #[test]
    fn released_migrations_are_unchanged() {
        use sha2::{Digest, Sha256};

        let released = [
            "4739d3f8c70c6127bdd119f8bd437295b0075291039883bbd5880238aacfaf62",
            "bc5850ed7b32c6797732425d5fde6d750107e91ae62acf915b2c71962f727c81",
            "bee662707d983a177efe51b4c4330dd4e4077c8c280f60828c9c81f28bf7d808",
            "82fb9d7bb91eb57fc7d3fadf7501235b29e42b93d745a6c5834d89adae1737d9",
            "494b294fc0c92866e31d51f0ec8e8410e1f3998194a03824714d9f2327611119",
        ];
        for (i, expected) in released.iter().enumerate() {
            let actual: String = Sha256::digest(MIGRATIONS[i])
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(&actual, expected, "released migration V{} changed", i + 1);
        }
    }

    // Copies saved next to the database before a migration.
    fn copies(dir: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().ends_with(".bak"))
            .collect();
        found.sort();
        found
    }

    fn version_and_entries(path: &Path) -> (i64, i64) {
        let conn = Connection::open(path).unwrap();
        let version = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let entries = conn
            .query_row("SELECT COUNT(*) FROM entries", [], |row| row.get(0))
            .unwrap();
        (version, entries)
    }

    const T0: i64 = 1_700_000_000_000;
    const CURRENT: i64 = MIGRATIONS.len() as i64;

    // A schema 1 database with a group entry, a superseded entry, a retracted
    // entry, tags and events.
    fn v1_database(path: &std::path::Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO groups (name) VALUES ('platform');
             INSERT INTO group_members VALUES ('platform', 'billing');
             INSERT INTO entries (project, group_name, kind, summary, body, created_at)
                 VALUES ('scry', NULL, 'decision', 'use wal', '', {T0});
             INSERT INTO entries (project, group_name, kind, summary, body, created_at, supersedes)
                 VALUES ('scry', NULL, 'decision', 'use wal with timeout', 'body', {T0} + 1, 1);
             UPDATE entries SET status = 'superseded' WHERE id = 1;
             INSERT INTO events (entry_id, kind, related_id, at) VALUES (1, 'superseded', 2, {T0} + 1);
             INSERT INTO entries (project, group_name, kind, summary, body, created_at)
                 VALUES (NULL, 'platform', 'note', 'myth', '', {T0} + 2);
             UPDATE entries SET status = 'retracted' WHERE id = 3;
             INSERT INTO events (entry_id, kind, reason, at) VALUES (3, 'retracted', 'wrong', {T0} + 3);
             INSERT INTO entry_tags VALUES (2, 'sqlite'), (2, 'wal');"
        ))
        .unwrap();
    }

    // Check that schema 1 migrates with every entry, link, tag and event in
    // place, and that the rebuilt table still refuses edits and deletes.
    #[test]
    fn v2_keeps_data_and_guards() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT);

        let old = store.get(1).unwrap();
        assert_eq!(old.status, Status::Superseded);
        assert_eq!(old.superseded_by, Some(2));
        assert_eq!(old.events[0].kind, EventKind::Superseded);
        let new = store.get(2).unwrap();
        assert_eq!(new.supersedes, Some(1));
        assert_eq!(new.tags, vec!["sqlite", "wal"]);
        let retracted = store.get(3).unwrap();
        assert_eq!(retracted.owner, Owner::Group("platform".to_owned()));
        assert_eq!(retracted.status, Status::Retracted);

        for sql in [
            "DELETE FROM entries WHERE id = 1",
            "UPDATE entries SET summary = 'x' WHERE id = 2",
            "UPDATE entries SET status = 'active' WHERE id = 1",
        ] {
            assert!(store.conn.execute(sql, []).is_err(), "{sql}");
        }
        let fk: bool = store
            .conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert!(fk, "foreign keys are back on after the migration");

        let id = store
            .append(
                &NewEntry {
                    project: "scry".to_owned(),
                    group: None,
                    kind: Kind::Howto,
                    summary: "cut a release".to_owned(),
                    body: String::new(),
                    tags: Vec::new(),
                    supersedes: None,
                },
                T0 + 4,
            )
            .unwrap();
        assert_eq!(id, 4, "ids continue after the copied rows");
        assert_eq!(store.get(id).unwrap().kind, Kind::Howto);
    }

    // Check the upgrade every 0.2.x user makes: a schema 2 database gets a
    // copy, keeps its entries and gains a usage log that refuses edits and
    // deletes.
    #[test]
    fn v3_adds_the_usage_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        migrate_with(&mut conn, None, &MIGRATIONS[..2]).unwrap();
        migrate_with(&mut conn, Some(&path), &MIGRATIONS[..3]).unwrap();

        assert_eq!(version_and_entries(&path), (3, 3));
        let saved = copies(dir.path());
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert!(saved[0].to_string_lossy().contains(".schema-2-"));
        assert_eq!(version_and_entries(&saved[0]), (2, 3));
        let tags: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry_tags WHERE entry_id = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tags, 2);

        conn.execute_batch(
            "INSERT INTO sessions (id, started_at, client) VALUES (1, 0, 'test');
                 INSERT INTO reads (id, session_id, source, tool, query, results, at)
                     VALUES (1, 1, 'mcp', 'search', 'wal', 1, 0);
                 INSERT INTO read_hits VALUES (1, 2, 1);",
        )
        .unwrap();
        for sql in [
            "UPDATE sessions SET client = 'x'",
            "DELETE FROM sessions",
            "UPDATE reads SET query = 'x'",
            "DELETE FROM reads",
            "UPDATE read_hits SET rank = 2",
            "DELETE FROM read_hits",
        ] {
            let err = conn.execute(sql, []).unwrap_err();
            assert!(err.to_string().contains("append-only"), "{sql}: {err}");
        }
        assert!(
            conn.execute(
                "INSERT INTO reads (source, tool, results, at) VALUES ('web', 'get', 0, 0)",
                []
            )
            .is_err(),
            "unknown source is refused"
        );
    }

    // Check the upgrade every 0.3 user makes: a schema 3 database gets a copy
    // that still opens in schema 3, keeps its usage log, and its sessions and
    // reads gain the new columns empty.
    #[test]
    fn v4_keeps_the_usage_log_and_copies_schema_3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        migrate_with(&mut conn, None, &MIGRATIONS[..3]).unwrap();
        conn.execute_batch(
            "INSERT INTO sessions (id, started_at, client, project) VALUES (1, 5, 'pi', 'scry');
             INSERT INTO reads (id, session_id, source, tool, query, results, at)
                 VALUES (1, 1, 'mcp', 'search', 'wal', 1, 6);
             INSERT INTO read_hits VALUES (1, 2, 1);",
        )
        .unwrap();
        drop(conn);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT);
        let saved = copies(dir.path());
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert!(saved[0].to_string_lossy().contains(".schema-3-"));
        assert_eq!(version_and_entries(&saved[0]), (3, 3));
        let sessions: i64 = Connection::open(&saved[0])
            .unwrap()
            .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sessions, 1, "the copy keeps the usage log");

        let row: (String, Option<String>, Option<i64>, Option<String>) = store
            .conn
            .query_row(
                "SELECT s.client, s.launcher, s.ended_at, r.conversation
                 FROM sessions s JOIN reads r ON r.session_id = s.id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, ("pi".to_owned(), None, None, None));

        let migrated: i64 = store
            .conn
            .query_row(
                "SELECT at FROM schema_migrations WHERE version = 4",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(migrated > T0, "the migration time is now: {migrated}");
        let err = store
            .conn
            .execute("UPDATE schema_migrations SET at = 0", [])
            .unwrap_err();
        assert!(err.to_string().contains("append-only"), "{err}");
    }

    // Check the upgrade every 0.4.x user makes: a schema 4 database gets a
    // copy, keeps its entries, tags, usage log and id counter, still guards
    // entries, and takes kind fact.
    #[test]
    fn v5_adds_kind_fact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);
        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        migrate_with(&mut conn, None, &MIGRATIONS[..4]).unwrap();
        conn.execute_batch(
            "INSERT INTO reads (id, source, tool, query, results, at)
                 VALUES (1, 'mcp', 'search', 'wal', 1, 6);
             INSERT INTO read_hits VALUES (1, 2, 1);",
        )
        .unwrap();
        drop(conn);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT);
        let saved = copies(dir.path());
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert!(saved[0].to_string_lossy().contains(".schema-4-"));
        assert_eq!(version_and_entries(&saved[0]), (4, 3));

        let new = store.get(2).unwrap();
        assert_eq!(new.supersedes, Some(1));
        assert_eq!(new.tags, vec!["sqlite", "wal"]);
        assert_eq!(store.get(1).unwrap().superseded_by, Some(2));
        let hits: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM read_hits WHERE entry_id = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1, "the usage log still points at the entry");
        for sql in [
            "DELETE FROM entries WHERE id = 1",
            "UPDATE entries SET kind = 'fact' WHERE id = 2",
            "UPDATE entries SET status = 'active' WHERE id = 1",
        ] {
            assert!(store.conn.execute(sql, []).is_err(), "{sql}");
        }
        let migrated: i64 = store
            .conn
            .query_row(
                "SELECT at FROM schema_migrations WHERE version = 5",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(migrated > T0, "the migration time is now: {migrated}");

        let id = store
            .append(
                &NewEntry {
                    project: "scry".to_owned(),
                    group: None,
                    kind: Kind::Fact,
                    summary: "WAL checkpoint takes 40 ms on the bench".to_owned(),
                    body: String::new(),
                    tags: Vec::new(),
                    supersedes: None,
                },
                T0 + 4,
            )
            .unwrap();
        assert_eq!(id, 4, "ids continue after the copied rows");
        assert_eq!(store.get(id).unwrap().kind, Kind::Fact);
    }

    // Check that a session gains client, first_call_at and ended_at once
    // each, from null, and that every other column is fixed whatever it
    // holds. The columns are read from the table, so a new one the trigger
    // does not cover fails here.
    #[test]
    fn sessions_are_write_once() {
        const WRITE_ONCE: [&str; 3] = ["client", "first_call_at", "ended_at"];
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("munin.db")).unwrap();
        let conn = &store.conn;
        conn.execute("INSERT INTO sessions (id, started_at) VALUES (1, 10)", [])
            .unwrap();

        for column in WRITE_ONCE {
            let value = if column == "client" { "'pi'" } else { "20" };
            let set = format!("UPDATE sessions SET {column} = {value} WHERE id = 1");
            conn.execute(&set, []).unwrap();
            for again in [
                format!("UPDATE sessions SET {column} = NULL WHERE id = 1"),
                format!("UPDATE sessions SET {column} = 30 WHERE id = 1"),
            ] {
                let err = conn.execute(&again, []).unwrap_err();
                assert!(err.to_string().contains("once each"), "{again}: {err}");
            }
        }

        let mut statement = conn
            .prepare("SELECT name, type FROM pragma_table_info('sessions')")
            .unwrap();
        let columns: Vec<(String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let fixed: Vec<&(String, String)> = columns
            .iter()
            .filter(|(name, _)| !WRITE_ONCE.contains(&name.as_str()))
            .collect();
        assert!(fixed.len() >= 6, "{columns:?}");
        for (name, kind) in fixed {
            let value = if kind == "TEXT" { "'changed'" } else { "99" };
            let sql = format!("UPDATE sessions SET {name} = {value} WHERE id = 1");
            let err = conn.execute(&sql, []).unwrap_err();
            assert!(err.to_string().contains("once each"), "{sql}: {err}");
        }
        let err = conn.execute("DELETE FROM sessions", []).unwrap_err();
        assert!(err.to_string().contains("append-only"), "{err}");
    }

    // Check that opening an old database saves one copy of it, in the old
    // schema and with every entry, before migrating.
    #[test]
    fn migration_saves_a_copy_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT);

        let saved = copies(dir.path());
        assert_eq!(saved.len(), 1, "{saved:?}");
        let name = saved[0].file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("munin.db.schema-1-"), "{name}");
        assert_eq!(version_and_entries(&saved[0]), (1, 3));

        drop(store);
        Store::open(&path).unwrap();
        assert_eq!(
            copies(dir.path()).len(),
            1,
            "a current database is not copied"
        );
    }

    #[test]
    fn new_database_gets_no_copy() {
        let dir = tempfile::tempdir().unwrap();
        Store::open(&dir.path().join("munin.db")).unwrap();
        assert!(copies(dir.path()).is_empty());
    }

    // Check that a migration that fails half way leaves the database in its
    // old schema with every entry, and the copy in place.
    #[test]
    fn failed_migration_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);

        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        let broken = [MIGRATIONS[0], MIGRATIONS[1], "CREATE TABLE broken ("];
        let err = migrate_with(&mut conn, Some(&path), &broken).unwrap_err();
        assert!(matches!(err, Error::Migration { version: 3, .. }), "{err}");
        drop(conn);

        assert_eq!(version_and_entries(&path), (1, 3));
        let conn = Connection::open(&path).unwrap();
        let entries_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'entries'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            !entries_sql.contains("howto"),
            "migration 2 was rolled back too"
        );
        assert_eq!(copies(dir.path()).len(), 1);
    }

    // Check that a migration that leaves rows pointing nowhere is rolled back,
    // though foreign keys are off while it runs.
    #[test]
    fn migration_that_breaks_foreign_keys_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);

        let mut conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        let broken = [
            MIGRATIONS[0],
            MIGRATIONS[1],
            "INSERT INTO entry_tags VALUES (99, 'orphan');",
        ];
        let err = migrate_with(&mut conn, Some(&path), &broken).unwrap_err();
        assert!(matches!(err, Error::Migration { version: 3, .. }), "{err}");
        assert!(err.to_string().contains("break foreign keys"), "{err}");

        let fk: bool = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert!(fk, "foreign keys are back on after the failure");
        let orphans: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entry_tags WHERE entry_id = 99",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(orphans, 0);
        assert_eq!(version_and_entries(&path), (1, 3));
        assert_eq!(copies(dir.path()).len(), 1);
    }

    // Check that a copy in another schema than the database is not trusted.
    #[test]
    fn copy_that_does_not_check_out_stops_the_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);
        let copy = dir.path().join("copy.bak");

        let err = copy_before_migration(&path, &copy, 2).unwrap_err();
        assert!(err.to_string().contains("did not check out"), "{err}");
        assert!(err.to_string().contains("schema 1"), "{err}");
        assert_eq!(version_and_entries(&path), (1, 3));
    }

    // Check that when the copy cannot be made, the migration does not start.
    #[test]
    fn failed_copy_stops_the_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);
        let copy = dir.path().join("taken.bak");
        std::fs::write(&copy, "not a database").unwrap();

        let err = copy_before_migration(&path, &copy, 1).unwrap_err();
        assert!(err.to_string().contains("nothing was changed"), "{err}");
        assert_eq!(std::fs::read(&copy).unwrap(), b"not a database");
        assert_eq!(version_and_entries(&path), (1, 3));
    }

    // Opens `path` from two threads at once, as a server and a hook do at the
    // start of a session, and returns the schema version each one saw.
    fn open_twice_at_once(path: &Path) -> Vec<i64> {
        let start = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let (path, start) = (path.to_owned(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    Store::open(&path).map(|s| s.schema_version().unwrap())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap().unwrap())
            .collect()
    }

    // Check that two processes opening the same old database at once migrate
    // it once and save one copy.
    #[test]
    fn concurrent_opens_migrate_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        v1_database(&path);
        // Every database Munin created is in WAL mode, and the mode persists.
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "journal_mode", "WAL")
            .unwrap();

        assert_eq!(open_twice_at_once(&path), vec![CURRENT, CURRENT]);
        assert_eq!(copies(dir.path()).len(), 1);
        assert_eq!(version_and_entries(&path), (CURRENT, 3));
    }

    // Check that two processes creating the database at once both succeed,
    // as on the first start of a session on a new machine.
    #[test]
    fn concurrent_creates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("munin.db");
        assert_eq!(open_twice_at_once(&path), vec![CURRENT, CURRENT]);
        assert!(copies(dir.path()).is_empty());
    }
}
