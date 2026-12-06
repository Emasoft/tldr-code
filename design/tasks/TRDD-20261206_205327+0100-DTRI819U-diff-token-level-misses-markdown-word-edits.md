---
trdd-id: DTRI819U
title: diff token level misses Markdown word edits
column: todo
status: tasked
created: 2026-12-06T20:53:27+0100
updated: 2026-12-06T20:53:27+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T20:53:27+0100
---

# diff token level misses Markdown word edits

Left by TRDD-ETIAOVBO, whose closing line (compares every file) is too wide: broken symlinks and non-source files in symlinked folders are not compared, and the comparison stops at the first change found. -g token, and maybe -g expression, misses word edits in Markdown.

## Approval log

- 2026-12-06T20:53:27+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
