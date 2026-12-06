---
trdd-id: 09L9RYLR
title: Call graph build scans the whole function index for each call
column: complete
status: archived
created: 2026-12-06T22:30:15+0100
updated: 2026-12-06T23:36:25+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T22:30:15+0100
---

# Call graph build scans the whole function index for each call

Profiling after 85b5333b (tldr calls on a Python tree of 3.9.9 janitor scripts, 26 s debug): resolve_global_fuzzy_match and its siblings in crates/tldr-core/src/callgraph/resolution.rs iterate every function of the project for each unresolved method call. Index functions by name. Rust receivers are still searched several times per call (12.8 s on crates/tldr-core/src/callgraph). Output must stay byte-identical. Part of the cause of TRDD-20BE6NQT (the CPU incident); TRDD-YH1U942P keeps the scope change of search.

## Approval log

- 2026-12-06T22:30:15+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:36:25+0100 — COMPLETE by main-agent@tldr-code. fixed in 4673d923; speed change, checked by identical output.

## Acceptance

- [x] Fixed, with a test that fails before the fix or a stated reason there is none
