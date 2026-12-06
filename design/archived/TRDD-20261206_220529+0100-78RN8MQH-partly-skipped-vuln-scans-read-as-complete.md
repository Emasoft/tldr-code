---
trdd-id: 78RN8MQH
title: Partly skipped vuln scans read as complete
column: complete
status: archived
created: 2026-12-06T22:05:29+0100
updated: 2026-12-06T22:52:09+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T22:05:29+0100
---

# Partly skipped vuln scans read as complete

Left by TRDD-0C8BNHQV (acf998ee). Through MCP and the daemon, unreadable files next to a readable one are only printed on stderr; a file that fails to parse counts as scanned everywhere; shebang scripts are refused, not scanned. Acceptance: the core report carries the skipped files, every surface shows them, and a shebang script in a covered language is scanned.

## Approval log

- 2026-12-06T22:05:29+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:52:09+0100 — COMPLETE by main-agent@tldr-code. fixed in 6b67c790.

## Acceptance checklist

- [x] Fixed in 6b67c790. Core, CLI, MCP and daemon security suites pass, make lint clean.
