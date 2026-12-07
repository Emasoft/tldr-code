---
trdd-id: 3RTDMPCX
title: The daemon and the MCP tools do not name a folder they could not open
column: dev
status: tasked
created: 2026-12-07T04:43:16+0100
updated: 2026-12-07T13:34:54+0100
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
- 2026-12-07T13:34:54+0100 — column → dev by main-agent@tldr-code. design rev 4 approved; implementation started by a worker

## Acceptance

- [ ] An answer of the daemon and of each MCP tool that walks a folder names a folder it could not open; two requests never mix
- [ ] Walks JC5WUKRQ left silent are named too: callgraph/scanner.rs (calls without --verbose), ast/count.rs, the count walk of search/enriched.rs

## Notes

2026-12-07 decision (main agent, after an advisor review): design rev 4 approved (scratch copy design_dev/3RTDMPCX-design.md). D1: the daemon wraps an answer as {"result": v, "walk_issues": [...]} only when the request recorded walk issues; the CLI client re-records them into its own sink and unwraps result. D2: an answer with walk issues is not stored in the daemon query cache. D3: the global REPORTED/STAGED lists stay CLI-only. D4: no capture of the scope into worker threads; the walk must run on the request's own thread (an assumption, gated). Mechanism: WalkScope in walker.rs, a thread-local set on each poll of the daemon dispatch future (ScopedFuture) and around each MCP call_tool. Gates before merge: other walk-built daemon artifacts (warm, call graph, notify rebuilds) name the folder on a repeated request; the CLI through the daemon names the same folders as the CLI direct for an object and an array answer; every raw reader of the daemon wire survives the envelope; red and green in clean copies; the transitive tldr impact check on from_directory and collect_module_infos. CLI output changes too: the scanner.rs and enriched.rs count-walk fixes newly name unreadable folders.
