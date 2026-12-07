---
trdd-id: G5J0E86R
title: Java methods are counted twice by dead, smells and coupling
column: complete
status: archived
created: 2026-12-07T03:21:20+0100
updated: 2026-12-07T11:26:13+0100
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

dead counts getName and Owner.getName as two functions, smells lists one long_parameter_list twice, and coupling lists each call twice. Reproduced; see Findings.

## Approval log

- 2026-12-07T03:21:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T04:43:14+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T11:26:13+0100 — COMPLETE by main-agent@tldr-code. fixed in 7caaa280, verified in a clean copy.

## Findings

Reproduced 2026-12-07 on committed code (85dc40eb) with two Java files. dead: 4 methods give functions_analyzed 8, and each unused method is listed as many and as Owner.many. smells: one long_parameter_list is listed twice. coupling: 2 call sites give total_calls 4.
Cause of dead and smells: ast/extract.rs extract_java_functions_detailed walks the whole tree, so ModuleInfo.functions holds every method that ModuleInfo.classes also holds. Callers that chain the two lists count each method twice. A method of a nested class is also listed under the outer class. Python does not do this; the other languages with classes were not checked.
Cause of coupling: CLI patterns/coupling.rs finds calls in the file under bare names (show, getCity), then augment_with_project_call_graph adds the same calls under qualified names (OwnerController.show, Owner.getCity, line 0). Its duplicate check compares the exact pair of names, so it never matches. The score and verdict are computed from the doubled count. Languages other than Java were not checked.
Checked in the code: run_pair_mode computes the score after the call-graph rows are added, so the example gives 0.5 (4 calls over 2 x 4 functions) where 2 calls would give 0.25. A Python class with two methods gives functions_analyzed 2 and one smell, so dead and smells are right for this Python class. Python coupling and nested classes were not tried.

## Acceptance

- [x] dead, smells and coupling count each Java method and call once
- [x] The other languages with classes are checked the same way, and fixed or listed here
- [x] coupling keeps the line number of a call that both sources find
- [x] The tests that expect the doubled numbers expect the right ones (non_judgment_call_bugs_v1 agg17_3 java coupling 10; residual_bugs_v1 java rows of dead and smells)

## Notes

Fixed in 7caaa280. Languages checked: Java, C# and Elixir were double counted in dead, smells and health; Java, C#, Scala, PHP and Go in coupling. Python, TypeScript, JavaScript, Kotlin, Scala, PHP, Ruby, Swift, C++, Rust and Go were right for dead and smells. Lua, Luau, OCaml and C have no classes and were not checked for coupling.
