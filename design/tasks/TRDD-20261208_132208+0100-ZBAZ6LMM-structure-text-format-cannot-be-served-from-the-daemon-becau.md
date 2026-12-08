---
trdd-id: ZBAZ6LMM
title: structure text format cannot be served from the daemon because the cached JSON drops functions and methods
column: todo
status: tasked
created: 2026-12-08T13:22:08+0100
updated: 2026-12-08T13:22:42+0100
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
---

# structure text format cannot be served from the daemon because the cached JSON drops functions and methods

## Approval log

- 2026-12-08T13:22:08+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T13:22:42+0100 — column → todo by main-agent@tldr-code.

## Context

Found while fixing CUGF3G0B (worker report reports/H5A8IN11/20261208_124020+0100-cugf3g0b.md, local): FileStructure.functions and .methods are serde(skip_serializing), so the cached JSON the daemon stores lacks them and a text-format structure hit prints a lossy result (already true before CUGF3G0B). The CUGF3G0B change hides this by never routing structure -f text to the daemon (structure.rs, writer.is_text()), so the default text mode gets no warm benefit. Fix: rebuild functions and methods from definitions on a hit (or serialize them), then route text again. Acceptance: after tldr warm, tldr structure -f text hits and prints exactly what a cold run prints.
