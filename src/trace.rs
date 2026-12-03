//! `MUNIN_TRACE`: what a client sends `munin serve` and what it gets back,
//! one JSON object per line, for finding out why a client does not connect.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::process::ProcessInfo;
use crate::time::now_ms;

/// The trace file. Every line is one `write` to a file opened for appending,
/// so several `munin serve` processes can share it; each line names its pid.
pub struct Trace {
    file: Mutex<File>,
    pid: u32,
    salt: String,
}

impl Trace {
    /// Opens `path` for appending, creating it readable by the owner only:
    /// command lines of the ancestors may hold secrets.
    pub fn open(path: &Path) -> std::io::Result<Arc<Self>> {
        let salt = file_salt(path)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        Ok(Arc::new(Trace {
            file: Mutex::new(file),
            pid: std::process::id(),
            salt,
        }))
    }

    /// The first 8 hex digits of SHA-256 over the file's salt and `value`.
    fn short_hash(&self, value: &str) -> String {
        let digest = Sha256::new()
            .chain_update(&self.salt)
            .chain_update(value)
            .finalize();
        digest[..4].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The process started, under these ancestors (nearest first), with
    /// their command lines redacted; also its working directory and the
    /// names of its environment variables, never their values.
    pub fn start(&self, ancestors: &[ProcessInfo]) {
        let ancestors: Vec<ProcessInfo> = ancestors
            .iter()
            .map(|process| ProcessInfo {
                cmdline: redact(&process.cmdline),
                ..process.clone()
            })
            .collect();
        let mut env: Vec<String> = std::env::vars_os()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        env.sort();
        let cwd = std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .ok();
        self.event(
            "start",
            json!({ "ancestors": ancestors, "cwd": cwd, "env": env }),
        );
    }

    /// The process ends: `eof`, `sigterm`, `sighup`, `sigint` or what the
    /// server loop reported.
    pub fn end(&self, reason: &str) {
        self.event("end", json!({ "reason": reason }));
    }

    /// One JSON-RPC line read from the client.
    pub fn incoming(&self, line: &[u8]) {
        self.event(
            "in",
            describe_incoming(line, &|value| self.short_hash(value)),
        );
    }

    /// One JSON-RPC line sent to the client.
    pub fn outgoing(&self, line: &[u8]) {
        if let Some(fields) = describe_outgoing(line) {
            self.event("out", fields);
        }
    }

    fn event(&self, event: &str, fields: Value) {
        let mut line = Map::new();
        line.insert("at".into(), now_ms().into());
        line.insert("pid".into(), self.pid.into());
        line.insert("event".into(), event.into());
        if let Value::Object(fields) = fields {
            line.extend(fields);
        }
        let mut bytes = Value::Object(line).to_string().into_bytes();
        bytes.push(b'\n');
        // Tracing must never break the server: a failed write is dropped.
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(&bytes);
        }
    }
}

/// The salt of the trace file at `path`. The process that creates the file
/// draws it and writes it as the first line, the others read it back, so
/// hashes match within one file and never across files. A file that starts
/// with something else gets a salt per process.
fn file_salt(path: &Path) -> std::io::Result<String> {
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(mut file) => {
            let salt = random_hex()?;
            let line = json!({
                "at": now_ms(), "pid": std::process::id(), "event": "salt", "salt": salt
            });
            file.write_all(format!("{line}\n").as_bytes())?;
            Ok(salt)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // The creator may not have written its line yet.
            for _ in 0..50 {
                let mut first = String::new();
                BufReader::new(File::open(path)?).read_line(&mut first)?;
                if first.ends_with('\n') {
                    let salt = serde_json::from_str::<Value>(&first)
                        .ok()
                        .and_then(|line| line.get("salt")?.as_str().map(str::to_owned));
                    return salt.map_or_else(random_hex, Ok);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            random_hex()
        }
        Err(e) => Err(e),
    }
}

fn random_hex() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// `_meta` keys whose values are traced as short hashes: a client's ids for
/// its session and conversation, compared without being written down.
const HASHED_META_KEYS: [&str; 2] = ["sessionId", "threadId"];

const REDACTED: &str = "<redacted>";

/// Words in a flag name that mark its value as a secret.
const SECRET_FLAG_WORDS: [&str; 6] = ["token", "key", "secret", "password", "passwd", "auth"];

/// Command line arguments with possible secrets replaced: `NAME=value`, an
/// environment variable read as an argument when the argv boundary was lost,
/// and the value of a secret-looking flag, as `--flag=value` or `--flag value`.
fn redact(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut hide_next = false;
    for arg in args {
        if std::mem::take(&mut hide_next) {
            out.push(REDACTED.to_owned());
        } else if let Some((name, _)) = arg.split_once('=')
            && (is_env_name(name) || is_secret_flag(name))
        {
            out.push(format!("{name}={REDACTED}"));
        } else {
            hide_next = !arg.contains('=') && is_secret_flag(arg);
            out.push(arg.clone());
        }
    }
    out
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_secret_flag(arg: &str) -> bool {
    let Some(name) = arg.strip_prefix('-') else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    SECRET_FLAG_WORDS.iter().any(|word| name.contains(word))
}

/// Method, id, protocol version, client name and tool name of a message from
/// the client, with the names of its `_meta` keys, `hash` of the values of
/// [`HASHED_META_KEYS`] and, for `initialize`, the names of every key in its
/// params. Tool arguments are left out: they hold memory content.
fn describe_incoming(line: &[u8], hash: &dyn Fn(&str) -> String) -> Value {
    let Ok(Value::Object(message)) = serde_json::from_slice::<Value>(line) else {
        return json!({ "unparsed": String::from_utf8_lossy(line).chars().take(200).collect::<String>() });
    };
    let params = message.get("params");
    let meta = params.and_then(|p| p.get("_meta"));
    let mut out = Map::new();
    copy(&mut out, "method", message.get("method"));
    copy(&mut out, "id", message.get("id"));
    copy(
        &mut out,
        "protocol",
        params
            .and_then(|p| p.get("protocolVersion"))
            .or_else(|| meta.and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))),
    );
    copy(
        &mut out,
        "client",
        params
            .and_then(|p| p.get("clientInfo"))
            .or_else(|| meta.and_then(|m| m.get("io.modelcontextprotocol/clientInfo"))),
    );
    if message.get("method").and_then(Value::as_str) == Some("tools/call") {
        copy(&mut out, "tool", params.and_then(|p| p.get("name")));
    }
    if let Some(Value::Object(meta)) = meta {
        let mut keys: Vec<&String> = meta.keys().collect();
        keys.sort();
        out.insert("meta_keys".into(), json!(keys));
        let hashes: Map<String, Value> = HASHED_META_KEYS
            .iter()
            .filter_map(|key| {
                let value = meta.get(*key)?;
                let text = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                Some(((*key).to_owned(), hash(&text).into()))
            })
            .collect();
        if !hashes.is_empty() {
            out.insert("meta_hashes".into(), Value::Object(hashes));
        }
    }
    if message.get("method").and_then(Value::as_str) == Some("initialize")
        && let Some(params) = params
    {
        let mut names = Vec::new();
        key_paths(params, "", &mut names);
        names.sort();
        out.insert("params_keys".into(), json!(names));
    }
    if !message.contains_key("method") {
        out.insert("response".into(), true.into());
    }
    Value::Object(out)
}

/// The path of every key under `value`, dotted, objects followed to the
/// bottom; arrays and values are not looked into.
fn key_paths(value: &Value, prefix: &str, out: &mut Vec<String>) {
    if let Value::Object(object) = value {
        for (key, inner) in object {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            out.push(path.clone());
            key_paths(inner, &path, out);
        }
    }
}

/// Errors and the negotiated protocol version of messages to the client;
/// other results are not traced.
fn describe_outgoing(line: &[u8]) -> Option<Value> {
    let Ok(Value::Object(message)) = serde_json::from_slice::<Value>(line) else {
        return None;
    };
    let mut out = Map::new();
    copy(&mut out, "id", message.get("id"));
    if let Some(error) = message.get("error") {
        copy(&mut out, "error_code", error.get("code"));
        copy(&mut out, "error", error.get("message"));
        return Some(Value::Object(out));
    }
    let result = message.get("result")?;
    if let Some(protocol) = result.get("protocolVersion") {
        out.insert("protocol".into(), protocol.clone());
    } else {
        // server/discover answers without a handshake: the versions offered,
        // and below whether instructions went out, not their text.
        out.insert("versions".into(), result.get("supportedVersions")?.clone());
    }
    if let Some(instructions) = result.get("instructions").and_then(Value::as_str) {
        out.insert("instructions_chars".into(), instructions.len().into());
    }
    Some(Value::Object(out))
}

fn copy(out: &mut Map<String, Value>, key: &str, value: Option<&Value>) {
    if let Some(value) = value {
        out.insert(key.into(), value.clone());
    }
}

/// Splits bytes into lines and hands each complete one to `emit`.
#[derive(Default)]
struct Lines {
    pending: Vec<u8>,
}

impl Lines {
    fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(&[u8])) {
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = line.trim_ascii();
            if !line.is_empty() {
                emit(line);
            }
        }
    }
}

/// Passes reads through unchanged and traces every line read.
pub struct TraceRead<R> {
    inner: R,
    trace: Arc<Trace>,
    lines: Lines,
}

impl<R> TraceRead<R> {
    pub fn new(inner: R, trace: Arc<Trace>) -> Self {
        TraceRead {
            inner,
            trace,
            lines: Lines::default(),
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for TraceRead<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let polled = Pin::new(&mut this.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            let trace = &this.trace;
            this.lines
                .feed(&buf.filled()[before..], |line| trace.incoming(line));
        }
        polled
    }
}

/// Passes writes through unchanged and traces every line written.
pub struct TraceWrite<W> {
    inner: W,
    trace: Arc<Trace>,
    lines: Lines,
}

impl<W> TraceWrite<W> {
    pub fn new(inner: W, trace: Arc<Trace>) -> Self {
        TraceWrite {
            inner,
            trace,
            lines: Lines::default(),
        }
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for TraceWrite<W> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(written)) = polled {
            let trace = &this.trace;
            this.lines
                .feed(&buf[..written], |line| trace.outgoing(line));
        }
        polled
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incoming_keeps_names_and_drops_arguments() {
        let call = br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_memory","arguments":{"query":"secret words"},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"pi","version":"1"}}}}"#;
        let described = describe_incoming(call, &|_| unreachable!());
        assert_eq!(described["method"], "tools/call");
        assert_eq!(described["tool"], "search_memory");
        assert_eq!(described["protocol"], "2026-07-28");
        assert_eq!(described["client"]["name"], "pi");
        assert!(!described.to_string().contains("secret"));
        assert_eq!(
            described["meta_keys"],
            json!([
                "io.modelcontextprotocol/clientInfo",
                "io.modelcontextprotocol/protocolVersion"
            ])
        );
        assert!(described.get("params_keys").is_none());
    }

    #[test]
    fn initialize_lists_every_param_key_without_values() {
        let init = br#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{"roots":{"listChanged":true},"x":["secret-a"]},"clientInfo":{"name":"codex","version":"secret-b"}}}"#;
        let described = describe_incoming(init, &|_| unreachable!());
        assert_eq!(
            described["params_keys"],
            json!([
                "capabilities",
                "capabilities.roots",
                "capabilities.roots.listChanged",
                "capabilities.x",
                "clientInfo",
                "clientInfo.name",
                "clientInfo.version",
                "protocolVersion"
            ])
        );
        let names = described["params_keys"].to_string();
        assert!(!names.contains("secret") && !names.contains("2025-06-18"));
    }

    #[test]
    fn incoming_hashes_session_and_thread_ids() {
        let call = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_memory","_meta":{"sessionId":"secret-s","threadId":"secret-t","callId":"c"}}}"#;
        let described = describe_incoming(call, &|value| format!("h{}", value.len()));
        assert_eq!(
            described["meta_hashes"],
            json!({ "sessionId": "h8", "threadId": "h8" })
        );
        assert!(!described.to_string().contains("secret"));
    }

    #[test]
    fn salt_is_shared_within_a_file_and_differs_across_files() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.jsonl");
        let first = Trace::open(&a).unwrap();
        let second = Trace::open(&a).unwrap();
        let other = Trace::open(&tmp.path().join("b.jsonl")).unwrap();
        assert_eq!(first.short_hash("thread-1"), second.short_hash("thread-1"));
        assert_ne!(first.short_hash("thread-1"), other.short_hash("thread-1"));
        assert_ne!(first.short_hash("thread-1"), first.short_hash("thread-2"));
        assert_eq!(first.short_hash("thread-1").len(), 8);
        let text = std::fs::read_to_string(&a).unwrap();
        let line: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(line["event"], "salt");
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn outgoing_keeps_errors_and_the_negotiated_version() {
        let error =
            br#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"missing _meta"}}"#;
        let described = describe_outgoing(error).unwrap();
        assert_eq!(described["error_code"], -32602);
        let init = br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{}}}"#;
        assert_eq!(describe_outgoing(init).unwrap()["protocol"], "2025-06-18");
        let plain = br#"{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}"#;
        assert!(describe_outgoing(plain).is_none());
    }

    #[test]
    fn outgoing_keeps_discover_versions_and_instructions_size() {
        let discover = br#"{"jsonrpc":"2.0","id":"server-discover-probe-1","result":{"resultType":"complete","supportedVersions":["2026-07-28","2025-11-25"],"capabilities":{},"instructions":"secret text","ttlMs":0,"cacheScope":"private"}}"#;
        let described = describe_outgoing(discover).unwrap();
        assert_eq!(described["versions"], json!(["2026-07-28", "2025-11-25"]));
        assert_eq!(described["instructions_chars"], 11);
        assert!(!described.to_string().contains("secret"));
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn redact_hides_environment_and_secret_flags() {
        assert_eq!(
            redact(&args(&["pi", "MESSAGING_TOKEN=abc", "_X=1", "PATH=/bin"])),
            args(&[
                "pi",
                "MESSAGING_TOKEN=<redacted>",
                "_X=<redacted>",
                "PATH=<redacted>"
            ])
        );
        assert_eq!(
            redact(&args(&[
                "tool",
                "--api-key=abc",
                "--token",
                "abc",
                "-p",
                "x"
            ])),
            args(&[
                "tool",
                "--api-key=<redacted>",
                "--token",
                "<redacted>",
                "-p",
                "x"
            ])
        );
        assert_eq!(
            redact(&args(&[
                "tool",
                "--Password",
                "abc",
                "--secret",
                "abc",
                "--auth-header=Bearer abc"
            ])),
            args(&[
                "tool",
                "--Password",
                "<redacted>",
                "--secret",
                "<redacted>",
                "--auth-header=<redacted>"
            ])
        );
    }

    // Check that redaction closes a lost argv boundary: a setproctitle-style
    // title overwrote the NULs between arguments, so parsing alone reads the
    // environment as arguments on both platforms.
    #[test]
    fn redact_hides_environment_behind_a_rewritten_title() {
        let mut procargs2 = 2i32.to_ne_bytes().to_vec();
        procargs2.extend_from_slice(b"/usr/bin/x\0\0title with spaces   \0KEY=secret-1\0");
        let macos = crate::process::procargs2_args(&procargs2).unwrap();
        let linux = crate::process::split_nul(b"title with spaces   \0KEY=secret-1\0");
        for parsed in [macos, linux] {
            assert!(parsed.concat().contains("secret-1"), "{parsed:?}");
            assert!(!redact(&parsed).concat().contains("secret-1"));
        }
    }

    #[test]
    fn redact_keeps_plain_arguments() {
        let plain = args(&[
            "claude", "--resume", "e514138f", "-c", "a = b", "1=2", "--x=y",
        ]);
        assert_eq!(redact(&plain), plain);
    }

    #[test]
    fn lines_survive_split_reads() {
        let mut lines = Lines::default();
        let mut seen = Vec::new();
        lines.feed(b"{\"a\":1}\n{\"b\"", |l| seen.push(l.to_vec()));
        lines.feed(b":2}\n", |l| seen.push(l.to_vec()));
        assert_eq!(seen, vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]);
    }
}
