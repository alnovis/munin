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
}

impl Store {
    /// Records the start of a `munin serve` session and returns its id.
    pub fn start_session(
        &mut self,
        client: Option<&str>,
        project: Option<&str>,
        now_ms: i64,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO sessions (started_at, client, project) VALUES (?1, ?2, ?3)",
            params![now_ms, client, project],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Writes one read and its hits in one transaction, so a failure leaves
    /// no partial row. Callers ignore the error: a read that cannot be logged
    /// still returns its result.
    pub fn record_read(&mut self, read: &LoggedRead, now_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO reads (session_id, source, tool, query, project, results, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                read.session,
                read.source.as_str(),
                read.kind.as_str(),
                read.query,
                read.project,
                read.results as i64,
                now_ms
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
