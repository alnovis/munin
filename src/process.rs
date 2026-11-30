//! The processes above `munin serve`: which client started it.

use serde::Serialize;

/// Ancestors are followed at most this far up.
const MAX_DEPTH: usize = 16;

/// One process: its id, its parent, when it started and how it was run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    /// Start time in Unix seconds, the same on every platform, so a process
    /// is identified by `(pid, started_at)` even after its pid is reused.
    pub started_at: Option<i64>,
    pub cmdline: Vec<String>,
}

/// The parent of this process and its ancestors, nearest first, up to init.
/// Read once at start: a parent that exits leaves this process to pid 1.
pub fn ancestors() -> Vec<ProcessInfo> {
    let mut chain = Vec::new();
    let mut pid = std::os::unix::process::parent_id();
    while pid > 1 && chain.len() < MAX_DEPTH {
        let Some(process) = info(pid) else { break };
        pid = process.ppid;
        chain.push(process);
    }
    chain
}

/// The process that launched `munin serve`, as the usage log records it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Launcher {
    /// The recognised client, `None` when no ancestor is one.
    pub name: Option<&'static str>,
    /// That client's pid and start time, or the direct parent's when no
    /// client is recognised.
    pub pid: Option<u32>,
    pub started_at: Option<i64>,
}

/// The nearest ancestor recognised as a client by the base name of its first
/// argument, or the direct parent, unnamed, when none is.
pub fn launcher(ancestors: &[ProcessInfo]) -> Launcher {
    let named = ancestors
        .iter()
        .find_map(|process| client_name(&process.cmdline).map(|name| (Some(name), process)));
    match named.or_else(|| ancestors.first().map(|parent| (None, parent))) {
        Some((name, process)) => Launcher {
            name,
            pid: Some(process.pid),
            started_at: process.started_at,
        },
        None => Launcher::default(),
    }
}

fn client_name(cmdline: &[String]) -> Option<&'static str> {
    let first = cmdline.first()?;
    match first.rsplit('/').next()? {
        "claude" => Some("claude-code"),
        "codex" => Some("codex"),
        "opencode" => Some("opencode"),
        "pi" => Some("pi"),
        _ => None,
    }
}

/// What the system says about `pid`, or `None` when it cannot be read.
pub fn info(pid: u32) -> Option<ProcessInfo> {
    let (ppid, started_at) = parent_and_start(pid)?;
    Some(ProcessInfo {
        pid,
        ppid,
        started_at,
        cmdline: cmdline(pid).unwrap_or_default(),
    })
}

#[cfg(target_os = "linux")]
fn parent_and_start(pid: u32) -> Option<(u32, Option<i64>)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name in parentheses may hold spaces; fields follow the last ')'.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let ppid = fields.get(1)?.parse().ok()?;
    let started_at = fields
        .get(19)
        .and_then(|ticks| ticks.parse::<i64>().ok())
        .and_then(|ticks| {
            let boot = std::fs::read_to_string("/proc/stat").ok()?;
            let boot: i64 = boot
                .lines()
                .find_map(|line| line.strip_prefix("btime "))?
                .trim()
                .parse()
                .ok()?;
            // SAFETY: sysconf only reads a configuration value.
            let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
            (per_second > 0).then(|| boot + ticks / per_second)
        });
    Some((ppid, started_at))
}

#[cfg(target_os = "linux")]
fn cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(split_nul(&raw))
}

#[cfg(target_os = "macos")]
fn parent_and_start(pid: u32) -> Option<(u32, Option<i64>)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is a proc_bsdinfo of exactly the size passed.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (written == size).then(|| (info.pbi_ppid, i64::try_from(info.pbi_start_tvsec).ok()))
}

#[cfg(target_os = "macos")]
fn cmdline(pid: u32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: libc::size_t = 0;
    // SAFETY: a null buffer asks only for the size.
    let sized = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if sized != 0 || size < 4 {
        return None;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: the buffer holds `size` bytes, as passed.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    buf.truncate(size);
    procargs2_args(&buf)
}

/// The arguments in a `KERN_PROCARGS2` buffer: argc, the executable path,
/// NUL padding, then argc arguments, each ending in NUL, then the environment.
/// Exactly argc fields are taken, empty ones included: a process that rewrote
/// its argv as a short title padded with NULs (Node does) would otherwise
/// have its environment read as arguments.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn procargs2_args(buf: &[u8]) -> Option<Vec<String>> {
    let argc = usize::try_from(i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &buf[4..];
    let after_path = rest.iter().position(|&b| b == 0)?;
    let args_start = after_path + rest[after_path..].iter().position(|&b| b != 0)?;
    Some(
        rest[args_start..]
            .split(|&b| b == 0)
            .take(argc)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect(),
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn parent_and_start(_pid: u32) -> Option<(u32, Option<i64>)> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn cmdline(_pid: u32) -> Option<Vec<String>> {
    None
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn split_nul(raw: &[u8]) -> Vec<String> {
    raw.split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Check that this test process is found as its own child's parent: the
    // test binary sees its parent, with a start time and a command line.
    #[test]
    fn reads_own_process_and_parent() {
        let me = info(std::process::id()).expect("own process");
        assert_eq!(me.ppid, std::os::unix::process::parent_id());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let started = me.started_at.expect("start time");
        assert!(started <= now && started > now - 3600, "{started} vs {now}");
        assert!(!me.cmdline.is_empty());

        let chain = ancestors();
        assert_eq!(chain.first().map(|p| p.pid), Some(me.ppid));
    }

    #[test]
    fn splits_nul_separated_arguments() {
        assert_eq!(
            split_nul(b"claude\0--resume\0abc\0\0"),
            vec!["claude", "--resume", "abc"]
        );
    }

    fn process(pid: u32, started_at: i64, cmdline: &[&str]) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid: pid + 1,
            started_at: Some(started_at),
            cmdline: cmdline.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn launcher_is_the_nearest_recognised_client() {
        let chain = [
            process(10, 100, &["/bin/zsh", "-c", "munin serve"]),
            process(11, 101, &["/opt/codex/bin/codex", "app-server", "--listen"]),
            process(12, 102, &["claude", "--resume", "x"]),
            process(13, 103, &["-fish", "--login"]),
        ];
        assert_eq!(
            launcher(&chain),
            Launcher {
                name: Some("codex"),
                pid: Some(11),
                started_at: Some(101)
            }
        );
        assert_eq!(launcher(&chain[2..]).name, Some("claude-code"));
        assert_eq!(
            launcher(&[process(20, 200, &["/opt/homebrew/bin/opencode", "serve"])]).name,
            Some("opencode")
        );
        assert_eq!(launcher(&[process(21, 201, &["pi"])]).name, Some("pi"));
    }

    #[test]
    fn launcher_falls_back_to_the_parent_unnamed() {
        let chain = [
            process(30, 300, &["/usr/bin/python3", "client.py"]),
            process(31, 301, &["-fish"]),
        ];
        assert_eq!(
            launcher(&chain),
            Launcher {
                name: None,
                pid: Some(30),
                started_at: Some(300)
            }
        );
        assert_eq!(launcher(&[]), Launcher::default());
        assert_eq!(launcher(&[process(32, 302, &["pirate"])]).name, None);
    }

    fn procargs2(argc: i32, rest: &[u8]) -> Vec<u8> {
        let mut buf = argc.to_ne_bytes().to_vec();
        buf.extend_from_slice(rest);
        buf
    }

    #[test]
    fn procargs2_takes_argc_arguments() {
        let buf = procargs2(3, b"/bin/zsh\0\0\0zsh\0-c\0echo\0HOME=/x\0");
        assert_eq!(procargs2_args(&buf).unwrap(), vec!["zsh", "-c", "echo"]);
    }

    #[test]
    fn procargs2_rewritten_argv_keeps_environment_out() {
        let buf = procargs2(2, b"/opt/bin/node\0\0pi\0\0\0\0\0\0\0\0\0X=secret\0");
        assert_eq!(procargs2_args(&buf).unwrap(), vec!["pi"]);
    }
}
