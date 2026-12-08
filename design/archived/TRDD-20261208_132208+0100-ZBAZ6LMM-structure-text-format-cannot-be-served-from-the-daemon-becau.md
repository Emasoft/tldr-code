---
trdd-id: ZBAZ6LMM
title: structure text format cannot be served from the daemon because the cached JSON drops functions and methods
column: complete
status: archived
created: 2026-12-08T13:22:08+0100
updated: 2026-12-08T17:44:11+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T13:22:08+0100
implementation-commits: [917f78b2]
---

# structure text format cannot be served from the daemon because the cached JSON drops functions and methods

## Approval log

- 2026-12-08T13:22:08+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T13:22:42+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T17:44:11+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Context

Found while fixing CUGF3G0B (worker report reports/H5A8IN11/20261208_124020+0100-cugf3g0b.md, local): FileStructure.functions and .methods are serde(skip_serializing), so the cached JSON the daemon stores lacks them and a text-format structure hit prints a lossy result (already true before CUGF3G0B). The CUGF3G0B change hides this by never routing structure -f text to the daemon (structure.rs, writer.is_text()), so the default text mode gets no warm benefit. Fix: rebuild functions and methods from definitions on a hit (or serialize them), then route text again. Acceptance: after tldr warm, tldr structure -f text hits and prints exactly what a cold run prints.

## Status

2026-12-08 worker report reports/H5A8IN11/20261208_170617+0100-hitflags.md (read whole, scratch not applied): rebuilding functions/methods from definitions is unsound (two enumerators, equality over 18 languages unproven). Sound way, green in scratch reports_dev/hitflags/stage2 only: the daemon cache value carries per-file functions/methods (daemon.rs structure_cache_value at 4 producers) and structure.rs serves a text hit only when every file has both lists. It needs an edit of daemon_never_computes_v1.rs:546-561 (the test asserts text is never served) and changes the raw daemon structure payload. The default output format is json, not text as this card says. Evidence is a Python fixture only. NEXT: apply stage2 by a worker with the pre-check of the report, rerun the daemon suites, independent verify.

## Phase 3 decisions

2026-12-08 committed 917f78b2: per worker report, red without the source edits and green with them (187 passed, 4 ignored; clippy and rustfmt exit 0); text hit equals cold byte for byte on Python and TypeScript only; the --max-depth empty-lists hole is INFERRED unreachable in the served daemon (starts empty, put_entries rejects other builds), CACHE_SCHEMA_VERSION not bumped; an independent clean-copy verify of HEAD is still to do.
2026-12-08 independent clean-copy verify of 917f78b2 (reports/H5A8IN11/20261208_174216+0100-zbaz6lmm-verify.md, read whole): 8 daemon suites 101 passed 0 failed 4 ignored (stats tests that touch the real stats file), lib filter 302 passed, clippy -D warnings and fmt exit 0, target dir gone. Not covered: other languages than Python and TypeScript, flask-fixture suites, the empty-lists case (inferred unreachable, no test, CACHE_SCHEMA_VERSION unbumped).

## Acceptance conditions

- [x] structure -f text served from a warm daemon prints the cold bytes (Python and TypeScript, independently verified on a clean copy of 917f78b2)
