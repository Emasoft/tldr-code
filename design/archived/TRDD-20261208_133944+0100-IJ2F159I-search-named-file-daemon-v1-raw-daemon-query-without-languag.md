---
trdd-id: IJ2F159I
title: search_named_file_daemon_v1 raw_daemon_query_without_language_matches_the_cold_cli fails on HEAD
column: complete
status: archived
created: 2026-12-08T13:39:44+0100
updated: 2026-12-08T14:47:41+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T13:39:44+0100
implementation-commits: [f2dff003]
---

# search_named_file_daemon_v1 raw_daemon_query_without_language_matches_the_cold_cli fails on HEAD

## Approval log

- 2026-12-08T13:39:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T13:40:00+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T14:47:41+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Context

Found by the CUGF3G0B clean-copy verify: tests/search_named_file_daemon_v1.rs raw_daemon_query_without_language_matches_the_cold_cli panics at line 161 (results array) on HEAD (before CUGF3G0B) and on 7d71515e alike. Line 161 is the results-array expect in card_names; a served daemon answers a language-less enriched_search with a miss envelope (daemon.rs served_language: (None, ComputeMode::Never) => None), so the likely cause is the 3b served daemon (Q2 strict miss), not a pre-existing failure. Not yet bisected on a pre-3b commit. Planned fix: rewrite the test to assert the miss answer for a raw query, keep the routed-vs-cold parity test, and add the change to the owner list.

## Acceptance conditions

- [x] search_named_file_daemon_v1 passes 2 of 2 in default env, two runs, on a clean rebuilt copy of b872db74 (f2dff003 carries the change): the raw language-less query is asserted as a miss (status miss, no results key), the routed-vs-cold parity test is unchanged.
- [x] clippy -D warnings, rustfmt and ubs critical 0 on the test file (worker report, local).

## Notes

Not established and not claimed: the cause of the original panic is the served-daemon miss by code reading (daemon.rs served_language), not bisected on a pre-3b commit; who held the shared governor slots behind the exit 75 runs was not traced, the test now uses a private pool. This is an owner-visible behaviour: a raw daemon query with no language to a served daemon prints a miss.
