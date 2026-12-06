---
trdd-id: 2X0BI3CT
title: Logs reads gh run view log output as one entry
column: complete
status: archived
created: 2026-12-06T03:49:20+0100
updated: 2026-12-06T19:05:12+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:20+0100
implementation-commits: [13f05a07]
---

# Logs reads gh run view log output as one entry

GitHub issue 15. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T19:05:12+0100 — COMPLETE by main-agent@tldr-code. fixed in 13f05a07.

## Acceptance checklist

- [x] The reproducer returns only the FAIL line, and a real 5,746-line gh log gives 5,635 entries whose only multi-line ones have no timestamps of their own (run by the main agent)
- [x] logs suites, make lint and cargo fmt --check pass (main agent)
