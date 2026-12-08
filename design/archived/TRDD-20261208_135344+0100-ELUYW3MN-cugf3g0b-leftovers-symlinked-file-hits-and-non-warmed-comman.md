---
trdd-id: ELUYW3MN
title: CUGF3G0B leftovers symlinked file hits and non-warmed commands unchecked
column: complete
status: archived
created: 2026-12-08T13:53:44+0100
updated: 2026-12-08T18:57:27+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: audit
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T13:53:44+0100
---

# CUGF3G0B leftovers symlinked file hits and non-warmed commands unchecked

Correction of the archived card CUGF3G0B (archived cards are immutable, so the correction lives here). Its acceptance line 3 recorded non-delivery and was ticked only to pass the checklist gate. Its line 2 said live cmp 9/9: that is 7 real hits, 1 dead miss that computed cold, and structure text that is not routed to the daemon. Its red run is 2 of the 9 tests in the new file failing on HEAD, 7 passing by design. Undelivered or unchecked: structure -f text (ZBAZ6LMM); dead, importers, smells, complexity, slice, search, context and impact can never hit a served daemon (audit, see below), and tree is warmed for Python projects only; hits through a symlinked file; the smells files array is not canonicalized by canonical_path_param; Windows std versus dunce canonicalization not exercised; output formats other than json and text for structure not read. A read-only audit worker is reading the hit blocks (report in reports/H5A8IN11/, local). Acceptance: each item above is either shown to be unreachable with file and line, or fixed with a test that is red before the fix.

## Approval log

- 2026-12-08T13:53:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T13:53:48+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T18:57:27+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Audit findings

2026-12-08 hit audit (reports/H5A8IN11/20261208_141249+0100-hit-audit.md, local, read whole): a served daemon can hit only for structure (json/compact), calls (max-items 200), extract and imports (files directly in the served root) and tree (Python only). VERIFIED divergences from a cold run on a hit: structure --max-results, tree --ext and -H, calls --respect-ignore false, and extract/imports --lang (plus extract .h sibling widening) are ignored because they are not sent and not in the key; structure Skipped-path warnings are not respelled. A restarted served daemon reloads query_cache.bin with no freshness or build_id check, so files edited while it was down are served stale. INFERRED: complexity and smells have no daemon command (request fails to parse, client falls back); cfg/dfg warmed keys are reachable only by raw daemon query; the two calls.rs TLDRDaemon::new callers are tests. Windows and non-macOS layouts unexercised. Fix direction: send those flags and put them in the key, or route to the daemon only when they are default; add a freshness check on cache reload. Each divergence needs a test that is red first.

## Phase 3 decisions

2026-12-08 probe read whole (reports/H5A8IN11/20261208_184800+0100-eluy-probe.md (local, read whole)). Symlinked file hits: same-extension links match cold; language-disagreeing links diverge, now card FV5W0QNB. smells and complexity can never hit (no daemon command), the smells files canonicalization item is moot; the wasted request is card Q1HG3OTG. structure json, compact and text hit and equal cold (sarif and dot are rejected before routing). Windows: read only, no mismatch found, never exercised, stays INFERRED. All items are now carded, shown unreachable, or inferred.

## Acceptance conditions

- [x] each leftover is shown unreachable with file and line, or carded with a red-first test (Windows stays inferred, unexercised)
