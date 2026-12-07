---
trdd-id: HXF79LMO
title: A file name that is not UTF-8 loses the whole secrets report
column: complete
status: archived
created: 2026-12-07T01:09:10+0100
updated: 2026-12-07T04:14:54+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T01:09:10+0100
---

# A file name that is not UTF-8 loses the whole secrets report

Such a path cannot be turned into JSON, so tldr_secrets returns a serialization error instead of the report. Read in code, possible on Linux only.

## Approval log

- 2026-12-07T01:09:10+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T01:16:24+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T04:14:54+0100 — COMPLETE by main-agent@tldr-code. fixed, tests pass on a clean copy.

## Acceptance

- [x] A report that holds a path that is not UTF-8 becomes valid JSON, tested in memory; the test with a real file compiles only on Linux and has not run
