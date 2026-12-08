---
trdd-id: 3B555AX7
title: reaching-defs false alarms in Elixir and OCaml
column: todo
status: tasked
created: 2026-12-07T04:55:27+0100
updated: 2026-12-08T22:22:28+0100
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

## Fix and verification status 2026-12-08

Fix committed as f00a982a (provisional, local). Clean-copy runs of that commit, per worker reports: new test file 4 passed; tldr-core dfg:: lib 223 passed (the tool output was truncated in the middle, the verdict comes from the result line). NOT RUN on the clean copy, host load 36-84: the exhaustive_matrix reaching-defs cells, reaching_defs_false_alarms_v1, fmt, clippy. The fix worker's own runs (loads 22-54, last edit included) report matrix 18, false-alarm suite 39, fmt and clippy exit 0, not independently repeated. Residuals in the CHANGELOG: Elixir for/with, &helper/1, OCaml let rec and module struct are not handled; unqualified OCaml calls stay reported. The card stays in todo until the four missing clean-copy steps pass.
