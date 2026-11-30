// Check that an ancestor laid out like pi keeps its environment out of the
// trace and is recorded as the launcher of the session. pi (Node) rewrites
// its argv as "pi" padded with NULs; a process run
// with argv ["pi", "", ""] has the same bytes. libtest would read the empty
// arguments as name filters, so this test has its own main: run plainly it is
// the test, run with FAKE_PI set it is the fake pi that starts `munin serve`.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use serde_json::Value;

const FAKE_PI: &str = "MUNIN_TEST_FAKE_PI";

fn main() {
    if std::env::var_os(FAKE_PI).is_some() {
        fake_pi();
    } else {
        test();
    }
}

// Starts `munin serve` with the environment it was given, closes its input
// and waits for it to end.
fn fake_pi() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_munin"))
        .arg("serve")
        .env_remove(FAKE_PI)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start munin serve");
    drop(child.stdin.take());
    child.wait().expect("wait for munin serve");
}

fn test() {
    let tmp = tempfile::tempdir().unwrap();
    let trace = tmp.path().join("trace.jsonl");
    let mut fake = Command::new(std::env::current_exe().unwrap())
        .arg0("pi")
        .args(["", ""])
        .current_dir(tmp.path())
        .env(FAKE_PI, "1")
        .env("HOME", tmp.path())
        .env("MUNIN_DB", tmp.path().join("munin.db"))
        .env("MUNIN_PROJECT", "scry")
        .env("MUNIN_TRACE", &trace)
        .env_remove("MUNIN_HALF_LIFE_DAYS")
        .env_remove("MUNIN_CONFIG")
        .spawn()
        .unwrap();
    let fake_pid = fake.id();
    let status = fake.wait().unwrap();
    assert!(status.success(), "fake pi: {status}");

    let text = std::fs::read_to_string(&trace).unwrap();
    let start: Value = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|event| event["event"] == "start")
        .expect("a start event");
    assert_eq!(start["ancestors"][0]["cmdline"], serde_json::json!(["pi"]));

    // The fake pi is also the launcher the usage log records.
    let (launcher, pid): (String, u32) = rusqlite::Connection::open(tmp.path().join("munin.db"))
        .unwrap()
        .query_row("SELECT launcher, launcher_pid FROM sessions", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!((launcher.as_str(), pid), ("pi", fake_pid));
    println!("argv_pi: ok");
}
