---
trdd-id: 1R3C2AT6
title: tldr embed can fail when several run at once
column: dev
status: tasked
created: 2026-12-07T03:21:20+0100
updated: 2026-12-07T18:32:23+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T03:21:20+0100
---

# tldr embed can fail when several run at once

By the worker of 2U7D9PNS, three tldr embed processes started together on different folders gave one exit 1, No such file or directory. A race in the embedding cache (semantic feature). Not reproduced by the main agent.

## Approval log

- 2026-12-07T03:21:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T18:32:23+0100 — column → dev by main-agent@tldr-code.
