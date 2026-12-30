mod common;
mod contracts;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(10);

// A `munin serve` process with its own HOME, database and working directory,
// and no MUNIN_* variables from the caller, so it can never touch ~/.munin.
struct Session {
    _tmp: tempfile::TempDir,
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: i64,
}

impl Session {
    fn start() -> Self {
        let mut session = Session::spawn();
        let init = session.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "munin-test", "version": "0" }
            }),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "munin", "{init}");
        session.notify("notifications/initialized");
        session
    }

    // The server process alone, before the client has sent anything.
    fn spawn() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let repo = tmp.path().join("work").join("Scry.Repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();

        let mut child = common::munin()
            .arg("serve")
            .current_dir(&repo)
            .env("HOME", &home)
            .env("MUNIN_DB", tmp.path().join("munin.db"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();

        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });

        let stdin = child.stdin.take();
        Session {
            _tmp: tmp,
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method }));
    }

    // Sends a request and returns the response with the same id, skipping
    // notifications the server sends in between.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let line = self
                .lines
                .recv_timeout(TIMEOUT)
                .unwrap_or_else(|e| panic!("no response to {method}: {e}"));
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["id"] == id {
                return message;
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
    }

    // Calls a tool that must succeed and parses the JSON it returns.
    fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        let response = self.call(tool, arguments);
        let result = &response["result"];
        assert_ne!(result["isError"], true, "{tool}: {response}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    // Calls a tool that must fail and returns the error text.
    fn err(&mut self, tool: &str, arguments: Value) -> String {
        let response = self.call(tool, arguments);
        if let Some(error) = response.get("error") {
            return error["message"].as_str().unwrap().to_owned();
        }
        let result = &response["result"];
        assert_eq!(result["isError"], true, "{tool} should fail: {response}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    // Rows of one text column from the session's database.
    fn rows(&self, sql: &str) -> Vec<String> {
        let conn = rusqlite::Connection::open(self._tmp.path().join("munin.db")).unwrap();
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn finish(mut self) {
        self.close();
    }

    // Closes the server's input and waits for it to exit; the database stays.
    fn close(&mut self) {
        drop(self.stdin.take());
        for _ in 0..100 {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "server exited with {status}");
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        self.child.kill().unwrap();
        panic!("server did not exit after stdin closed");
    }

    // The single session row as `<column>=<value or ->` pairs.
    fn session_row(&self) -> String {
        let sql = "SELECT 'client=' || IFNULL(client, '-') \
             || ' launcher_pid=' || IFNULL(launcher_pid > 0, '-') \
             || ' first_call=' || IFNULL(first_call_at >= started_at, '-') \
             || ' ended=' || IFNULL(ended_at >= started_at, '-') FROM sessions";
        let rows = self.rows(sql);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].clone()
    }
}

#[test]
fn instructions_carry_the_protocol() {
    let tmp = tempfile::tempdir().unwrap();
    let mut child = common::munin()
        .arg("serve")
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("MUNIN_DB", tmp.path().join("munin.db"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let init = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "munin-test", "version": "0" }
        }
    });
    writeln!(child.stdin.take().unwrap(), "{init}").unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        response["result"]["instructions"],
        munin::protocol::TEXT,
        "{response}"
    );
    child.wait().unwrap();
}

#[test]
fn lists_all_tools() {
    let mut s = Session::start();
    let tools = s.request("tools/list", json!({}));
    let mut names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "append_memory",
            "get_active_tags",
            "get_entry",
            "list_groups",
            "list_memory",
            "retract_memory",
            "search_memory"
        ]
    );
    s.finish();
}

// Check that every tool declares all four hints, and that only append and
// retract write.
#[test]
fn tools_carry_annotations() {
    let mut s = Session::start();
    let tools = s.request("tools/list", json!({}));
    for tool in tools["result"]["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let writes = matches!(name, "append_memory" | "retract_memory");
        let a = &tool["annotations"];
        assert_eq!(a["readOnlyHint"], json!(!writes), "{name}: {a}");
        assert_eq!(a["destructiveHint"], json!(false), "{name}: {a}");
        assert_eq!(
            a["idempotentHint"],
            json!(name != "append_memory"),
            "{name}: {a}"
        );
        assert_eq!(a["openWorldHint"], json!(false), "{name}: {a}");
    }
    s.finish();
}

// Check that the session and every read land in the usage log: hits for
// search and get, none for list, and a search that found nothing.
#[test]
fn reads_are_logged() {
    let mut s = Session::start();
    let id = s.ok(
        "append_memory",
        json!({ "kind": "note", "summary": "wal mode" }),
    )["id"]
        .as_i64()
        .unwrap();
    s.ok("search_memory", json!({ "query": "wal" }));
    s.ok("search_memory", json!({ "query": "nothing here" }));
    s.ok("get_entry", json!({ "id": id }));
    s.ok("list_memory", json!({}));
    s.ok("get_active_tags", json!({}));

    assert_eq!(
        s.rows("SELECT client || ' ' || project FROM sessions"),
        vec!["munin-test scry-repo"]
    );
    assert_eq!(
        s.rows(
            "SELECT source || ' ' || tool || ' ' || IFNULL(query, '-') || ' ' || results \
             || ' ' || (session_id = (SELECT id FROM sessions)) FROM reads ORDER BY id"
        ),
        vec![
            "mcp search wal 1 1",
            "mcp search nothing here 0 1",
            "mcp get - 1 1",
            "mcp list - 1 1",
        ]
    );
    assert_eq!(
        s.rows("SELECT read_id || ' ' || entry_id || ' ' || rank FROM read_hits ORDER BY read_id"),
        vec![format!("1 {id} 1"), format!("3 {id} 1")]
    );
    s.finish();
}

// Check that the session is written when the process starts, before the
// client sends anything, and then gains its client from initialize, its
// first call from a tool call that fails (tools/list does not count), and
// its end when input ends.
#[test]
fn session_lives_with_the_process() {
    let mut s = Session::spawn();
    let db = s._tmp.path().join("munin.db");
    // Until the server has created and migrated the file, it is not opened
    // here, so the test does not create it first.
    let written = || {
        db.exists()
            && rusqlite::Connection::open(&db)
                .and_then(|c| c.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)))
                .is_ok_and(|n: i64| n > 0)
    };
    for _ in 0..100 {
        if written() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        s.session_row(),
        "client=- launcher_pid=1 first_call=- ended=-"
    );

    let init = s.request(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "munin-test", "version": "0" }
        }),
    );
    assert!(init.get("result").is_some(), "{init}");
    s.notify("notifications/initialized");
    s.request("tools/list", json!({}));
    assert_eq!(
        s.session_row(),
        "client=munin-test launcher_pid=1 first_call=- ended=-"
    );

    s.err("no_such_tool", json!({}));
    assert_eq!(
        s.session_row(),
        "client=munin-test launcher_pid=1 first_call=1 ended=-"
    );
    s.close();
    assert_eq!(
        s.session_row(),
        "client=munin-test launcher_pid=1 first_call=1 ended=1"
    );
}

// Check that each read keeps the conversation id its tool call sent under a
// known key, Codex's threadId or OpenCode's sessionID, and none without one;
// and that reading _meta adds nothing to the tools' input schemas.
#[test]
fn reads_keep_the_conversation_id() {
    let mut s = Session::start();
    let id = s.ok(
        "append_memory",
        json!({ "kind": "note", "summary": "wal mode" }),
    )["id"]
        .as_i64()
        .unwrap();
    let calls = [
        (
            "search_memory",
            json!({ "query": "wal" }),
            json!({ "threadId": "t-1", "sessionId": "t-1", "callId": "c-1" }),
        ),
        (
            "get_entry",
            json!({ "id": id }),
            json!({ "ai.opencode/sessionID": "ses_1" }),
        ),
        ("list_memory", json!({}), json!({ "progressToken": 7 })),
    ];
    for (tool, arguments, meta) in calls {
        let response = s.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments, "_meta": meta }),
        );
        assert_ne!(response["result"]["isError"], true, "{tool}: {response}");
    }
    assert_eq!(
        s.rows("SELECT tool || ' ' || IFNULL(conversation, '-') FROM reads ORDER BY id"),
        vec!["search t-1", "get ses_1", "list -"]
    );

    let tools = s.request("tools/list", json!({}));
    for tool in tools["result"]["tools"].as_array().unwrap() {
        let properties = tool["inputSchema"]["properties"].to_string();
        assert!(
            !properties.contains("meta"),
            "{}: {properties}",
            tool["name"]
        );
    }
    s.finish();
}

// Check that without initialize the client's name comes from the _meta of
// its first request, as Claude Code and OpenCode send it.
#[test]
fn session_client_from_request_meta() {
    let mut s = Session::spawn();
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "inline-test", "version": "0" }
    });
    let listed = s.request("tools/list", json!({ "_meta": meta }));
    assert!(listed.get("result").is_some(), "{listed}");
    s.close();
    assert_eq!(
        s.session_row(),
        "client=inline-test launcher_pid=1 first_call=- ended=1"
    );
}

// Check the whole loop an agent goes through: record, search, read,
// supersede, retract.
#[test]
fn record_search_supersede_retract() {
    let mut s = Session::start();

    let first = s.ok(
        "append_memory",
        json!({
            "kind": "decision",
            "summary": "Retry failed uploads three times",
            "body": "Measured: the fourth try never succeeded.",
            "tags": ["Upload", "retry"]
        }),
    );
    assert_eq!(first["owner"]["project"], "scry-repo");
    assert_eq!(first["tags"], json!(["upload", "retry"]));
    let first_id = first["id"].as_i64().unwrap();

    let tags = s.ok("get_active_tags", json!({}));
    assert_eq!(tags[0]["tag"], "retry", "ties are broken by name");
    assert_eq!(tags[1]["tag"], "upload");

    let cards = s.ok("search_memory", json!({ "query": "upload retry" }));
    assert_eq!(cards.as_array().unwrap().len(), 1);
    assert_eq!(cards[0]["id"], first_id);

    let second = s.ok(
        "append_memory",
        json!({
            "kind": "decision",
            "summary": "Retry failed uploads five times",
            "supersedes": first_id
        }),
    );
    let second_id = second["id"].as_i64().unwrap();

    let old = s.ok("get_entry", json!({ "id": first_id }));
    assert_eq!(old["status"], "superseded");
    assert_eq!(old["superseded_by"], second_id);

    let retracted = s.ok(
        "retract_memory",
        json!({ "id": second_id, "reason": "uploads are idempotent now" }),
    );
    assert_eq!(retracted["status"], "retracted");

    let cards = s.ok("search_memory", json!({ "query": "uploads" }));
    assert!(cards.as_array().unwrap().is_empty());
    let cards = s.ok(
        "search_memory",
        json!({ "query": "uploads", "include_inactive": true }),
    );
    assert_eq!(cards.as_array().unwrap().len(), 2);

    s.finish();
}

// Check that append_memory and retract_memory answer without the body, that
// a replacement takes the fields it leaves out from the replaced entry and
// names them in inherited, that a fact needs its own summary, and that
// get_entry reads several entries with ids, in the order given.
#[test]
fn replace_with_one_field_and_read_several() {
    let mut s = Session::start();
    let first = s.ok(
        "append_memory",
        json!({
            "kind": "architecture",
            "summary": "Bench reads 400 MB/s",
            "body": "measured on the bench host",
            "tags": ["bench"]
        }),
    );
    assert!(first.get("body").is_none(), "{first}");
    assert!(first.get("events").is_none(), "{first}");
    assert!(first.get("inherited").is_none(), "{first}");
    assert_eq!(first["summary"], "Bench reads 400 MB/s");
    let first_id = first["id"].as_i64().unwrap();

    let err = s.err(
        "append_memory",
        json!({ "supersedes": first_id, "kind": "fact" }),
    );
    assert!(err.contains("summary") && err.contains("fact"), "{err}");
    let second = s.ok(
        "append_memory",
        json!({ "supersedes": first_id, "kind": "fact", "summary": "Bench reads 410 MB/s" }),
    );
    assert_eq!(second["kind"], "fact");
    assert_eq!(second["tags"], json!(["bench"]));
    assert_eq!(second["inherited"], json!(["body", "tags"]));
    let second_id = second["id"].as_i64().unwrap();

    let err = s.err(
        "append_memory",
        json!({ "supersedes": second_id, "body": "re-checked" }),
    );
    assert!(err.contains("summary"), "the old kind counts too: {err}");
    let third = s.ok(
        "append_memory",
        json!({ "supersedes": second_id, "kind": "note", "tags": [] }),
    );
    assert_eq!(third["summary"], "Bench reads 410 MB/s");
    assert_eq!(third["tags"], json!([]), "an empty list drops the tags");
    assert_eq!(third["inherited"], json!(["summary", "body"]));
    let third_id = third["id"].as_i64().unwrap();

    let both = s.ok("get_entry", json!({ "ids": [third_id, first_id] }));
    assert_eq!(both[0]["id"], third_id);
    assert_eq!(both[0]["body"], "measured on the bench host");
    assert_eq!(both[1]["status"], "superseded");

    let retracted = s.ok(
        "retract_memory",
        json!({ "id": third_id, "reason": "bench host replaced" }),
    );
    assert_eq!(retracted["status"], "retracted");
    assert!(retracted.get("body").is_none(), "{retracted}");

    let err = s.err("append_memory", json!({ "summary": "no kind" }));
    assert!(err.contains("kind") && err.contains("supersedes"), "{err}");
    let err = s.err("get_entry", json!({ "id": 1, "ids": [1] }));
    assert!(err.contains("not both"), "{err}");
    let err = s.err(
        "get_entry",
        json!({ "ids": (1..=16).collect::<Vec<i64>>() }),
    );
    assert!(err.contains("expected 1 to 15"), "{err}");
    let err = s.err("get_entry", json!({}));
    assert!(err.contains("invalid id"), "{err}");

    s.finish();
}

// Check that an older decision is listed before a newer note, and that the
// total shows what a limit left out.
#[test]
fn list_memory_without_a_query() {
    let mut s = Session::start();
    let decision = s.ok(
        "append_memory",
        json!({ "kind": "decision", "summary": "Use SQLite" }),
    )["id"]
        .clone();
    let note = s.ok(
        "append_memory",
        json!({ "kind": "note", "summary": "Slow CI" }),
    )["id"]
        .clone();

    let listed = s.ok("list_memory", json!({}));
    assert_eq!(listed["total"], 2);
    assert_eq!(listed["returned"], 2);
    assert_eq!(listed["entries"][0]["id"], decision);
    assert_eq!(listed["entries"][1]["id"], note);
    assert_eq!(listed["entries"][0]["owner"]["project"], "scry-repo");

    let listed = s.ok("list_memory", json!({ "limit": 1 }));
    assert_eq!(listed["total"], 2);
    assert_eq!(listed["returned"], 1);

    let err = s.err("list_memory", json!({ "limit": 500 }));
    assert!(err.contains("expected 1 to 200"), "{err}");

    s.finish();
}

#[test]
fn errors_tell_the_agent_what_to_fix() {
    let mut s = Session::start();

    let err = s.err("append_memory", json!({ "kind": "note", "summary": "  " }));
    assert!(err.contains("invalid summary"), "{err}");

    let err = s.err("append_memory", json!({ "kind": "adr", "summary": "x" }));
    assert!(err.contains("decision") && err.contains("note"), "{err}");

    let err = s.err("get_entry", json!({ "id": 999 }));
    assert!(err.contains("entry 999 not found"), "{err}");

    let err = s.err(
        "search_memory",
        json!({ "query": "x", "scope": "all", "group": "g" }),
    );
    assert!(err.contains("only be given with scope group"), "{err}");

    s.finish();
}

// Check that a server whose database a newer munin migrated meanwhile stops
// serving and tells the agent to reconnect it.
#[test]
fn newer_schema_on_a_running_server() {
    let mut s = Session::start();
    s.ok("search_memory", json!({ "query": "x" }));

    rusqlite::Connection::open(s._tmp.path().join("munin.db"))
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();

    let err = s.err("search_memory", json!({ "query": "x" }));
    assert!(err.contains("schema 99"), "{err}");
    assert!(err.contains("Reconnect the munin MCP server"), "{err}");

    s.finish();
}

#[test]
fn project_override_and_groups() {
    let mut s = Session::start();
    let entry = s.ok(
        "append_memory",
        json!({ "kind": "note", "summary": "event bus", "project": "billing" }),
    );
    assert_eq!(entry["owner"]["project"], "billing");

    let groups = s.ok("list_groups", json!({ "project": "billing" }));
    assert!(groups.as_array().unwrap().is_empty());

    let err = s.err(
        "append_memory",
        json!({ "kind": "note", "summary": "x", "group": "platform" }),
    );
    assert!(err.contains("group platform not found"), "{err}");

    s.finish();
}

#[test]
fn mcp_contract() {
    let mut s = Session::start();
    let mut response = s.request("tools/list", json!({}));
    let tools = response["result"]["tools"].as_array_mut().unwrap();
    tools.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let added = s.ok(
        "append_memory",
        json!({
            "kind":"decision", "summary":"Use WAL", "tags":["storage"], "body":"Details"
        }),
    );
    let id = added["id"].as_i64().unwrap();
    let search = s.ok("search_memory", json!({"query":"wal"}));
    let list = s.ok("list_memory", json!({}));
    let tags = s.ok("get_active_tags", json!({}));
    let groups = s.ok("list_groups", json!({}));
    let replaced = s.ok(
        "append_memory",
        json!({"supersedes":id,"summary":"Use WAL again"}),
    );
    let get = s.ok("get_entry", json!({"id":id}));
    let retracted = s.ok(
        "retract_memory",
        json!({"id":replaced["id"], "reason":"obsolete"}),
    );
    let many = s.ok("get_entry", json!({"ids":[id,replaced["id"]]}));
    s.finish();
    contracts::check(
        "mcp.json",
        json!({
            "tools":tools, "instructions":munin::protocol::TEXT.lines().collect::<Vec<_>>(),
            "results":{
                "append_memory":added, "supersede":replaced, "get_entry":get, "get_many":many,
                "search_memory":search, "list_memory":list, "get_active_tags":tags,
                "list_groups":groups, "retract_memory":retracted
            }
        }),
    );
}
