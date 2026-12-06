---
trdd-id: 61VYK9FN
title: Definition by position stops at the import
column: dev
status: tasked
created: 2026-12-06T03:49:02+0100
updated: 2026-12-06T19:54:37+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:02+0100
---

# Definition by position stops at the import

GitHub issue 20. Resolve through the import to the definition. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:02+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Decisions

2026-12-06: relative imports resolve with or without a project root; an answer that is only the import line is recognisable as one.
