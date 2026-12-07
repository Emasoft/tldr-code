---
trdd-id: H7JTXRIL
title: slice and reaching-defs still print a different order between runs
column: todo
status: tasked
created: 2026-12-07T15:35:49+0100
updated: 2026-12-07T15:35:49+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T15:35:49+0100
---

# slice and reaching-defs still print a different order between runs

Left by TRDD-YOUSV7MR (7d3fd472). Per the reaching-defs worker's acceptance runs (TRDD-OWNND9E0), HEAD gave 2 to 7 distinct slice outputs on 114 of 2906 calls, differing only in array order and dep_label. Per the stable-output worker, reaching-defs also varies between runs. Not re-measured by the main agent. Wanted: both print the same bytes on every run, with a red test.

## Approval log

- 2026-12-07T15:35:49+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
