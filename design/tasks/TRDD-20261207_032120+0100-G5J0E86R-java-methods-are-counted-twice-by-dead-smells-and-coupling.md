---
trdd-id: G5J0E86R
title: Java methods are counted twice by dead, smells and coupling
column: todo
status: tasked
created: 2026-12-07T03:21:20+0100
updated: 2026-12-07T03:29:53+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T03:21:20+0100
---

# Java methods are counted twice by dead, smells and coupling

By the worker of 2U7D9PNS, dead counts getName and Owner.getName as two functions, smells lists one long_parameter_list twice, and coupling lists each call twice. Not reproduced by the main agent.

## Approval log

- 2026-12-07T03:21:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Findings

Reproduced 2026-12-07 on committed code (85dc40eb) with two Java files. dead: 4 methods give functions_analyzed 8, and each unused method is listed as many and as Owner.many. smells: one long_parameter_list is listed twice. coupling: 2 call sites give total_calls 4.
Cause of dead and smells: ast/extract.rs extract_java_functions_detailed walks the whole tree, so ModuleInfo.functions holds every method that ModuleInfo.classes also holds. Callers that chain the two lists count each method twice. A method of a nested class is also listed under the outer class. Python does not do this; the other languages with classes were not checked.
Cause of coupling: CLI patterns/coupling.rs finds calls in the file under bare names (show, getCity), then augment_with_project_call_graph adds the same calls under qualified names (OwnerController.show, Owner.getCity, line 0). Its duplicate check compares the exact pair of names, so it never matches. The score and verdict are computed from the doubled count. Languages other than Java were not checked.

## Acceptance

- [ ] dead, smells and coupling count each Java method and call once
- [ ] The other languages with classes are checked the same way, and fixed or listed here
- [ ] coupling keeps the line number of a call that both sources find
- [ ] The tests that expect the doubled numbers expect the right ones (non_judgment_call_bugs_v1 agg17_3 java coupling 10; residual_bugs_v1 java rows of dead and smells)
