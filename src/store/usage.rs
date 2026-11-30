use rusqlite::params;

use super::Store;
use crate::error::Result;

/// Where a read came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadSource {
    /// A tool call to `munin serve`.
    Mcp,
    /// A command line run, hooks included.
    Cli,
}

impl ReadSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ReadSource::Mcp => "mcp",
            ReadSource::Cli => "cli",
        }
    }
}

/// What was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadKind {
    Search,
    Get,
    List,
    Brief,
}

impl ReadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ReadKind::Search => "search",
            ReadKind::Get => "get",
            ReadKind::List => "list",
            ReadKind::Brief => "brief",
        }
    }
}

/// One read for the usage log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedRead<'a> {
    /// The `munin serve` session, `None` for the command line.
    pub session: Option<i64>,
    pub source: ReadSource,
    pub kind: ReadKind,
    /// The query text of a search.
    pub query: Option<&'a str>,
    /// The current project of the call, `None` in scope `all` without one.
    pub project: Option<&'a str>,
    pub results: usize,
    /// Entries returned, in rank order: every hit of a search, the one entry
    /// of a get. Empty for list and brief, whose overview is not a sign that
    /// an entry was used.
    pub hits: &'a [i64],
    /// The conversation id the client sent with the tool call, when it sends
    /// one under a known key.
    pub conversation: Option<&'a str>,
}

/// What is known about a `munin serve` process when it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionStart<'a> {
    /// The project resolved from the server's working directory.
    pub project: Option<&'a str>,
    /// The recognised client process that launched the server.
    pub launcher: Option<&'a str>,
    /// Pid and start time (Unix seconds) of that process, or of the direct
    /// parent when no client is recognised.
    pub launcher_pid: Option<u32>,
    pub launcher_started_at: Option<i64>,
}

impl Store {
    /// Records the start of a `munin serve` process and returns its session
    /// id.
    pub fn start_session(&mut self, start: &SessionStart, now_ms: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO sessions (started_at, project, launcher, launcher_pid, launcher_started_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                now_ms,
                start.project,
                start.launcher,
                start.launcher_pid,
                start.launcher_started_at
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Sets the name the client reported, unless one is already set.
    pub fn set_session_client(&mut self, session: i64, client: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET client = ?2 WHERE id = ?1 AND client IS NULL",
            params![session, client],
        )?;
        Ok(())
    }

    /// Sets when the first tool call arrived, unless it is already set.
    pub fn set_session_first_call(&mut self, session: i64, now_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET first_call_at = ?2 WHERE id = ?1 AND first_call_at IS NULL",
            params![session, now_ms],
        )?;
        Ok(())
    }

    /// Sets when the process ended, unless it is already set.
    pub fn end_session(&mut self, session: i64, now_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET ended_at = ?2 WHERE id = ?1 AND ended_at IS NULL",
            params![session, now_ms],
        )?;
        Ok(())
    }

    /// Writes one read and its hits in one transaction, so a failure leaves
    /// no partial row. Callers ignore the error: a read that cannot be logged
    /// still returns its result.
    pub fn record_read(&mut self, read: &LoggedRead, now_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO reads (session_id, source, tool, query, project, results, at, conversation)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                read.session,
                read.source.as_str(),
                read.kind.as_str(),
                read.query,
                read.project,
                read.results as i64,
                now_ms,
                read.conversation
            ],
        )?;
        let read_id = tx.last_insert_rowid();
        {
            let mut hit =
                tx.prepare("INSERT INTO read_hits (read_id, entry_id, rank) VALUES (?1, ?2, ?3)")?;
            for (rank, entry_id) in read.hits.iter().enumerate() {
                hit.execute(params![read_id, entry_id, rank as i64 + 1])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
