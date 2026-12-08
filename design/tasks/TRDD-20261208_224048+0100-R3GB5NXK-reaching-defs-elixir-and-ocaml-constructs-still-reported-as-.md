---
trdd-id: R3GB5NXK
title: reaching-defs Elixir and OCaml constructs still reported as uninitialized after 3B555AX7
column: backburner
status: tasked
created: 2026-12-08T22:40:48+0100
updated: 2026-12-08T22:40:59+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T22:40:48+0100
---

# reaching-defs Elixir and OCaml constructs still reported as uninitialized after 3B555AX7

## Approval log

- 2026-12-08T22:40:48+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Scope

Left by TRDD-3B555AX7 (fix f00a982a). Likely still reported as uninitialized in reaching-defs, by the fix worker's reading and not tested: Elixir for x <- xs and with p <- e generator bindings, &helper/1 captures, @attr reads, unqualified calls without parentheses; OCaml let rec self-calls inside a function, names defined inside module .. struct (ocaml_bindings reads only top-level value_definition), for i = loop variables, unqualified stdlib calls (print_endline, probed as reported). Also untested: a top-level OCaml let name hides an unbound use of the same name in a function that never defines it. Wanted: one fixture per construct, red first, and each either handled or named as intentionally reported.

## Acceptance conditions

- [ ] each construct above is covered by a fixture and either handled or named as intentionally reported
