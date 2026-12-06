---
trdd-id: PF1Z7QBY
title: Definition NAME DIR gives no hint toward symbol
column: complete
status: archived
created: 2026-12-06T03:48:59+0100
updated: 2026-12-06T20:36:08+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:59+0100
implementation-commits: [2b87773b]
---

# Definition NAME DIR gives no hint toward symbol

GitHub issue 17. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:59+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:08+0100 — COMPLETE by main-agent@tldr-code. The by-name form is shown and exit 2 kept; definition_fixes_v1 passes (32 tests), make lint and fmt are clean..

## Decisions

2026-12-06: keep exit 2 and print the --symbol NAME --file FILE form as a hint.

## Acceptance checklist

- [x] The by-name form is shown and exit 2 kept; definition_fixes_v1 passes (32 tests), make lint and fmt are clean.
