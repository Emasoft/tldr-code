---
trdd-id: 61VYK9FN
title: Definition by position stops at the import
column: complete
status: archived
created: 2026-12-06T03:49:02+0100
updated: 2026-12-06T20:36:09+0100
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
implementation-commits: [2b87773b]
---

# Definition by position stops at the import

GitHub issue 20. Resolve through the import to the definition. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:02+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:09+0100 — COMPLETE by main-agent@tldr-code. The issue 20 reproducer resolves to lib.ts line 1 without a marker; definition_fixes_v1 passes, make lint and fmt are clean..

## Decisions

2026-12-06: relative imports resolve with or without a project root; an answer that is only the import line is recognisable as one.

## Acceptance checklist

- [x] The issue 20 reproducer resolves to lib.ts line 1 without a marker; definition_fixes_v1 passes, make lint and fmt are clean.
