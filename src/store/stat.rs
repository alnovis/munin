use rusqlite::named_params;

use super::search::{KindCounts, LOG_SCOPE_FILTER, MS_PER_DAY, SCOPE_FILTER, SCOPE_PROJECT, Scope};
use super::{Store, owner_from_columns};
use crate::error::Result;
use crate::model::Owner;
use crate::time::day_start_ms;

/// An active `bugfix` or `note` whose decay is below this is fading.
pub const FADING_BELOW: f64 = 0.5;
/// An active `fact` recorded longer ago than this is not confirmed: it was
/// neither recorded again nor replaced since.
pub const FACT_CONFIRMED_DAYS: i64 = 90;
pub const STAT_WEEKS: usize = 8;
pub const STAT_TOP_TAGS: usize = 5;
pub const STAT_MOST_READ: usize = 5;

/// What memory holds in a scope and how it grows; see `munin stat`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stat {
    /// Creation times of the oldest and newest entry in scope, any status.
    pub oldest_ms: Option<i64>,
    pub newest_ms: Option<i64>,
    pub active: i64,
    pub superseded: i64,
    pub retracted: i64,
    pub kinds: KindCounts,
    /// Active `bugfix` and `note` entries, and how many of them are fading.
    pub decaying: i64,
    pub fading: i64,
    /// The half-life `fading` is measured against.
    pub half_life_days: f64,
    /// Active `fact` entries older than `FACT_CONFIRMED_DAYS`.
    pub unconfirmed_facts: i64,
    /// Entries recorded since 00:00 UTC today, any status.
    pub recorded_today: u64,
    /// Entries recorded in each of the last `STAT_WEEKS` periods of 7 days,
    /// oldest first; the last one ends with today.
    pub weeks: Vec<WeekCount>,
    pub tags_in_use: i64,
    pub single_use_tags: i64,
    pub untagged: i64,
    /// The most used tags of active entries, most used first.
    pub top_tags: Vec<TagCount>,
    /// Owners with active entries, most entries first, then the most recently
    /// written; empty in project scope.
    pub owners: Vec<OwnerStat>,
    /// What the usage log holds for the same `STAT_WEEKS` weeks.
    pub usage: Usage,
}

/// A session idle this long is closed, unless it is closed already.
pub const IDLE_CLOSE_MS: i64 = 30 * 60_000;
/// A session shorter than this with no tool call is a probe.
pub const PROBE_MS: i64 = 60_000;

/// Reads in a scope, from the usage log. Sessions count by the project they
/// started in, reads by the current project of the call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    /// Where `shares` and `conversations` start: the window, or the
    /// migration to schema 4 when that is later. `None` before schema 4.
    pub looked_since_ms: Option<i64>,
    /// How many closed sessions looked into memory, for clients where a
    /// session is visible without a tool call; most sessions first.
    pub shares: Vec<ClientShare>,
    /// Conversations that looked into memory, for clients that start a server
    /// only for a tool call or keep one for every conversation.
    pub conversations: Vec<ClientConversations>,
    pub searches: i64,
    /// Searches that returned nothing.
    pub empty_searches: i64,
    /// Active entries in scope read at least once with `get`.
    pub read_entries: i64,
    /// Entries read most often with `get`, most reads first.
    pub most_read: Vec<ReadCount>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientShare {
    /// The client a session belongs to; see [`client_of`].
    pub client: String,
    /// Closed sessions, probes left out.
    pub sessions: i64,
    /// Those that looked into memory over MCP at least once.
    pub looked: i64,
    /// Those closed by being idle, without a recorded end.
    pub aborted: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConversations {
    pub client: String,
    /// Distinct conversation ids that looked into memory over MCP.
    pub looked: i64,
}

/// Clients whose sessions are not a unit of their own: Codex starts a server
/// at a conversation's first tool call, OpenCode keeps one for all of them.
const BY_CONVERSATION: [&str; 2] = ["codex", "opencode"];

/// Reads that mean the agent looked into memory: a search, a listing, or
/// opening an entry. The brief and hooks run from the command line instead.
const LOOKED_TOOLS: &str = "'search', 'list', 'get'";

/// The client a session belongs to: its launcher, or else the name it
/// reported over the protocol, the known ones read as launchers are named.
pub fn client_of(launcher: Option<&str>, client: Option<&str>) -> String {
    let name = launcher.or(match client {
        Some("codex-mcp-client") => Some("codex"),
        other => other,
    });
    name.unwrap_or("unknown").to_owned()
}

/// One session as the share needs it.
struct SessionRow {
    client: String,
    started_at: i64,
    first_call_at: Option<i64>,
    ended_at: Option<i64>,
    last_read_at: Option<i64>,
    looked: bool,
}

impl SessionRow {
    /// `None` while the session is open; otherwise whether it counts, and
    /// whether it was closed by being idle.
    fn closed(&self, now_ms: i64) -> Option<(bool, bool)> {
        let last = [Some(self.started_at), self.first_call_at, self.last_read_at]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(self.started_at);
        let aborted = match self.ended_at {
            Some(_) => false,
            None if now_ms - last > IDLE_CLOSE_MS => true,
            None => return None,
        };
        let probe = self.first_call_at.is_none()
            && self
                .ended_at
                .is_some_and(|end| end - self.started_at < PROBE_MS);
        Some((!probe, aborted))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadCount {
    pub id: i64,
    pub summary: String,
    pub reads: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekCount {
    /// 00:00 UTC of the first of its 7 days.
    pub start_ms: i64,
    pub recorded: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub tag: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerStat {
    pub owner: Owner,
    pub active: i64,
    pub newest_ms: i64,
}

impl Store {
    pub fn stat(&self, project: Option<&str>, scope: Option<&Scope>, now_ms: i64) -> Result<Stat> {
        let (scope, project, group) = self.scope_params(project, scope)?;
        let params = named_params! { ":scope": scope, ":project": project, ":group": group };

        let sql = format!(
            "SELECT MIN(e.created_at), MAX(e.created_at),
                    COALESCE(SUM(e.status = 'active'), 0),
                    COALESCE(SUM(e.status = 'superseded'), 0),
                    COALESCE(SUM(e.status = 'retracted'), 0)
             FROM entries e WHERE ({SCOPE_FILTER})"
        );
        let (oldest_ms, newest_ms, active, superseded, retracted) =
            self.conn.query_row(&sql, params, |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?;

        let kinds = self.active_kinds(scope, project.as_deref(), group.as_deref())?;

        let sql = format!(
            "SELECT COUNT(*),
                    COALESCE(SUM(munin_decay(e.kind, :now - e.created_at, 0) < :below), 0)
             FROM entries e
             WHERE e.status = 'active' AND e.kind IN ('bugfix', 'note')
               AND ({SCOPE_FILTER})"
        );
        let (decaying, fading) = self.conn.query_row(
            &sql,
            named_params! {
                ":now": now_ms,
                ":below": FADING_BELOW,
                ":scope": scope,
                ":project": project,
                ":group": group,
            },
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let sql = format!(
            "SELECT COUNT(*) FROM entries e
             WHERE e.status = 'active' AND e.kind = 'fact' AND e.created_at < :before
               AND ({SCOPE_FILTER})"
        );
        let unconfirmed_facts = self.conn.query_row(
            &sql,
            named_params! {
                ":before": now_ms - FACT_CONFIRMED_DAYS * MS_PER_DAY,
                ":scope": scope,
                ":project": project,
                ":group": group,
            },
            |row| row.get(0),
        )?;

        let week = 7 * MS_PER_DAY;
        let today = day_start_ms(now_ms);
        let first = today + MS_PER_DAY - STAT_WEEKS as i64 * week;
        let mut weeks: Vec<WeekCount> = (0..STAT_WEEKS as i64)
            .map(|i| WeekCount {
                start_ms: first + i * week,
                recorded: 0,
            })
            .collect();
        let sql = format!(
            "SELECT e.created_at FROM entries e
             WHERE e.created_at >= :from AND ({SCOPE_FILTER})"
        );
        let created = self
            .conn
            .prepare(&sql)?
            .query_map(
                named_params! {
                    ":from": first,
                    ":scope": scope,
                    ":project": project,
                    ":group": group,
                },
                |row| row.get::<_, i64>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut recorded_today = 0;
        for at in created {
            if let Some(w) = weeks.get_mut(((at - first) / week) as usize) {
                w.recorded += 1;
            }
            recorded_today += u64::from(at >= today);
        }

        let tags = self.tag_counts(scope, project.as_deref(), group.as_deref())?;

        let sql = format!(
            "SELECT COUNT(*) FROM entries e
             WHERE e.status = 'active'
               AND NOT EXISTS (SELECT 1 FROM entry_tags t WHERE t.entry_id = e.id)
               AND ({SCOPE_FILTER})"
        );
        let untagged = self.conn.query_row(&sql, params, |row| row.get(0))?;

        let owners = if scope == SCOPE_PROJECT {
            Vec::new()
        } else {
            let sql = format!(
                "SELECT e.project, e.group_name, COUNT(*) AS n, MAX(e.created_at)
                 FROM entries e
                 WHERE e.status = 'active' AND ({SCOPE_FILTER})
                 GROUP BY e.project, e.group_name
                 ORDER BY n DESC, MAX(e.created_at) DESC"
            );
            self.conn
                .prepare(&sql)?
                .query_map(params, |row| {
                    Ok(OwnerStat {
                        owner: owner_from_columns(row.get(0)?, row.get(1)?),
                        active: row.get(2)?,
                        newest_ms: row.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?
        };

        let usage = self.usage(scope, project.as_deref(), group.as_deref(), first, now_ms)?;

        Ok(Stat {
            oldest_ms,
            newest_ms,
            active,
            superseded,
            retracted,
            kinds,
            decaying,
            fading,
            half_life_days: self.half_life_days,
            unconfirmed_facts,
            recorded_today,
            weeks,
            tags_in_use: tags.len() as i64,
            single_use_tags: tags.iter().filter(|t| t.count == 1).count() as i64,
            untagged,
            top_tags: tags.into_iter().take(STAT_TOP_TAGS).collect(),
            owners,
            usage,
        })
    }

    /// The usage log since `from_ms`, for scope parameters as `scope_params`
    /// returns.
    fn usage(
        &self,
        scope: i64,
        project: Option<&str>,
        group: Option<&str>,
        from_ms: i64,
        now_ms: i64,
    ) -> Result<Usage> {
        let params = named_params! {
            ":from": from_ms,
            ":scope": scope,
            ":project": project,
            ":group": group,
        };

        let migrated: Option<i64> = self.conn.query_row(
            "SELECT MAX(at) FROM schema_migrations WHERE version = 4",
            [],
            |row| row.get(0),
        )?;
        let looked_since_ms = migrated.map(|at| at.max(from_ms));
        let (shares, conversations) = match looked_since_ms {
            Some(since) => {
                let scoped = named_params! {
                    ":from": since,
                    ":scope": scope,
                    ":project": project,
                    ":group": group,
                };
                (
                    self.client_shares(scoped, now_ms)?,
                    self.client_conversations(scoped)?,
                )
            }
            None => (Vec::new(), Vec::new()),
        };

        let sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(r.results = 0), 0) FROM reads r
             WHERE r.tool = 'search' AND r.at >= :from AND ({LOG_SCOPE_FILTER})"
        );
        let (searches, empty_searches) = self
            .conn
            .query_row(&sql, params, |row| Ok((row.get(0)?, row.get(1)?)))?;

        let sql = format!(
            "SELECT COUNT(DISTINCT h.entry_id) FROM read_hits h
             JOIN reads r ON r.id = h.read_id
             JOIN entries e ON e.id = h.entry_id
             WHERE r.tool = 'get' AND r.at >= :from AND e.status = 'active'
               AND ({SCOPE_FILTER})"
        );
        let read_entries = self.conn.query_row(&sql, params, |row| row.get(0))?;

        let sql = format!(
            "SELECT h.entry_id, e.summary, COUNT(*) AS n FROM read_hits h
             JOIN reads r ON r.id = h.read_id
             JOIN entries e ON e.id = h.entry_id
             WHERE r.tool = 'get' AND r.at >= :from AND ({LOG_SCOPE_FILTER})
             GROUP BY h.entry_id
             ORDER BY n DESC, h.entry_id
             LIMIT {STAT_MOST_READ}"
        );
        let most_read = self
            .conn
            .prepare(&sql)?
            .query_map(params, |row| {
                Ok(ReadCount {
                    id: row.get(0)?,
                    summary: row.get(1)?,
                    reads: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        Ok(Usage {
            looked_since_ms,
            shares,
            conversations,
            searches,
            empty_searches,
            read_entries,
            most_read,
        })
    }

    /// Closed sessions per client and how many looked into memory, for the
    /// clients not counted by conversation. The sessions table is aliased `r`
    /// so LOG_SCOPE_FILTER applies to it.
    fn client_shares(
        &self,
        params: &[(&str, &dyn rusqlite::ToSql)],
        now_ms: i64,
    ) -> Result<Vec<ClientShare>> {
        let sql = format!(
            "SELECT r.launcher, r.client, r.started_at, r.first_call_at, r.ended_at,
                    (SELECT MAX(x.at) FROM reads x WHERE x.session_id = r.id),
                    EXISTS (SELECT 1 FROM reads x
                            WHERE x.session_id = r.id AND x.tool IN ({LOOKED_TOOLS})
                              AND x.source = 'mcp')
             FROM sessions r
             WHERE r.started_at >= :from AND ({LOG_SCOPE_FILTER})"
        );
        let rows: Vec<SessionRow> = self
            .conn
            .prepare(&sql)?
            .query_map(params, |row| {
                let launcher: Option<String> = row.get(0)?;
                let client: Option<String> = row.get(1)?;
                Ok(SessionRow {
                    client: client_of(launcher.as_deref(), client.as_deref()),
                    started_at: row.get(2)?,
                    first_call_at: row.get(3)?,
                    ended_at: row.get(4)?,
                    last_read_at: row.get(5)?,
                    looked: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        let mut shares: Vec<ClientShare> = Vec::new();
        for row in rows {
            if BY_CONVERSATION.contains(&row.client.as_str()) {
                continue;
            }
            let Some((counts, aborted)) = row.closed(now_ms) else {
                continue;
            };
            if !counts {
                continue;
            }
            let at = match shares.iter().position(|s| s.client == row.client) {
                Some(at) => at,
                None => {
                    shares.push(ClientShare {
                        client: row.client.clone(),
                        sessions: 0,
                        looked: 0,
                        aborted: 0,
                    });
                    shares.len() - 1
                }
            };
            let share = &mut shares[at];
            share.sessions += 1;
            share.looked += i64::from(row.looked);
            share.aborted += i64::from(aborted);
        }
        shares.sort_by(|a, b| b.sessions.cmp(&a.sessions).then(a.client.cmp(&b.client)));
        Ok(shares)
    }

    /// Distinct conversations that looked into memory over MCP, for the
    /// clients counted by conversation. A client with sessions in the window
    /// is listed even when none of its conversations looked.
    fn client_conversations(
        &self,
        params: &[(&str, &dyn rusqlite::ToSql)],
    ) -> Result<Vec<ClientConversations>> {
        let sql = format!(
            "SELECT DISTINCT r.launcher, r.client, x.conversation
             FROM sessions r LEFT JOIN reads x
               ON x.session_id = r.id AND x.tool IN ({LOOKED_TOOLS}) AND x.source = 'mcp'
              AND x.conversation IS NOT NULL
             WHERE r.started_at >= :from AND ({LOG_SCOPE_FILTER})"
        );
        let found: Vec<(String, Option<String>)> = self
            .conn
            .prepare(&sql)?
            .query_map(params, |row| {
                let launcher: Option<String> = row.get(0)?;
                let client: Option<String> = row.get(1)?;
                Ok((
                    client_of(launcher.as_deref(), client.as_deref()),
                    row.get(2)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut seen: Vec<(String, Option<String>)> = found
            .into_iter()
            .filter(|(client, _)| BY_CONVERSATION.contains(&client.as_str()))
            .collect();
        seen.sort();
        seen.dedup();
        Ok(BY_CONVERSATION
            .iter()
            .filter(|name| seen.iter().any(|(client, _)| client == *name))
            .map(|name| ClientConversations {
                client: (*name).to_owned(),
                looked: seen
                    .iter()
                    .filter(|(client, conversation)| client == name && conversation.is_some())
                    .count() as i64,
            })
            .collect())
    }

    /// Tags of active entries in scope, most used first, for scope
    /// parameters as `scope_params` returns.
    pub(super) fn tag_counts(
        &self,
        scope: i64,
        project: Option<&str>,
        group: Option<&str>,
    ) -> Result<Vec<TagCount>> {
        let sql = format!(
            "SELECT t.tag, COUNT(*) AS n FROM entry_tags t
             JOIN entries e ON e.id = t.entry_id
             WHERE e.status = 'active' AND ({SCOPE_FILTER})
             GROUP BY t.tag
             ORDER BY n DESC, t.tag"
        );
        let tags = self
            .conn
            .prepare(&sql)?
            .query_map(
                named_params! { ":scope": scope, ":project": project, ":group": group },
                |row| {
                    Ok(TagCount {
                        tag: row.get(0)?,
                        count: row.get(1)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tags)
    }
}
