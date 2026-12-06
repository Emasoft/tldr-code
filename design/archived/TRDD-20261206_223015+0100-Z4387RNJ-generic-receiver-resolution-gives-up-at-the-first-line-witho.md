---
trdd-id: Z4387RNJ
title: Generic receiver resolution gives up at the first line without the variable
column: complete
status: archived
created: 2026-12-06T22:30:15+0100
updated: 2026-12-07T00:02:42+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T22:30:15+0100
---

# Generic receiver resolution gives up at the first line without the variable

In crates/tldr-core/src/callgraph/type_resolver.rs, find_generic_annotation, find_generic_constructor_assignment and find_generic_typed_declaration use find_var_in_line(line, var_name)? inside a backward loop, so the search stops at the first line that does not mention the variable, although the loop is meant to look at every line above the call. Affects the languages without their own resolver (Java, C, Ruby, ...). Found by reading, not by a run. Fixing it changes call-graph results.

## Approval log

- 2026-12-06T22:30:15+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:33:51+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:02:42+0100 — COMPLETE by main-agent@tldr-code. fixed in 18e9911f.

## Acceptance

- [x] Fixed, with a test that fails before the fix or a stated reason there is none
