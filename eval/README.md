# Retrieval evaluation

Run `make eval` with the locked release build. The same assertions run
under `cargo test --locked`. The [corpus](cases.json) is synthetic. IDs
are one-based array positions. Keep IDs stable when extending the fixture.
The clock is fixed. The app and peer projects share a group. Outside
belongs to neither. A local case restricts search to app.

Judge relevance from the task before looking at returned ranks. Compare
the ordered IDs with [the baseline](baseline.txt). The history case
looks for an old connection incident. The same query without deep history
puts it last. The word-form case deliberately misses because there is no
stemming. Keep hard cases. When changing the corpus, rerun both versions
of the code on the same labels.

Metrics are means over queries. Precision@5 divides relevant hits by
five even for a short page. Recall@5 divides by the number of relevant
entries. MRR@5 averages the reciprocal of the first relevant rank and
uses zero for a miss. Out-of-scope and inactive hits fail the test.
The report also prints total compact JSON bytes and elapsed search time
excluding setup, validation and serialization. Timing is diagnostic only.
This small in-memory corpus cannot predict production latency.

For a proposed change, attach both reports and explain each moved or lost
hit. Update the baseline by hand only after review. Separately check
[release compatibility](../docs/RELEASING.md).

## Agent task study

Retrieval scores alone do not measure useful work. For a live study,
select tasks with independent acceptance tests. For each task use fresh
isolated checkouts at one revision and two fresh sessions with identical
client, model, budget and prompt. Randomize which run comes first. Give
one run an isolated seeded memory and the other no memory, including
hooks and brief. Never use the operator's database. Prevent writes from
one run reaching another.

Record one row per run locally. Use opaque task IDs. Keep prompts, entry
bodies, traces and private repository data out of the report.

```text
task,revision,client,model,condition,passed,elapsed_seconds,tool_calls,context_bytes
```

Compare pass rates on all pairs and paired time and call differences on
tasks both runs passed. Include pair counts, failures and the cost of the
brief. A missing measurement is unknown. A client usage count from
`munin stat` cannot establish a causal effect. Live runs require an
available client and separately selected tasks. No live agent runs or
network access are part of CI.
