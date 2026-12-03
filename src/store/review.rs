use std::collections::BTreeSet;

use rusqlite::named_params;

use super::search::{LOG_SCOPE_FILTER, MS_PER_DAY, SCOPE_FILTER, Scope, check_limit};
use super::stat::{FACT_CONFIRMED_DAYS, FADING_BELOW, STAT_WEEKS, TagCount};
use super::{Store, owner_from_columns};
use crate::error::Result;
use crate::model::{Kind, Owner};

pub const DEFAULT_REVIEW_LIMIT: usize = 20;
pub const MAX_REVIEW_LIMIT: usize = 200;
/// Two active entries whose summaries share at least this share of their
/// words are possible duplicates.
pub const DUPLICATE_AT_LEAST: f64 = 0.6;
/// Shorter words are left out when comparing summaries.
const MIN_WORD_CHARS: usize = 3;
/// Tags this long or longer are compared by edit distance too.
const EDIT_TAG_CHARS: usize = 5;

/// What needs a human look in a scope; see `munin review`.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub duplicates: Section<Duplicate>,
    /// Oldest first.
    pub fading: Section<ReviewEntry>,
    /// Active facts older than `FACT_CONFIRMED_DAYS`, oldest first.
    pub unconfirmed_facts: Section<ReviewEntry>,
    pub similar_tags: Section<SimilarTags>,
    /// In tag order.
    pub single_use_tags: Section<SingleUseTag>,
    /// Newest first.
    pub untagged: Section<ReviewEntry>,
    /// Searches that returned nothing in the last `STAT_WEEKS` weeks, most
    /// frequent first.
    pub empty_searches: Section<EmptySearch>,
    /// Active entries older than `unused_after_days` that no search returned
    /// and no get read within that window, oldest first. Empty until the
    /// usage log is that old.
    pub unused: Section<ReviewEntry>,
    /// Two half-lives.
    pub unused_after_days: i64,
    /// Age of the usage log, `None` while it is empty.
    pub log_age_days: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmptySearch {
    pub query: String,
    pub times: i64,
    pub last_ms: i64,
}

/// Up to the limit of items, and how many there are in all.
#[derive(Debug, Clone, PartialEq)]
pub struct Section<T> {
    pub total: usize,
    pub items: Vec<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewEntry {
    pub id: i64,
    pub owner: Owner,
    pub kind: Kind,
    pub summary: String,
    pub age_days: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Duplicate {
    pub newer: ReviewEntry,
    pub older: ReviewEntry,
    /// Jaccard similarity of the summaries' words, 0 to 1.
    pub similarity: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarTags {
    pub more_used: TagCount,
    pub less_used: TagCount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SingleUseTag {
    pub tag: String,
    pub entry_id: i64,
}

impl Store {
    pub fn review(
        &self,
        project: Option<&str>,
        scope: Option<&Scope>,
        limit: Option<usize>,
        now_ms: i64,
    ) -> Result<Review> {
        let limit = check_limit(limit, DEFAULT_REVIEW_LIMIT, MAX_REVIEW_LIMIT)?;
        let (scope, project, group) = self.scope_params(project, scope)?;
        let params = named_params! { ":scope": scope, ":project": project, ":group": group };
        let entry = |row: &rusqlite::Row| -> rusqlite::Result<ReviewEntry> {
            let created_at: i64 = row.get(5)?;
            Ok(ReviewEntry {
                id: row.get(0)?,
                owner: owner_from_columns(row.get(1)?, row.get(2)?),
                kind: row.get(3)?,
                summary: row.get(4)?,
                age_days: (now_ms - created_at).max(0) / MS_PER_DAY,
            })
        };
        let columns = "e.id, e.project, e.group_name, e.kind, e.summary, e.created_at";

        let sql = format!(
            "SELECT {columns} FROM entries e
             WHERE e.status = 'active' AND ({SCOPE_FILTER})
             ORDER BY e.created_at DESC, e.id DESC"
        );
        let active = self
            .conn
            .prepare(&sql)?
            .query_map(params, entry)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let duplicates = section(duplicates(&active), limit);

        let sql = format!(
            "SELECT {columns} FROM entries e
             WHERE e.status = 'active' AND e.kind IN ('bugfix', 'note')
               AND munin_decay(e.kind, :now - e.created_at, 0) < :below
               AND ({SCOPE_FILTER})
             ORDER BY e.created_at, e.id"
        );
        let fading = self
            .conn
            .prepare(&sql)?
            .query_map(
                named_params! {
                    ":now": now_ms,
                    ":below": FADING_BELOW,
                    ":scope": scope,
                    ":project": project,
                    ":group": group,
                },
                entry,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let sql = format!(
            "SELECT {columns} FROM entries e
             WHERE e.status = 'active' AND e.kind = 'fact' AND e.created_at < :before
               AND ({SCOPE_FILTER})
             ORDER BY e.created_at, e.id"
        );
        let unconfirmed_facts = self
            .conn
            .prepare(&sql)?
            .query_map(
                named_params! {
                    ":before": now_ms - FACT_CONFIRMED_DAYS * MS_PER_DAY,
                    ":scope": scope,
                    ":project": project,
                    ":group": group,
                },
                entry,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let tags = self.tag_counts(scope, project.as_deref(), group.as_deref())?;
        let similar_tags = section(similar_tags(&tags), limit);

        let sql = format!(
            "SELECT t.tag, MIN(t.entry_id) FROM entry_tags t
             JOIN entries e ON e.id = t.entry_id
             WHERE e.status = 'active' AND ({SCOPE_FILTER})
             GROUP BY t.tag
             HAVING COUNT(*) = 1
             ORDER BY t.tag"
        );
        let single_use_tags = self
            .conn
            .prepare(&sql)?
            .query_map(params, |row| {
                Ok(SingleUseTag {
                    tag: row.get(0)?,
                    entry_id: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let sql = format!(
            "SELECT {columns} FROM entries e
             WHERE e.status = 'active'
               AND NOT EXISTS (SELECT 1 FROM entry_tags t WHERE t.entry_id = e.id)
               AND ({SCOPE_FILTER})
             ORDER BY e.created_at DESC, e.id DESC"
        );
        let untagged = self
            .conn
            .prepare(&sql)?
            .query_map(params, entry)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let sql = format!(
            "SELECT r.query, COUNT(*) AS n, MAX(r.at) FROM reads r
             WHERE r.tool = 'search' AND r.results = 0 AND r.query IS NOT NULL
               AND r.at >= :from AND ({LOG_SCOPE_FILTER})
             GROUP BY r.query
             ORDER BY n DESC, MAX(r.at) DESC"
        );
        let empty_searches = self
            .conn
            .prepare(&sql)?
            .query_map(
                named_params! {
                    ":from": now_ms - STAT_WEEKS as i64 * 7 * MS_PER_DAY,
                    ":scope": scope,
                    ":project": project,
                    ":group": group,
                },
                |row| {
                    Ok(EmptySearch {
                        query: row.get(0)?,
                        times: row.get(1)?,
                        last_ms: row.get(2)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // Logging started with the first session or read anywhere; before the
        // log covers the whole window, every entry would look unused.
        let log_start: Option<i64> = self.conn.query_row(
            "SELECT MIN(m) FROM (SELECT MIN(started_at) AS m FROM sessions
                                 UNION ALL SELECT MIN(at) FROM reads)",
            [],
            |row| row.get(0),
        )?;
        let unused_after_days = (2.0 * self.half_life_days).round() as i64;
        let cutoff = now_ms - unused_after_days * MS_PER_DAY;
        let unused = match log_start {
            Some(start) if start <= cutoff => {
                let sql = format!(
                    "SELECT {columns} FROM entries e
                     WHERE e.status = 'active' AND e.created_at < :cutoff
                       AND NOT EXISTS (SELECT 1 FROM read_hits h
                                       JOIN reads r ON r.id = h.read_id
                                       WHERE h.entry_id = e.id AND r.at >= :cutoff)
                       AND ({SCOPE_FILTER})
                     ORDER BY e.created_at, e.id"
                );
                self.conn
                    .prepare(&sql)?
                    .query_map(
                        named_params! {
                            ":cutoff": cutoff,
                            ":scope": scope,
                            ":project": project,
                            ":group": group,
                        },
                        entry,
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            }
            _ => Vec::new(),
        };

        Ok(Review {
            duplicates,
            fading: section(fading, limit),
            unconfirmed_facts: section(unconfirmed_facts, limit),
            similar_tags,
            single_use_tags: section(single_use_tags, limit),
            untagged: section(untagged, limit),
            empty_searches: section(empty_searches, limit),
            unused: section(unused, limit),
            unused_after_days,
            log_age_days: log_start.map(|start| (now_ms - start).max(0) / MS_PER_DAY),
        })
    }
}

fn section<T>(mut items: Vec<T>, limit: usize) -> Section<T> {
    let total = items.len();
    items.truncate(limit);
    Section { total, items }
}

/// Pairs of entries whose summaries are similar enough, newest pair first.
/// `active` must come newest first.
fn duplicates(active: &[ReviewEntry]) -> Vec<Duplicate> {
    let words: Vec<BTreeSet<String>> = active.iter().map(|e| summary_words(&e.summary)).collect();
    let mut pairs = Vec::new();
    for (i, newer) in active.iter().enumerate() {
        for (j, older) in active.iter().enumerate().skip(i + 1) {
            let similarity = jaccard(&words[i], &words[j]);
            if similarity >= DUPLICATE_AT_LEAST {
                pairs.push(Duplicate {
                    newer: newer.clone(),
                    older: older.clone(),
                    similarity,
                });
            }
        }
    }
    pairs
}

/// Words of a summary split as search splits them, lower case, without
/// short ones.
fn summary_words(summary: &str) -> BTreeSet<String> {
    summary
        .split(|c: char| !(c.is_alphanumeric() || "-_/@".contains(c)))
        .filter(|w| w.chars().count() >= MIN_WORD_CHARS)
        .map(str::to_lowercase)
        .collect()
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let union = a.union(b).count();
    if union == 0 {
        return 0.0;
    }
    a.intersection(b).count() as f64 / union as f64
}

/// Pairs of similar tags, the more used one first in each pair; `tags` must
/// come most used first.
fn similar_tags(tags: &[TagCount]) -> Vec<SimilarTags> {
    let mut pairs = Vec::new();
    for (i, more) in tags.iter().enumerate() {
        for less in &tags[i + 1..] {
            if tags_similar(&more.tag, &less.tag) {
                pairs.push(SimilarTags {
                    more_used: more.clone(),
                    less_used: less.clone(),
                });
            }
        }
    }
    pairs
}

fn tags_similar(a: &str, b: &str) -> bool {
    let norm = |t: &str| {
        let t: String = t.chars().filter(|c| !matches!(c, '-' | '_')).collect();
        t.strip_suffix('s').map(str::to_owned).unwrap_or(t)
    };
    if norm(a) == norm(b) {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    a.len() >= EDIT_TAG_CHARS && b.len() >= EDIT_TAG_CHARS && one_edit_not_digit(&a, &b)
}

/// Whether `a` and `b` differ by exactly one substitution, insertion or
/// deletion of a character that is not a digit, so task tags such as
/// `gh-12` and `gh-13` stay apart.
fn one_edit_not_digit(a: &[char], b: &[char]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let start = short.iter().zip(long).take_while(|(x, y)| x == y).count();
    if long.len() == short.len() {
        start < short.len()
            && short[start + 1..] == long[start + 1..]
            && !short[start].is_ascii_digit()
            && !long[start].is_ascii_digit()
    } else {
        short[start..] == long[start + 1..] && !long[start].is_ascii_digit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_words_split_like_search() {
        let words = summary_words("Use WAL in src/db.rs, a @scope/pkg fix");
        let expected: BTreeSet<String> = ["use", "wal", "src/db", "@scope/pkg", "fix"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(words, expected);
    }

    #[test]
    fn jaccard_of_word_sets() {
        let a = summary_words("retry failed uploads three times");
        let b = summary_words("retry failed uploads five times");
        assert!((jaccard(&a, &b) - 4.0 / 6.0).abs() < 1e-12);
        assert_eq!(jaccard(&BTreeSet::new(), &BTreeSet::new()), 0.0);
    }

    #[test]
    fn similar_tags_by_form_and_by_one_edit() {
        for (a, b) in [
            ("hook", "hooks"),
            ("claude-code", "claudecode"),
            ("cli_tool", "cli-tools"),
            ("schema", "shema"),
            ("release", "relase"),
            ("deploy", "deplay"),
        ] {
            assert!(tags_similar(a, b), "{a} {b}");
            assert!(tags_similar(b, a), "{b} {a}");
        }
        for (a, b) in [
            ("gh-12", "gh-13"),
            ("gh-12", "gh-123"),
            ("ci", "cd"),
            ("mcp", "mcq"),
            ("schema", "schemata"),
        ] {
            assert!(!tags_similar(a, b), "{a} {b}");
        }
    }
}
