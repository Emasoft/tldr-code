---
trdd-id: 3B555AX7
title: reaching-defs false alarms in Elixir and OCaml
column: todo
status: tasked
created: 2026-12-07T04:55:27+0100
updated: 2026-12-07T08:23:36+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T04:55:27+0100
---

# reaching-defs false alarms in Elixir and OCaml

Left by TRDD-OWNND9E0, by the worker's report: called names (Enum.map, List.length, Printf.printf) and bindings of case, fun and tuple patterns are called uninitialized in both languages.

## Approval log

- 2026-12-07T04:55:27+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] reaching-defs in Elixir and OCaml reports no import, called name or pattern binding as uninitialized
