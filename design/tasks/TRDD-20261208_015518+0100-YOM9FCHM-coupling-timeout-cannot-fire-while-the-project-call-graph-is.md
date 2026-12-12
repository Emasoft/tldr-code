---
trdd-id: YOM9FCHM
title: coupling --timeout cannot fire while the project call graph is built
column: todo
status: tasked
created: 2026-12-08T01:55:18+0100
updated: 2026-12-12T15:35:44+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T01:55:18+0100
---

# coupling --timeout cannot fire while the project call graph is built

Found by the 0M2P188T investigation (reports/0M2P188T/20261208_014750+0100-coupling-cause.md, local, Options 2): crates/tldr-cli/src/commands/patterns/coupling.rs checks its timeout only at about lines 1864/1876/1912, while build_project_call_graph (about line 1936) runs with no deadline, so a slow build ignores --timeout. Fix: plumb a deadline or cancel flag into the call-graph build config and check it in the builder loop; test that --timeout 1 on a tree whose build takes longer exits on time with the timeout error. Line numbers come from the worker report; re-derive before editing.

## Approval log

- 2026-12-08T01:55:18+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Worker attempt 2026-12-12

A worker was sent with the three files named on this card and stopped without edits: the fix also needs crates/tldr-core/src/callgraph/builder.rs (build_project_call_graph builds the BuildConfig internally with no way to pass a deadline, and map_build_error is an exhaustive match so a new BuildError variant needs an arm). Other exhaustive BuildError matches and the BuildConfig literal sites are UNKNOWN: the whole-crate searches never finished at load 70 to 110. Alternative the worker declined: call build_project_call_graph_v2 directly from coupling.rs, which duplicates build_ir. Next time: widen the file list to builder.rs and types.rs and run the single-scope search 'BuildError::FeatureNotEnabled' first. The coupling call is inside augment_with_project_call_graph (about line 1515 by the report, not verified). The worker left three whole-tree searches running; I killed them (they were this session's processes). Card stays todo, no code changed. Report: reports/coupling-deadline/.

## Plan approved 2026-12-12

Main agent (mandate, min-approval none) approves the plan in reports/coupling-deadline/20261212_142956+0100-fix.md: files types.rs, builder_v2.rs, builder.rs, coupling.rs and lib.rs re-export if needed; new BuildConfig.deadline (Option<Instant>, Default None), BuildError::Timeout mapped to TldrError::Timeout in map_build_error, wrapper build_project_call_graph_with_deadline sharing build_ir, check at the top of the Step-10 per-file loop (builder_v2.rs about L1198), coupling.rs passes the remaining --timeout budget and no longer swallows the error in augment_with_project_call_graph. Not the direct build_project_call_graph_v2 route (duplicates build_ir). Reason: stays inside the existing wrapper path so coupling and calls cannot drift. Risk: a BuildConfig literal without ..Default::default() breaks on the new field; cargo check of the workspace tests will show it.

## Implemented 2026-12-12

Landed in 09b2311f (worker report reports/coupling-deadline/20261212_150327+0100-impl.md). BuildConfig.deadline (default None) is checked at the top of each Step-10 file in builder_v2.rs; BuildError::Timeout maps to TldrError::Timeout; build_project_call_graph_with_deadline wraps build_ir; coupling.rs passes start+timeout and returns PatternsError::Timeout. Checked by me: cargo fmt --check clean; test_expired_deadline_returns_timeout and test_no_deadline_matches_default_build pass; mutation (Step-10 check made always false) FAILS test_expired_deadline_returns_timeout, restored and diff identical to the worker's; callgraph lib 1083 passed, 3 ignored. Worker ran clippy (exit 0), not rerun by me. NOT done: no end-to-end tldr coupling --timeout run on a large tree (release binary not rebuilt); scan and parse before Step 10 are still unbounded, so --timeout is not a full wall-clock bound; no CHANGELOG entry. My first mutation attempt edited the wrong line and was repaired the same turn (git diff shows only the intended 9 added lines). Card stays todo until an end-to-end run and the CHANGELOG line.
