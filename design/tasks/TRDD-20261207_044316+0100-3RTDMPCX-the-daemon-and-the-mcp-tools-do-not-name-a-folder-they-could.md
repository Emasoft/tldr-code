---
trdd-id: 3RTDMPCX
title: The daemon and the MCP tools do not name a folder they could not open
column: todo
status: tasked
created: 2026-12-07T04:43:16+0100
updated: 2026-12-07T08:35:42+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T04:43:16+0100
---

# The daemon and the MCP tools do not name a folder they could not open

Left by TRDD-JC5WUKRQ. The tldr command line records the folders that the shared walker could not open and names them in its answer. The record is one list per process, so the daemon and the MCP server leave it off, and two requests would mix. An answer that they compute names such a folder only where the command does it itself (vuln, secure, secrets, todo). Wanted: a record per request.

## Approval log

- 2026-12-07T04:43:16+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] An answer of the daemon and of each MCP tool that walks a folder names a folder it could not open; two requests never mix
- [ ] Walks JC5WUKRQ left silent are named too: callgraph/scanner.rs (calls without --verbose), ast/count.rs, the count walk of search/enriched.rs
