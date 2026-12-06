---
trdd-id: RPSNUOAB
title: Whatbreaks file form scans the current directory
column: backburner
status: tasked
created: 2026-12-06T03:49:13+0100
updated: 2026-12-06T03:53:33+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: false
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:13+0100
---

# Whatbreaks file form scans the current directory

GitHub issue 22. No PATH and a target outside cwd uses the target's project root with a stderr note; a target outside an explicit PATH exits 2 (breaking, CHANGELOG); shared root helper with the definition-root card. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:13+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 HOLD - the owner has not approved this behaviour change; the earlier approved true was stamped automatically by trddgrep new. Do not implement until the owner answers.
