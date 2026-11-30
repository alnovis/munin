use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

// A `munin serve` with its own HOME, database and trace file, so it can never
// touch ~/.munin.
struct Server {
    _tmp: tempfile::TempDir,
    trace: PathBuf,
    // The value of MUNIN_PROJECT, made for this run so that no ancestor's
    // command line can hold it.
    project: String,
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Server {
    fn start() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let trace = tmp.path().join("trace.jsonl");
        let project = format!(
            "env-value-{}",
            tmp.path().file_name().unwrap().to_string_lossy()
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_munin"))
            .arg("serve")
            .current_dir(tmp.path())
            .env("HOME", &home)
            .env("MUNIN_DB", tmp.path().join("munin.db"))
            .env("MUNIN_PROJECT", &project)
            .env("MUNIN_TRACE", &trace)
            .env_remove("MUNIN_HALF_LIFE_DAYS")
            .env_remove("MUNIN_CONFIG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Server {
            _tmp: tmp,
            trace,
            project,
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, message: Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    // Sends a request and reads lines until its response.
    fn request(&mut self, message: Value) -> Value {
        let id = message["id"].clone();
        self.send(message);
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "server closed"
            );
            let response: Value = serde_json::from_str(&line).unwrap();
            if response["id"] == id {
                return response;
            }
        }
    }

    // Ends the server by closing its input and returns the trace.
    fn close(mut self) -> (Vec<Value>, PathBuf, tempfile::TempDir) {
        drop(self.stdin.take());
        assert!(self.child.wait().unwrap().success());
        (read_trace(&self.trace), self.trace, self._tmp)
    }
}

fn read_trace(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn events<'a>(trace: &'a [Value], event: &str) -> Vec<&'a Value> {
    trace.iter().filter(|e| e["event"] == event).collect()
}

fn initialize(id: i64) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "trace-test", "version": "0" }
        }
    })
}

// Check a session on the protocol with initialize: start with this test as
// the nearest ancestor, every message in, the negotiated version out, the
// tool name without its arguments, and the end on end of input.
#[test]
fn traces_a_session_with_initialize() {
    let mut server = Server::start();
    server.request(initialize(1));
    server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    server.request(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    server.request(json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "search_memory", "arguments": { "query": "secret words" } }
    }));
    let project = server.project.clone();
    let (trace, path, _tmp) = server.close();

    let start = events(&trace, "start");
    assert_eq!(start.len(), 1);
    assert_eq!(start[0]["ancestors"][0]["pid"], std::process::id());
    assert!(start[0]["ancestors"][0]["started_at"].is_i64());
    let cwd = Path::new(start[0]["cwd"].as_str().unwrap());
    assert_eq!(
        cwd.canonicalize().unwrap(),
        path.parent().unwrap().canonicalize().unwrap()
    );
    let env = start[0]["env"].as_array().unwrap();
    assert!(env.contains(&json!("MUNIN_PROJECT")), "{env:?}");

    let incoming = events(&trace, "in");
    let methods: Vec<&str> = incoming
        .iter()
        .map(|e| e["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        vec![
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call"
        ]
    );
    assert_eq!(incoming[0]["protocol"], "2025-06-18");
    assert_eq!(incoming[0]["client"]["name"], "trace-test");
    assert_eq!(
        incoming[0]["params_keys"],
        json!([
            "capabilities",
            "clientInfo",
            "clientInfo.name",
            "clientInfo.version",
            "protocolVersion"
        ])
    );
    assert_eq!(incoming[3]["tool"], "search_memory");

    let negotiated: Vec<&Value> = events(&trace, "out")
        .into_iter()
        .filter(|e| e.get("protocol").is_some())
        .collect();
    assert_eq!(negotiated.len(), 1);
    assert_eq!(negotiated[0]["id"], 1);

    let end = events(&trace, "end");
    assert_eq!(end.len(), 1);
    assert_eq!(end[0]["reason"], "eof");
    assert!(trace.iter().all(|e| e["pid"] == trace[0]["pid"]));

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("secret words"), "tool arguments stay out");
    assert!(!text.contains(&project), "environment values stay out");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

// Check a session on the protocol without initialize: requests carry the
// version and client in _meta, and a request the server refuses for missing
// metadata is traced together with the error it got.
#[test]
fn traces_requests_without_initialize_and_refusals() {
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "inline-test", "version": "0" }
    });
    let mut server = Server::start();
    let listed = server.request(json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "_meta": meta }
    }));
    assert!(listed.get("result").is_some(), "{listed}");
    let refused = server.request(json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/list",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
    }));
    assert!(refused.get("error").is_some(), "{refused}");
    let (trace, _, _tmp) = server.close();

    let incoming = events(&trace, "in");
    assert_eq!(incoming[0]["protocol"], "2026-07-28");
    assert_eq!(incoming[0]["client"]["name"], "inline-test");
    assert_eq!(incoming[0]["meta_keys"].as_array().unwrap().len(), 3);
    let errors: Vec<&Value> = events(&trace, "out")
        .into_iter()
        .filter(|e| e.get("error_code").is_some())
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["id"], 2);
    assert!(errors[0]["error"].is_string());
}

// Check that SIGTERM ends the server cleanly and is traced as the reason.
#[test]
fn traces_sigterm() {
    let mut server = Server::start();
    server.request(initialize(1));
    // SAFETY: sends a signal to the child this test started.
    let sent = unsafe { libc::kill(server.child.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(sent, 0);
    assert!(server.child.wait().unwrap().success());
    let trace = read_trace(&server.trace);
    assert_eq!(events(&trace, "end")[0]["reason"], "sigterm");
    let ended: i64 = rusqlite::Connection::open(server._tmp.path().join("munin.db"))
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE ended_at IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ended, 1, "the session records its end");
}
