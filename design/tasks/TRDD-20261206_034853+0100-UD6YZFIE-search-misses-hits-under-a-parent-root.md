---
trdd-id: UD6YZFIE
title: Search misses hits under a parent root
column: backburner
status: tasked
created: 2026-12-06T03:48:53+0100
updated: 2026-12-06T03:48:53+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:53+0100
---

# Search misses hits under a parent root

GitHub issue 35. A parent root must return every hit its subdirectories return; root cause to be recorded here before the fix. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:53+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
