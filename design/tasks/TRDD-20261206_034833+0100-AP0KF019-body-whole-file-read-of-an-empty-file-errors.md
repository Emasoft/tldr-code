---
trdd-id: AP0KF019
title: Body whole-file read of an empty file errors
column: backburner
status: tasked
created: 2026-12-06T03:48:33+0100
updated: 2026-12-06T11:03:40+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:33+0100
implementation-commits: [b1d4ca33]
---

# Body whole-file read of an empty file errors

GitHub issues 24 and 31 (duplicates): body --from 1 --to 0 on an empty file must print nothing and exit 0. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:33+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
