---
trdd-id: 85SG1M1M
title: Daemon cache hits may ignore structure max-results tree ext and hidden calls respect-ignore and extract imports lang
column: complete
status: archived
created: 2026-12-08T14:24:58+0100
updated: 2026-12-08T17:14:03+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T14:24:58+0100
implementation-commits: [949715db]
---

# Daemon cache hits may ignore structure max-results tree ext and hidden calls respect-ignore and extract imports lang

Found by the hit audit (reports/H5A8IN11/20261208_141249+0100-hit-audit.md, local; marked VERIFIED by the audit worker, the main agent has not re-read the code). On a hit the CLI prints what the daemon stored, but these flags are neither sent nor part of the cache key: structure --max-results, tree --ext and -H, calls --respect-ignore false, extract and imports --lang (and extract .h sibling widening). Also structure Skipped-path warnings are not respelled on a hit. Fix direction: send the flags and put them in the key, or route to the daemon only when every flag is at its default. Acceptance: for each flag a test where a hit equals a cold run with the flag set; red before the fix.

## Approval log

- 2026-12-08T14:24:58+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T14:25:10+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T17:14:03+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Evidence marks

Per the audit worker: VERIFIED (code read by the worker) for structure max-results, tree ext and -H, calls respect-ignore false, extract and imports lang being absent from params and key; INFERRED for the structure Skipped-path warnings spelling, the extract cold-path spelling baseline and the calls edge paths. The main agent has not re-read this code. Treat each item as a hypothesis until a red test shows the divergence.

## Acceptance conditions

- [x] structure --max-results, tree --ext and -H, extract --lang and imports --lang no longer read the cache when set; 7 tests in daemon_hit_flags_v1.rs each red on a byte compare before the fix (worker report, local; red logs read by regex search, not whole by the main agent).
- [x] Structure Skipped-path warnings of a hit are respelled like a cold run (new test, red before).

## Notes

Not a reachable divergence: calls --respect-ignore false (clap rejects a value, the flag is always true). Not fixed, outside the card: calls warnings carry the canonical Skipped path on a hit; new card to open. The extract .h widening diverges only for a path with a parent directory. imports has no .h widening (cold uses from_path first). Evidence is author-verified: default-path hits unchanged, daemon suites green on the worker's clean copy, clippy and rustfmt clean, ubs critical 0 (112 warnings untriaged). Only structure, tree, extract, imports flags were checked against the daemon params; other flags were read by the worker from clap args, V by its report.
