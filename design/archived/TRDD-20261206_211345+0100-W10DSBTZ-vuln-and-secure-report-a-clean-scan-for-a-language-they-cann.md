---
trdd-id: W10DSBTZ
title: vuln and secure report a clean scan for a language they cannot analyze
column: complete
status: archived
created: 2026-12-06T21:13:45+0100
updated: 2026-12-06T21:37:08+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:13:45+0100
---

# vuln and secure report a clean scan for a language they cannot analyze

Run 2026-12-06: 'tldr vuln x.toml --lang json' and 'tldr secure x.toml --lang json' exit 0 with no findings; vuln also reports files_scanned 1. A language outside the taint set gives a false clean result. A folder of JSON exits 0 while a single JSON file exits 2. secure without --lang still tells the user to pass '--lang toml', the misleading text removed from vuln in 141d0373, and lists only four autodetected languages. Acceptance: an uncovered language never reads as a clean scan in vuln or secure, with or without --lang, and tests pin it.

## Approval log

- 2026-12-06T21:13:45+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:37:08+0100 — COMPLETE by main-agent@tldr-code. CLI committed in 6533e88f; taint_language_scope_v1 8 passed, lint passes. MCP and daemon were not in this card.

## Acceptance checklist

- [x] CLI committed in 6533e88f; taint_language_scope_v1 8 passed, lint passes. MCP and daemon were not in this card
