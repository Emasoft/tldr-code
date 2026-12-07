---
trdd-id: 3RTDMPCX
title: The daemon and the MCP tools do not name a folder they could not open
column: complete
status: archived
created: 2026-12-07T04:43:16+0100
updated: 2026-12-07T14:54:02+0100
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
- 2026-12-07T14:54:02+0100 — COMPLETE by main-agent@tldr-code. landed in 6585f7f3 with docs; follow-up TRDD-8C9BR81A.

## Acceptance

- [x] An answer of the daemon and of each MCP tool that walks a folder names a folder it could not open; two requests never mix
- [x] Walks JC5WUKRQ left silent are named too: callgraph/scanner.rs (calls without --verbose), ast/count.rs, the count walk of search/enriched.rs

## Notes

2026-12-07 decision (main agent, after an advisor review): design rev 4 approved (scratch copy design_dev/3RTDMPCX-design.md). D1: the daemon wraps an answer as {"result": v, "walk_issues": [...]} only when the request recorded walk issues; the CLI client re-records them into its own sink and unwraps result. D2: an answer with walk issues is not stored in the daemon query cache. D3: the global REPORTED/STAGED lists stay CLI-only. D4: no capture of the scope into worker threads; the walk must run on the request's own thread (an assumption, gated). Mechanism: WalkScope in walker.rs, a thread-local set on each poll of the daemon dispatch future (ScopedFuture) and around each MCP call_tool. Gates before merge: other walk-built daemon artifacts (warm, call graph, notify rebuilds) name the folder on a repeated request; the CLI through the daemon names the same folders as the CLI direct for an object and an array answer; every raw reader of the daemon wire survives the envelope; red and green in clean copies; the transitive tldr impact check on from_directory and collect_module_infos. CLI output changes too: the scanner.rs and enriched.rs count-walk fixes newly name unreadable folders.
2026-12-07 rev 5 deviations from the approved rev 4, accepted by the main agent: (1) daemon warm fills the per-file slots (extract, imports, structure, cfg, dfg of one file) in a scope of their own, so they are cached even when the project-wide walk of the same warm recorded an unreadable folder. Accepted: those slots read one named file, not the folder, so their own record is complete; D2 still holds per answer. (2) feature semantic: the folders a semantic-index build could not open are kept with the index and replayed into every later request until a Notify clears them, recorded once per folder. Accepted: the index is a walk-built artifact reused across requests, the case the advisor's artifact gate named. Docs still to apply with the landing: the daemon spec (commands/daemon/spec.md) and the tldr daemon query description must mention the {result, walk_issues} envelope. Red evidence gap: the enriched.rs count-walk fix has no test that fails on HEAD except through the new API.
2026-12-07: landed in 6585f7f3. Red evidence read by the main agent in the clean-copy log: on HEAD, calls and default BM25 search fail at scoped_walk_client_v1.rs:155 (the direct run names no folder: the scanner.rs and bm25.rs fixes), tree and structure at :159 (the daemon does not name what the direct run names), daemon query at :247 (no result envelope); each after the check at :150 that the request went through the daemon. The --regex search path already named the folder on HEAD; only its internal count walk changed. Changes after the clean-copy check: the ubs:ignore comment and the CHANGELOG text. Open before closing: the daemon spec and daemon query docs (a worker is on it); follow-up walks in TRDD-8C9BR81A.
2026-12-07: docs landed (daemon spec, docs/commands/daemon.md, skills copy). Both boxes met by 6585f7f3: per-request record with tests that two requests do not mix; scanner.rs, enriched.rs count walk and count.rs (through walk_project) name the folder. Remaining silent walks moved to TRDD-8C9BR81A. Closed.
