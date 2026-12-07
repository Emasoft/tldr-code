---
trdd-id: GLZM153O
title: Should tldr dead refuse a file that a symlink brings in from outside the folder
column: backburner
status: tasked
created: 2026-12-07T00:35:18+0100
updated: 2026-12-07T01:00:58+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:35:18+0100
---

# Should tldr dead refuse a file that a symlink brings in from outside the folder

The default tldr dead analyses such a file. tldr dead --call-graph, health and smells --deep refuse it as a path traversal and report it as skipped. So the same folder gives different answers. A worker made the default refuse too; the main agent took that out because it changes what users get and nobody asked for it (TRDD-KYHQ5IIX). Owner decision.

## Approval log

- 2026-12-07T00:35:18+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] The owner has chosen analyse, refuse, or follow only links named on the command line, and every path does that

## Notes

- smells --deep also refuses a file linked from outside the folder, like --call-graph and health.
