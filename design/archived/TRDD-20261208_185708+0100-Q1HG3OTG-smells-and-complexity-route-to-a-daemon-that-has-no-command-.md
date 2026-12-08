---
trdd-id: Q1HG3OTG
title: smells and complexity route to a daemon that has no command for them
column: complete
status: archived
created: 2026-12-08T18:57:08+0100
updated: 2026-12-08T19:30:16+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T18:57:08+0100
implementation-commits: [4d198728]
---

# smells and complexity route to a daemon that has no command for them

## Approval log

- 2026-12-08T18:57:08+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T18:57:25+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T19:30:16+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Problem

Found by the ELUYW3MN probe, reports/H5A8IN11/20261208_184800+0100-eluy-probe.md (local, read whole). smells.rs:202-206 and complexity.rs:41-45 call try_daemon_route, but DaemonCommand (daemon/types.rs:331-572) has no smells or complexity variant, so the daemon fails to parse the request, closes the socket without a reply, and the client logs fallback with the misleading reason daemon connection refused (daemon up). Output equals cold, so the cost is a wasted round trip and a wrong log line, plus a stderr Connection error in the daemon. Fix direction: stop routing these two commands, or add the commands. Acceptance: no daemon connection error and no fallback line for smells and complexity, red before.

## Acceptance conditions

- [x] smells and complexity no longer send an unparsable request to the daemon, test red before the fix

## Phase 3 decisions

2026-12-08 committed 4d198728, per worker report (reports/H5A8IN11/20261208_191249+0100-fv5w-q1hg.md): new tests red for the stated reason first, then green; contract_coverage 23, hit_flags 7, never_computes 9, clippy and fmt pass. NOT verified on a clean copy; do not close before. The no-unknown-variant-error part is inferred.
2026-12-08 clean-copy verify of 4d198728 (reports/H5A8IN11/20261208_191956+0100-verify-fv5w-q1hg.md, local; I read the whole suites log): 10 tldr-cli suites 54 passed 0 failed, tldr-core scanner and builder 27, clippy and fmt exit 0 (worker). Limits: the end-to-end run proves little for the symlink fix (noext exits 11 served and cold, and the cold run was not shown to be daemon-free); the red-before evidence covers txtlink.txt and the smells and complexity tests, not noext; the daemon-side no-unknown-variant-error part is inferred.
