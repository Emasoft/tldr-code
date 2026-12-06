---
trdd-id: M13G2UMX
title: references -n 0 lists nothing while search -k 0 means no limit
column: todo
status: tasked
created: 2026-12-06T18:13:48+0100
updated: 2026-12-06T20:14:29+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T18:13:48+0100
---

# references -n 0 lists nothing while search -k 0 means no limit

Found while fixing issue 19 (89143762), by the worker's report. tldr references -n 0 shows 0 references with truncated true; the MCP tldr_bm25 and tldr_semantic top_k 0 also return nothing. Decide one meaning of 0 (a behaviour change: ask the owner).

## Approval log

- 2026-12-06T18:13:48+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Findings

2026-12-06: calls --max-items 0 also returns no edges (documented as such in 587060b4).
