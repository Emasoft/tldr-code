---
trdd-id: 3B555AX7
title: reaching-defs false alarms in Elixir and OCaml
column: todo
status: tasked
created: 2026-12-07T04:55:27+0100
updated: 2026-12-08T22:41:14+0100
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
implementation-commits: [f00a982a]
---

# reaching-defs false alarms in Elixir and OCaml

Left by TRDD-OWNND9E0, by the worker's report: called names (Enum.map, List.length, Printf.printf) and bindings of case, fun and tuple patterns are called uninitialized in both languages.

## Approval log

- 2026-12-07T04:55:27+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] reaching-defs in Elixir and OCaml reports no import, called name or pattern binding as uninitialized

## Fix and verification status 2026-12-08

Fix committed as f00a982a (provisional, local). Clean-copy runs of that commit, per worker reports: new test file 4 passed; tldr-core dfg:: lib 223 passed (the tool output was truncated in the middle, the verdict comes from the result line). NOT RUN on the clean copy, host load 36-84: the exhaustive_matrix reaching-defs cells, reaching_defs_false_alarms_v1, fmt, clippy. The fix worker's own runs (loads 22-54, last edit included) report matrix 18, false-alarm suite 39, fmt and clippy exit 0, not independently repeated. Residuals in the CHANGELOG: Elixir for/with, &helper/1, OCaml let rec and module struct are not handled; unqualified OCaml calls stay reported. The card stays in todo until the four missing clean-copy steps pass.
Closing note. Verified on code identical to f00a982a (git diff --stat f00a982a HEAD over crates, Cargo files and CHANGELOG is empty; only design cards changed since): new tests 4 passed (clean copy), dfg:: lib 223 passed (clean copy), exhaustive_matrix reaching-defs cells 18 passed and reaching_defs_false_alarms_v1 39 passed (target-shared held main-tree artifacts, same sources), fmt exit 0, clippy exit 0 (clean copy), all per the verify workers' reports reports/3B555AX7/*-clean-verify-*.md, read by me. Load caps in the verify briefs were 35 on the 1-minute average, so this is not quiet-host evidence; test verdicts do not depend on load. Not closed (see the next line); the shapes named in the CHANGELOG are handled; the constructs that remain unhandled or untested are moved to TRDD-R3GB5NXK (backburner).
NOT closed: the card's original acceptance box says no called name and no pattern binding is reported, and unqualified OCaml calls (print_endline) and the constructs on TRDD-R3GB5NXK still are. The card stays in todo for the owner or a later pass to either narrow that box with a stated reason or finish the constructs; I do not tick or strike it on my own.

## Acceptance conditions

- [x] reaching-defs in Elixir and OCaml no longer reports a module-qualified or dotted call target, nor a case, fn, match, fun, let-in or destructuring pattern binding as uninitialized (tested shapes); remaining constructs tracked in TRDD-R3GB5NXK
