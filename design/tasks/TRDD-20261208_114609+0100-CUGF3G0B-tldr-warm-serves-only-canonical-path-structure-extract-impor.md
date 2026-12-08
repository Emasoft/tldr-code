---
trdd-id: CUGF3G0B
title: tldr warm serves only canonical-path structure extract imports so raw-path requests and calls still miss
column: todo
status: tasked
created: 2026-12-08T11:46:09+0100
updated: 2026-12-08T11:46:29+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T11:46:09+0100
---

# tldr warm serves only canonical-path structure extract imports so raw-path requests and calls still miss

## Approval log

- 2026-12-08T11:46:09+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T11:46:19+0100 — column → todo by main-agent@tldr-code.

## Context

Found by the 3b stage 2 worker (reports/H5A8IN11/20261208_111325+0100-3b-stage2.md, local) with a real-CLI probe after tldr warm -b. (1) Path spelling: structure_query_key hashes the request path string; the daemon is served on the canonical project path (start.rs), while structure.rs and the other routed commands send the path as typed, so a raw /var/... request on macOS misses the warmed /private/var/... key. Fix belongs in the client router: canonicalize path params before sending (daemon_router.rs params_with_*), with a test that a raw-spelling request hits after tldr warm. (2) calls slot: Warm stores the compat ProjectCallGraph under calls_query_key but the Calls handler reads CallGraphOutput; stage 2 skips sending it (UNSERVABLE_WARM_SLOT), and the front still computes it (wasted). Fix: store the shape the handler reads, or stop computing it. Acceptance: after tldr warm, a plain tldr structure, extract and calls on the same project (typed with a raw path) hit the served daemon cache.
