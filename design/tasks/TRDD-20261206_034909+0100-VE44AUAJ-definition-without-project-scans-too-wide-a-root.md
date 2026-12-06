---
trdd-id: VE44AUAJ
title: Definition without project scans too wide a root
column: dev
status: tasked
created: 2026-12-06T03:49:09+0100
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
approval-datetime: 2026-12-06T03:49:09+0100
---

# Definition without project scans too wide a root

GitHub issue 21. Read the current root-derivation code first; share one root helper with the whatbreaks card; no speed claim until measured on an idle machine. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:09+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Decisions

2026-12-06: resolve the import to its file first, and walk the root only after that; an auto-detected root that is /, home or a temp folder is not walked.
