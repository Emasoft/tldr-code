---
trdd-id: 0C8BNHQV
title: Check MCP and the daemon for the false clean vuln and secure scan
column: complete
status: archived
created: 2026-12-06T21:37:09+0100
updated: 2026-12-06T22:05:28+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:37:09+0100
---

# Check MCP and the daemon for the false clean vuln and secure scan

TRDD-W10DSBTZ fixed the CLI only. Check the MCP tools and daemon handlers that run vuln or secure on a data-format file or an uncovered language; a file with no known extension still reports files_scanned 1 in the CLI. Acceptance: none of them reads as a clean scan, with tests.

## Approval log

- 2026-12-06T21:37:09+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:05:28+0100 — COMPLETE by main-agent@tldr-code. Committed in acf998ee.

## Acceptance checklist

- [x] MCP, daemon and the unknown-extension case: commit acf998ee, suites pass
