---
trdd-id: I2VCYD3T
title: A restarted served daemon may serve stale entries because query_cache.bin is reloaded with no freshness check
column: complete
status: archived
created: 2026-12-08T14:24:57+0100
updated: 2026-12-08T16:18:48+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T14:24:57+0100
implementation-commits: [1449b4a1]
---

# A restarted served daemon may serve stale entries because query_cache.bin is reloaded with no freshness check

Found by the hit audit (reports/H5A8IN11/20261208_141249+0100-hit-audit.md, local; VERIFIED by the audit worker, not re-read by the main agent). A restarted served daemon reloads query_cache.bin (daemon.rs 849-860, salsa.rs from_cache_data 650-670) with no build_id and no freshness check, and writes it back on shutdown and hook flush. Files edited while the daemon was down never reach it as a notify, so a hit is stale. Fix direction: record per-entry file mtimes or a project hash and drop entries that no longer match, or do not reload the persisted cache in served mode. Acceptance: a test that stops the daemon, edits a file, restarts it and shows the next request misses; red before the fix.

## Approval log

- 2026-12-08T14:24:57+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T14:25:10+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T16:18:48+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Evidence marks

Per the audit worker: VERIFIED by its reading of daemon.rs 849-860 and salsa.rs 577-670 (no build_id or freshness check on reload). INFERRED: that no Notify reaches a stopped daemon for edits made meanwhile (that is how the notify path works, not tested here), and that start.rs is the only production TLDRDaemon::new caller (the worker's caller search output was clipped in review; two calls.rs callers are test-by-name). The main agent has not re-read this code. Confirm with a red test first.

## Acceptance conditions

- [x] A restarted served daemon no longer serves an entry for a file edited while it was down: daemon_cache_fresh_v1 red before the fix, green after, on a clean copy (worker report, local).
- [x] Targeted suites green on the clean copy: lib commands::daemon 301, daemon_never_computes_v1 9, daemon_test 53, val003 5, daemon_contract_coverage_test 23; clippy and rustfmt clean. The full tldr-cli suite was NOT run.

## Notes

Owner list (behaviour change, owner may reverse): a restarted served daemon starts empty until tldr warm, reversing warm-across-restart of daemon-warm-v2 (issue 7) for the served daemon; stopping a served daemon not warmed since its start overwrites the previous warm file with an empty cache, so cache stats then shows it empty. Not fixed: the Inline daemon (tests only, by the worker's caller reading) still reloads with no freshness check. Alternative not taken: a per-entry mtime/size check (needs new on-disk metadata and a stat pass at start, cost not measured). The worker's claim that start.rs is the only production TLDRDaemon::new caller is by its reading of search output that review found cut in places; treat as inferred.
