---
trdd-id: 0F951YC1
title: tldr fix check panics in debug builds and has two -f options
column: complete
status: archived
created: 2026-12-07T00:11:23+0100
updated: 2026-12-07T00:58:02+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:11:23+0100
---

# tldr fix check panics in debug builds and has two -f options

tldr fix check --help panics in a debug build: -f is both 'file' and the global 'format'. A release build skips that assertion, so there -f has an unclear meaning. Reproduced 2026-12-07.

## Approval log

- 2026-12-07T00:11:23+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T00:11:29+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:58:02+0100 — COMPLETE by main-agent@tldr-code. fixed and tested.

## Acceptance

- [x] Fixed, with a test that fails before the fix
