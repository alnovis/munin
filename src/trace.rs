//! `MUNIN_TRACE`: what a client sends `munin serve` and what it gets back,
//! one JSON object per line, for finding out why a client does not connect.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::process::ProcessInfo;
use crate::time::now_ms;

/// The trace file. Every line is one `write` to a file opened for appending,
/// so several `munin serve` processes can share it; each line names its pid.
pub struct Trace {
    file: Mutex<File>,
    pid: u32,
}

impl Trace {
    /// Opens `path` for appending, creating it readable by the owner only:
    /// command lines of the ancestors may hold secrets.
    pub fn open(path: &Path) -> std::io::Result<Arc<Self>> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        Ok(Arc::new(Trace {
            file: Mutex::new(file),
            pid: std::process::id(),
        }))
    }

    /// The process started, under these ancestors (nearest first), with
    /// their command lines redacted.
    pub fn start(&self, ancestors: &[ProcessInfo]) {
        let ancestors: Vec<ProcessInfo> = ancestors
            .iter()
            .map(|process| ProcessInfo {
                cmdline: redact(&process.cmdline),
                ..process.clone()
            })
            .collect();
        self.event("start", json!({ "ancestors": ancestors }));
    }

    /// The process ends: `eof`, `sigterm`, `sighup`, `sigint` or what the
    /// server loop reported.
    pub fn end(&self, reason: &str) {
        self.event("end", json!({ "reason": reason }));
    }

    /// One JSON-RPC line read from the client.
    pub fn incoming(&self, line: &[u8]) {
        self.event("in", describe_incoming(line));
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
/// the client. Tool arguments are left out: they hold memory content.
fn describe_incoming(line: &[u8]) -> Value {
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
    if !message.contains_key("method") {
        out.insert("response".into(), true.into());
    }
    Value::Object(out)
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
    let protocol = result.get("protocolVersion")?;
    out.insert("protocol".into(), protocol.clone());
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
        let described = describe_incoming(call);
        assert_eq!(described["method"], "tools/call");
        assert_eq!(described["tool"], "search_memory");
        assert_eq!(described["protocol"], "2026-07-28");
        assert_eq!(described["client"]["name"], "pi");
        assert!(!described.to_string().contains("secret"));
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
