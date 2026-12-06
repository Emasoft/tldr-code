---
trdd-id: NLRVNMPB
title: tldr calls output differs from run to run on a large Go tree
column: complete
status: archived
created: 2026-12-06T23:33:29+0100
updated: 2026-12-07T00:02:41+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T23:33:29+0100
---

# tldr calls output differs from run to run on a large Go tree

By the 09L9RYLR worker: one binary gave three output sizes in four runs on GoModel/internal. Suspected: HashMap order of file_ir.calls feeds a shared resolver cache. Output must be byte-deterministic.

## Approval log

- 2026-12-06T23:33:29+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:33:51+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:02:41+0100 — COMPLETE by main-agent@tldr-code. fixed in 18e9911f.

## Acceptance

- [x] Fixed, with a test that fails before the fix or a stated reason there is none
