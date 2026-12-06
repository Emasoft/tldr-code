---
trdd-id: YH1U942P
title: S1 search call graph - scope and speed up the build behind search
column: todo
status: tasked
created: 2026-12-06T17:16:20+0100
updated: 2026-12-06T17:22:05+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T17:16:20+0100
parent-trdd: 20BE6NQT
---

# S1 search call graph - scope and speed up the build behind search

## Approval log

- 2026-12-06T17:16:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Plan corrections from reading the code (2026-12-06)

- Scope (inferred from try_enrich_with_callgraph, enriched.rs:1922 on main; not yet tested): callers come from the reverse graph of the whole project. Scoping to matched files plus the files they import would drop callers that live elsewhere. Candidate scope: matched files, their imports, and every file whose text contains the name of a result function. Aliased and re-exported calls may still be missed, so compare against the full graph on fixtures and warn when the scope is narrowed.
- Step 10 parallelism: the comment at builder_v2.rs (high-bundle-progress-determinism-coverage-v1) says the order of queries to the shared ImportResolver cache and ReExportTracer changes which calls resolve (flask: 935, 910, 922 edges). Per-thread resolvers could therefore change the edge set. Parallelize only the per-file read and type resolution first; keep resolution serial and sorted unless the edges prove identical.
- Silent failure: try_enrich_with_callgraph returns results unchanged on any build error, with no warning. Add a warning. Also, the plan's enriched.rs line numbers came from the parked #18 tree; on main the count walk is in do_regex_search (499-568).
