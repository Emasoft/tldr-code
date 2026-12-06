---
trdd-id: 91K2JZVV
title: A folder diff walks cross-linked folders once per route
column: todo
status: tasked
created: 2026-12-06T21:33:03+0100
updated: 2026-12-06T21:33:03+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:33:03+0100
---

# A folder diff walks cross-linked folders once per route

Found in review of 80745dad, read in the code, not run. The cycle guard looks at the current path only, so folders that link to each other (pnpm node_modules, which the walk does not skip) are walked once per route and a diff can run for minutes. Links to a folder above are skipped without comparing their target path, so a link present on one side only reads as identical. Acceptance: bounded on a cross-linked fixture; skipped links compared by target path.

## Approval log

- 2026-12-06T21:33:03+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
