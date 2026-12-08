---
trdd-id: I2VCYD3T
title: A restarted served daemon may serve stale entries because query_cache.bin is reloaded with no freshness check
column: todo
status: tasked
created: 2026-12-08T14:24:57+0100
updated: 2026-12-08T14:27:00+0100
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
---

# A restarted served daemon may serve stale entries because query_cache.bin is reloaded with no freshness check

Found by the hit audit (reports/H5A8IN11/20261208_141249+0100-hit-audit.md, local; VERIFIED by the audit worker, not re-read by the main agent). A restarted served daemon reloads query_cache.bin (daemon.rs 849-860, salsa.rs from_cache_data 650-670) with no build_id and no freshness check, and writes it back on shutdown and hook flush. Files edited while the daemon was down never reach it as a notify, so a hit is stale. Fix direction: record per-entry file mtimes or a project hash and drop entries that no longer match, or do not reload the persisted cache in served mode. Acceptance: a test that stops the daemon, edits a file, restarts it and shows the next request misses; red before the fix.

## Approval log

- 2026-12-08T14:24:57+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T14:25:10+0100 — column → todo by main-agent@tldr-code.

## Evidence marks

Per the audit worker: VERIFIED by its reading of daemon.rs 849-860 and salsa.rs 577-670 (no build_id or freshness check on reload). INFERRED: that no Notify reaches a stopped daemon for edits made meanwhile (that is how the notify path works, not tested here), and that start.rs is the only production TLDRDaemon::new caller (the worker's caller search output was clipped in review; two calls.rs callers are test-by-name). The main agent has not re-read this code. Confirm with a red test first.
