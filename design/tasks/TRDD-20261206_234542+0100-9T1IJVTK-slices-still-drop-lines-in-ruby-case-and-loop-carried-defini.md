---
trdd-id: 9T1IJVTK
title: Slices still drop lines in Ruby case and loop-carried definitions
column: todo
status: tasked
created: 2026-12-06T23:45:42+0100
updated: 2026-12-07T00:02:00+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T23:45:42+0100
---

# Slices still drop lines in Ruby case and loop-carried definitions

Left by TRDD-EX9JW9O4, by the worker's report, causes not traced: Ruby case/when drops parts of a wrapped call; Bash case, Scala match and Elixir case slices return only the criterion line; a definition inside a loop that only the loop condition reads is missing (while c: x = x + 1; a = a - 1); the def row of a nested function is missing when it is called; wrapped elif conditions are unchecked.

## Approval log

- 2026-12-06T23:45:42+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:45:55+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:02:00+0100 — column → todo by main-agent@tldr-code. worker stopped by a cancelled call; waits for the owner
