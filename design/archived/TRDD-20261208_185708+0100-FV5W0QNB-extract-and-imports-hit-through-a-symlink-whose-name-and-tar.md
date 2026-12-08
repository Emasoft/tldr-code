---
trdd-id: FV5W0QNB
title: extract and imports hit through a symlink whose name and target languages differ
column: complete
status: archived
created: 2026-12-08T18:57:08+0100
updated: 2026-12-08T19:30:15+0100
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

# extract and imports hit through a symlink whose name and target languages differ

## Approval log

- 2026-12-08T18:57:08+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T18:57:23+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T19:30:15+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Problem

Found by the ELUYW3MN probe, reports/H5A8IN11/20261208_184800+0100-eluy-probe.md (local, read whole). A served-daemon hit through a symlink whose name and target disagree on language (txtlink.txt, noext, pylink.js pointing at real.py) parses the TARGET, a cold run parses the LINK: extract prints the Python ModuleInfo on a hit vs an empty text module cold (noext: cold exits 11 Unsupported language, hit exits 0); imports labels Python imports as text or javascript. Cause read: canonical_path_param (daemon_router.rs:102-113) sends the resolved target; the daemon Extract arm detects language from it (daemon.rs:1712-1714); the client routes on the typed name (extract.rs:56, imports.rs:66). Same-extension links match cold. Fix direction: route only when the typed path and its canonical target resolve to the same language. Acceptance: a test with a symlink whose extension differs from its target, hit equals cold, red before.

## Acceptance conditions

- [x] extract and imports on a symlink with a different-language name print what a cold run prints, test red before the fix

## Phase 3 decisions

2026-12-08 committed 4d198728, per worker report (reports/H5A8IN11/20261208_191249+0100-fv5w-q1hg.md): new tests red for the stated reason first, then green; contract_coverage 23, hit_flags 7, never_computes 9, clippy and fmt pass. NOT verified on a clean copy; do not close before. The no-unknown-variant-error part is inferred.
2026-12-08 clean-copy verify of 4d198728 (reports/H5A8IN11/20261208_191956+0100-verify-fv5w-q1hg.md, local; I read the whole suites log): 10 tldr-cli suites 54 passed 0 failed, tldr-core scanner and builder 27, clippy and fmt exit 0 (worker). Limits: the end-to-end run proves little for the symlink fix (noext exits 11 served and cold, and the cold run was not shown to be daemon-free); the red-before evidence covers txtlink.txt and the smells and complexity tests, not noext; the daemon-side no-unknown-variant-error part is inferred.
