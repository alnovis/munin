# ADR-0003 Rank the entire visible result set

## Context

An early cutoff by text relevance can remove an older, still binding
decision before the age of competing notes is taken into account.

## Decision

Filter by status and project or group, rank all matches by FTS5 relevance
times decay and then limit. Break ties by descending ID. Deep history
turns decay off. It leaves status filtering in place. The usage log has
no effect on rank. See [specification section 4](../SPEC.md).

## Consequences

Common words can cost more than a prefiltered top-k. A caller gets a
small page and can explicitly widen scope. Word forms may miss. Treat
changes to defaults as compatibility decisions.

## Verification

`ranking_covers_all_matches_before_limit` checks the cutoff.
`scope_and_limit_preserve_ranked_prefixes` compares every page size up to
15. Run [the evaluation](../../eval/README.md) before and after a ranking
or tokenization change. Review missed cases even if the means improve.
