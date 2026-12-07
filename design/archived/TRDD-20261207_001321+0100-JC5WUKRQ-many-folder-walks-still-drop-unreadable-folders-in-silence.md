---
trdd-id: JC5WUKRQ
title: Many folder walks still drop unreadable folders in silence
column: complete
status: archived
created: 2026-12-07T00:13:21+0100
updated: 2026-12-07T08:23:37+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:13:21+0100
---

# Many folder walks still drop unreadable folders in silence

Left by TRDD-9LWUVMOU, which fixed vuln, secure and scan_secrets only. Use ProjectWalker::iter_results where a command reports on a whole folder. Still silent, by the worker's list: dead, cohesion, interface, temporal, specs, verify, invariants, api-check, daemon warm, bugbot first run; core analysis clones, hubs, references, ast count, diagnostics runner, semantic chunker, types.rs, wrappers/todo.rs, quality/*; raw WalkDir in callgraph/scanner.rs, fs/tree.rs, inheritance, search bm25/enriched/text, remaining/definition.rs. MCP tldr_todo ignores the new skip fields of scan_secrets. Also check on a project with vendored folders whether scan_secrets lists too many non-UTF-8 files.

## Approval log

- 2026-12-07T00:13:21+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T00:40:17+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T08:23:37+0100 — COMPLETE by main-agent@tldr-code. fixed and tested.

## Acceptance

- [x] Each listed walk reports what it could not open, or a reason is recorded here
