mod common;
mod contracts;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

// Every run gets its own HOME, database and working directory, and no
// MUNIN_* variables from the caller, so a test can never touch the real
// ~/.munin.
struct Sandbox {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    db: PathBuf,
    repo: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let repo = tmp.path().join("work").join("Scry.Repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let db = tmp.path().join("db").join("munin.db");
        Sandbox {
            _tmp: tmp,
            home,
            db,
            repo,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = common::munin();
        cmd.args(args)
            .current_dir(self.repo.join("src"))
            .env("HOME", &self.home)
            .env("MUNIN_DB", &self.db);
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "munin {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        serde_json::from_str(&self.ok(&all)).unwrap()
    }

    fn fail(&self, args: &[&str]) -> (i32, String) {
        let out = self.run(args);
        assert!(!out.status.success(), "munin {args:?} should fail");
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    fn add(&self, args: &[&str]) -> i64 {
        let mut all = vec!["add"];
        all.extend_from_slice(args);
        self.json(&all)["id"].as_i64().unwrap()
    }
}

// Check that the project is named after the git root and the entry reads back.
#[test]
fn add_then_show() {
    let sb = Sandbox::new();
    let id = sb.add(&[
        "--kind",
        "decision",
        "--summary",
        "Use WAL mode",
        "--body",
        "Readers do not block the writer.",
        "--tag",
        "SQLite",
        "--tag",
        "wal",
    ]);

    let entry = sb.json(&["show", &id.to_string()]);
    assert_eq!(entry["owner"]["project"], "scry-repo");
    assert_eq!(entry["kind"], "decision");
    assert_eq!(entry["status"], "active");
    assert_eq!(entry["tags"], serde_json::json!(["sqlite", "wal"]));
    assert_eq!(entry["body"], "Readers do not block the writer.");

    let text = sb.ok(&["show", &id.to_string()]);
    assert!(text.contains("owner:   project scry-repo"), "{text}");
    assert!(text.contains("Use WAL mode"), "{text}");
}

#[test]
fn search_finds_and_reports_no_matches() {
    let sb = Sandbox::new();
    let id = sb.add(&["--kind", "bugfix", "--summary", "flaky socket test"]);

    let cards = sb.json(&["search", "socket", "timeout"]);
    assert_eq!(cards.as_array().unwrap().len(), 1);
    assert_eq!(cards[0]["id"], id);
    assert_eq!(cards[0]["kind"], "bugfix");

    assert_eq!(sb.ok(&["search", "nothing"]), "no matches\n");
}

#[test]
fn supersede_and_retract_show_in_history() {
    let sb = Sandbox::new();
    let old = sb.add(&["--kind", "decision", "--summary", "retry three times"]);
    let new = sb.add(&[
        "--kind",
        "decision",
        "--summary",
        "retry five times",
        "--supersedes",
        &format!("m#{old}"),
    ]);
    let wrong = sb.add(&["--kind", "note", "--summary", "retry is free"]);
    sb.ok(&[
        "retract",
        &format!("#{wrong}"),
        "--reason",
        "it costs a request",
    ]);
    let (_, err) = sb.fail(&["show", "m#x"]);
    assert!(err.contains("write 387, #387 or m#387"), "{err}");

    let shown = sb.ok(&["show", &old.to_string()]);
    assert!(shown.contains(&format!("superseded by m#{new}")), "{shown}");
    let shown = sb.ok(&["show", &wrong.to_string()]);
    assert!(shown.contains("retracted: it costs a request"), "{shown}");

    let active = sb.json(&["search", "retry"]);
    assert_eq!(active.as_array().unwrap().len(), 1);
    assert_eq!(active[0]["id"], new);
    let all = sb.json(&["search", "retry", "--inactive"]);
    assert_eq!(all.as_array().unwrap().len(), 3);
}

#[test]
fn groups_widen_the_default_search() {
    let sb = Sandbox::new();
    sb.ok(&["group", "add", "platform", "billing", "auth"]);
    let billing = sb.add(&[
        "--project",
        "billing",
        "--kind",
        "note",
        "--summary",
        "event bus",
    ]);
    let shared = sb.add(&[
        "--project",
        "auth",
        "--group",
        "platform",
        "--kind",
        "decision",
        "--summary",
        "event format is JSON",
    ]);
    sb.add(&["--kind", "note", "--summary", "event loop"]);

    let mut ids: Vec<i64> = sb
        .json(&["search", "event", "--project", "auth"])
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_i64().unwrap())
        .collect();
    ids.sort();
    assert_eq!(ids, vec![billing, shared]);

    let own = sb.json(&["search", "event", "--project", "auth", "--scope", "project"]);
    assert!(own.as_array().unwrap().is_empty());

    let listed = sb.ok(&["group", "list", "--project", "billing"]);
    assert_eq!(listed, "platform: auth, billing\n");

    let (_, err) = sb.fail(&["group", "delete", "platform"]);
    assert!(err.contains("owns 1 entries"), "{err}");
}

#[test]
fn group_remove_and_delete() {
    let sb = Sandbox::new();
    sb.ok(&["group", "add", "platform", "billing", "auth"]);

    let left = sb.ok(&["group", "remove", "platform", "auth"]);
    assert_eq!(left, "platform: billing\n");
    assert_eq!(
        sb.ok(&["group", "list", "--project", "auth"]),
        "no groups\n"
    );
    let (_, err) = sb.fail(&["group", "remove", "nope", "auth"]);
    assert!(err.contains("nope"), "{err}");

    let deleted = sb.json(&["group", "delete", "platform"]);
    assert_eq!(deleted["deleted"], "platform");
    sb.ok(&["group", "add", "platform", "billing"]);
    let deleted = sb.ok(&["group", "delete", "platform"]);
    assert_eq!(deleted, "deleted group platform\n");
    assert_eq!(sb.ok(&["group", "list"]), "no groups\n");
}

// Check that the Stop hook reminds about a turn with edits, is silent once
// something was recorded after the prompt, and never fails on bad input.
#[test]
fn stop_hook_reminds_until_something_is_recorded() {
    let sb = Sandbox::new();
    let transcript = sb.home.join("transcript.jsonl");
    let edit = serde_json::json!({"type": "assistant", "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": "x", "name": "Edit", "input": {}}]}});
    let prompt = serde_json::json!({"type": "user", "timestamp": "2026-01-01T00:00:00.000Z",
        "message": {"role": "user", "content": "go"}});
    let lines = [&prompt, &edit, &edit, &edit].map(Value::to_string);
    std::fs::write(&transcript, lines.join("\n")).unwrap();

    let stop = |input: &str| {
        let mut hook = sb
            .command(&["hook", "stop"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        hook.stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = hook.wait_with_output().unwrap();
        assert!(out.status.success(), "the hook never fails the session");
        String::from_utf8(out.stdout).unwrap()
    };
    let input = serde_json::json!({ "transcript_path": transcript }).to_string();

    let output: Value = serde_json::from_str(&stop(&input)).unwrap();
    assert_eq!(output["decision"], "block");
    assert_eq!(stop("not json"), "");

    sb.add(&["--kind", "note", "--summary", "recorded"]);
    assert_eq!(stop(&input), "");
}

#[test]
fn project_from_env_and_scope_flag_conflict() {
    let sb = Sandbox::new();
    let out = sb
        .command(&["--json", "add", "--kind", "note", "--summary", "from env"])
        .env("MUNIN_PROJECT", "Envy")
        .output()
        .unwrap();
    assert!(out.status.success());
    let entry: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(entry["owner"]["project"], "envy");

    let (code, err) = sb.fail(&["search", "x", "--scope", "all", "--group", "g"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("a group can only be given with scope group"),
        "{err}"
    );
}

#[test]
fn body_from_stdin() {
    let sb = Sandbox::new();
    let mut child = sb
        .command(&[
            "--json",
            "add",
            "--kind",
            "note",
            "--summary",
            "piped",
            "--body-file",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"line one\nline two\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let added: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(added.get("body").is_none(), "add reports without the body");
    let id = added["id"].to_string();
    let entry: Value = serde_json::from_str(&sb.ok(&["--json", "show", &id])).unwrap();
    assert_eq!(entry["body"], "line one\nline two");
}

// Check that --supersedes takes the fields left out from the replaced entry
// and names them, that a field given replaces its own, that a fact needs its
// own summary, and that without --supersedes kind and summary are still
// required.
#[test]
fn add_with_supersedes_keeps_fields_left_out() {
    let sb = Sandbox::new();
    let old = sb.add(&[
        "--kind",
        "architecture",
        "--summary",
        "bench reads 400 MB/s",
        "--body",
        "measured on the bench host",
        "--tag",
        "bench",
    ]);
    let new: Value = serde_json::from_str(&sb.ok(&[
        "--json",
        "add",
        "--supersedes",
        &old.to_string(),
        "--kind",
        "decision",
    ]))
    .unwrap();
    assert_eq!(new["kind"], "decision");
    assert_eq!(new["summary"], "bench reads 400 MB/s");
    assert_eq!(new["tags"], json!(["bench"]));
    assert_eq!(new["supersedes"], old);
    assert_eq!(new["inherited"], json!(["summary", "body", "tags"]));
    let id = new["id"].to_string();
    let entry: Value = serde_json::from_str(&sb.ok(&["--json", "show", &id])).unwrap();
    assert_eq!(entry["body"], "measured on the bench host");

    let (code, err) = sb.fail(&["add", "--supersedes", &id, "--kind", "fact"]);
    assert_eq!(code, 1);
    assert!(err.contains("summary") && err.contains("fact"), "{err}");
    let text = sb.ok(&[
        "add",
        "--supersedes",
        &id,
        "--kind",
        "fact",
        "--summary",
        "bench reads 410 MB/s",
    ]);
    assert!(
        text.contains(&format!("kept from m#{id}: body, tags")),
        "{text}"
    );

    let (code, err) = sb.fail(&["add", "--kind", "note"]);
    assert_eq!(code, 1);
    assert!(err.contains("summary"), "{err}");
}

// Check that show takes several ids and returns them in the order given.
#[test]
fn show_several_entries() {
    let sb = Sandbox::new();
    let a = sb.add(&["--kind", "note", "--summary", "first"]);
    let b = sb.add(&["--kind", "note", "--summary", "second"]);
    let both: Value =
        serde_json::from_str(&sb.ok(&["--json", "show", &b.to_string(), &format!("m#{a}")]))
            .unwrap();
    let ids: Vec<i64> = both
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![b, a]);
    let text = sb.ok(&["show", &a.to_string(), &b.to_string()]);
    assert!(text.contains("first") && text.contains("second"), "{text}");
}

#[test]
fn invalid_input_names_the_problem() {
    let sb = Sandbox::new();
    let (code, err) = sb.fail(&["add", "--kind", "adr", "--summary", "x"]);
    assert_eq!(code, 2, "usage errors come from argument parsing");
    assert!(
        err.contains("decision, architecture, bugfix, note, howto"),
        "{err}"
    );

    let (code, err) = sb.fail(&["add", "--kind", "note", "--summary", "  "]);
    assert_eq!(code, 1);
    assert!(err.contains("invalid summary"), "{err}");

    let (_, err) = sb.fail(&["show", "999"]);
    assert!(err.contains("entry 999 not found"), "{err}");

    let (code, err) = sb.fail(&["list", "--project", "All"]);
    assert_eq!(code, 1);
    assert!(err.contains("--scope all"), "{err}");
}

#[test]
fn protocol_does_not_open_the_database() {
    let sb = Sandbox::new();
    let text = sb.ok(&["protocol"]);
    assert!(text.contains("search_memory"));
    assert!(!sb.db.exists());
}

#[test]
fn default_database_lives_under_home() {
    let sb = Sandbox::new();
    let out = sb
        .command(&["add", "--kind", "note", "--summary", "x"])
        .env_remove("MUNIN_DB")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        sb.home
            .join(".munin")
            .join(munin::config::DEFAULT_DB_FILE)
            .exists()
    );
    assert!(!sb.db.exists());
}

#[test]
fn tags_list() {
    let sb = Sandbox::new();
    sb.add(&[
        "--kind",
        "note",
        "--summary",
        "a",
        "--tag",
        "sqlite",
        "--tag",
        "wal",
    ]);
    sb.add(&["--kind", "note", "--summary", "b", "--tag", "sqlite"]);
    let tags = sb.json(&["tags"]);
    assert_eq!(tags[0]["tag"], "sqlite");
    assert_eq!(tags[0]["total"], 2);
    assert_eq!(tags[1]["tag"], "wal");
}

// Check that stat counts and review lists the same memory, and that review
// prints the command that resolves a duplicate.
#[test]
fn stat_and_review() {
    let sb = Sandbox::new();
    let first = sb.add(&[
        "--kind",
        "decision",
        "--summary",
        "retry failed uploads three times",
        "--tag",
        "hook",
    ]);
    let second = sb.add(&[
        "--kind",
        "note",
        "--summary",
        "retry failed uploads five times",
        "--tag",
        "hooks",
    ]);

    let stat = sb.ok(&["stat"]);
    assert!(
        stat.contains("2 active, 0 superseded, 0 retracted"),
        "{stat}"
    );
    assert!(stat.contains("1 decision, 0 architecture"), "{stat}");
    assert!(stat.contains("2 in use, 2 used once"), "{stat}");
    assert!(stat.contains("2 in the last 7 days"), "{stat}");
    assert!(stat.contains("recorded per 7 days"), "{stat}");
    assert!(stat.contains("from the first entry"), "{stat}");
    assert!(
        stat.contains("older than one half-life (30 days)"),
        "{stat}"
    );

    let review = sb.ok(&["review"]);
    assert!(review.contains("possible duplicates (1)"), "{review}");
    assert!(
        review.contains(&format!(
            "munin retract {second} --reason \"duplicate of m#{first}\""
        )),
        "{review}"
    );
    assert!(review.contains("hook (1)  ~  hooks (1)"), "{review}");

    let empty = sb.ok(&["review", "--project", "elsewhere"]);
    assert!(empty.contains("nothing to review"), "{empty}");
}

// Check that command line reads land in the usage log with source cli and no
// session, the prompt hook's task lookup included, and that tags, stat and
// review are not logged.
#[test]
fn cli_reads_are_logged() {
    let sb = Sandbox::new();
    let id = sb.add(&["--kind", "note", "--summary", "wal mode", "--tag", "gh-7"]);
    sb.ok(&["search", "wal"]);
    sb.ok(&["show", &id.to_string()]);
    sb.ok(&["list"]);
    sb.ok(&["brief"]);
    sb.ok(&["tags"]);
    sb.ok(&["stat"]);
    sb.ok(&["review"]);

    let mut hook = sb
        .command(&["hook", "prompt"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let cwd = sb.repo.join("src");
    let input = serde_json::json!({ "prompt": "back to #7", "cwd": cwd });
    hook.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let out = hook.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains(&format!("m#{id}")));

    let conn = rusqlite::Connection::open(&sb.db).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT source || ' ' || tool || ' ' || IFNULL(query, '-') || ' ' || results \
             || ' ' || IFNULL(session_id, '-') || ' ' || (SELECT COUNT(*) FROM read_hits h \
             WHERE h.read_id = reads.id) FROM reads ORDER BY id",
        )
        .unwrap();
    let reads: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        reads,
        vec![
            "cli search wal 1 - 1",
            "cli get - 1 - 1",
            "cli list - 1 - 0",
            "cli brief - 0 - 0",
            "cli list - 1 - 0",
        ]
    );
}

#[test]
fn stat_and_review_refuse_json() {
    let sb = Sandbox::new();
    for args in [&["--json", "stat"][..], &["review", "--json"][..]] {
        let (code, err) = sb.fail(args);
        assert_eq!(code, 1);
        assert!(err.contains("--json is not supported"), "{err}");
    }
    assert!(!sb.db.exists(), "refused before the database is opened");
}

#[test]
fn cli_contract() {
    let sb = Sandbox::new();
    let added = sb.json(&[
        "add",
        "--kind",
        "decision",
        "--summary",
        "Use WAL",
        "--tag",
        "storage",
        "--body",
        "Details",
    ]);
    let id = added["id"].as_i64().unwrap().to_string();
    let group = sb.json(&["group", "add", "platform", "scry-repo", "peer"]);
    let groups = sb.json(&["group", "list"]);
    let search = sb.json(&["search", "wal"]);
    let list = sb.json(&["list"]);
    let tags = sb.json(&["tags"]);
    let brief = sb.json(&["brief"]);
    let replaced = sb.json(&["add", "--supersedes", &id, "--summary", "Use WAL again"]);
    let next = replaced["id"].as_i64().unwrap().to_string();
    let show = sb.json(&["show", &id]);
    let retracted = sb.json(&["retract", &next, "--reason", "obsolete"]);
    let many = sb.json(&["show", &id, &next]);
    let remove = sb.json(&["group", "remove", "platform", "peer"]);
    let delete = sb.json(&["group", "delete", "platform"]);
    contracts::check(
        "cli.json",
        json!({
            "add":added, "supersede":replaced, "show":show, "show_many":many,
            "search":search, "list":list, "tags":tags, "brief":brief, "retract":retracted,
            "group":{"add":group,"list":groups,"remove":remove,"delete":delete}
        }),
    );
}
