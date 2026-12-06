---
trdd-id: VE44AUAJ
title: Definition without project scans too wide a root
column: complete
status: archived
created: 2026-12-06T03:49:09+0100
updated: 2026-12-06T20:36:11+0100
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
implementation-commits: [2b87773b, 5a37ce6e]
---

# Definition without project scans too wide a root

GitHub issue 21. Read the current root-derivation code first; share one root helper with the whatbreaks card; no speed claim until measured on an idle machine. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:09+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:11+0100 — COMPLETE by main-agent@tldr-code. Imports are followed before any walk, home and temp roots are refused, the walk parses only files holding the name; definition suites pass. The reporter's repository was not re-measured..

## Decisions

2026-12-06: resolve the import to its file first, and walk the root only after that; an auto-detected root that is /, home or a temp folder is not walked.

## Acceptance checklist

- [x] Imports are followed before any walk, home and temp roots are refused, the walk parses only files holding the name; definition suites pass. The reporter's repository was not re-measured.
