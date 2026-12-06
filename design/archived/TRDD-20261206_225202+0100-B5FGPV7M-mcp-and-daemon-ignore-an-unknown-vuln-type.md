---
trdd-id: B5FGPV7M
title: MCP and daemon ignore an unknown vuln_type
column: complete
status: archived
created: 2026-12-06T22:52:02+0100
updated: 2026-12-06T23:33:38+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T22:52:02+0100
---

# MCP and daemon ignore an unknown vuln_type

tldr_vuln and the daemon vuln route treat an unknown vuln_type as no filter, as they did for language before TRDD-78RN8MQH.

## Approval log

- 2026-12-06T22:52:02+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:52:10+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-06T23:33:38+0100 — COMPLETE by main-agent@tldr-code. fixed and committed.

## Acceptance

- [x] MCP and daemon reject an unknown vuln_type and list the valid ones, with a test each
