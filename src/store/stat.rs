use rusqlite::named_params;

use super::search::{KindCounts, LOG_SCOPE_FILTER, MS_PER_DAY, SCOPE_FILTER, SCOPE_PROJECT, Scope};
use super::{Store, owner_from_columns};
use crate::error::Result;
use crate::model::Owner;
use crate::time::week_start_ms;

/// An active `bugfix` or `note` whose decay is below this is fading.
pub const FADING_BELOW: f64 = 0.5;
pub const STAT_WEEKS: usize = 8;
pub const STAT_TOP_TAGS: usize = 5;
pub const STAT_MOST_READ: usize = 5;

/// What memory holds in a scope and how it grows; see `munin stat`.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Entries recorded in each of the last `STAT_WEEKS` weeks, oldest first.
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

/// Reads in a scope, from the usage log. Sessions count by the project they
/// started in, reads by the current project of the call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    /// Sessions by client, most sessions first.
    pub sessions: Vec<ClientSessions>,
    pub searches: i64,
    /// Searches that returned nothing.
    pub empty_searches: i64,
    /// Entries read most often with `get`, most reads first.
    pub most_read: Vec<ReadCount>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientSessions {
    /// The client's name from `initialize`, `None` when it sent none.
    pub client: Option<String>,
    pub sessions: i64,
    /// Sessions with at least one search.
    pub searched: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadCount {
    pub id: i64,
    pub summary: String,
    pub reads: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekCount {
    /// Monday 00:00 UTC.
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

        let week = 7 * MS_PER_DAY;
        let first = week_start_ms(now_ms) - (STAT_WEEKS as i64 - 1) * week;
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
        for at in created {
            if let Some(w) = weeks.get_mut(((at - first) / week) as usize) {
                w.recorded += 1;
            }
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

        let usage = self.usage(scope, project.as_deref(), group.as_deref(), first)?;

        Ok(Stat {
            oldest_ms,
            newest_ms,
            active,
            superseded,
            retracted,
            kinds,
            decaying,
            fading,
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
    ) -> Result<Usage> {
        let params = named_params! {
            ":from": from_ms,
            ":scope": scope,
            ":project": project,
            ":group": group,
        };

        // The sessions table is aliased `r` so LOG_SCOPE_FILTER applies to it.
        let sql = format!(
            "SELECT r.client, COUNT(*) AS n,
                    COALESCE(SUM(EXISTS (SELECT 1 FROM reads x
                                         WHERE x.session_id = r.id AND x.tool = 'search')), 0)
             FROM sessions r
             WHERE r.started_at >= :from AND ({LOG_SCOPE_FILTER})
             GROUP BY r.client
             ORDER BY n DESC, r.client"
        );
        let sessions = self
            .conn
            .prepare(&sql)?
            .query_map(params, |row| {
                Ok(ClientSessions {
                    client: row.get(0)?,
                    sessions: row.get(1)?,
                    searched: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        let sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(r.results = 0), 0) FROM reads r
             WHERE r.tool = 'search' AND r.at >= :from AND ({LOG_SCOPE_FILTER})"
        );
        let (searches, empty_searches) = self
            .conn
            .query_row(&sql, params, |row| Ok((row.get(0)?, row.get(1)?)))?;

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
            sessions,
            searches,
            empty_searches,
            most_read,
        })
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
