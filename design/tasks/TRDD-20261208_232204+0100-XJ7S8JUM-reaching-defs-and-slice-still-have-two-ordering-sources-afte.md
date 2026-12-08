---
trdd-id: XJ7S8JUM
title: reaching-defs and slice still have two ordering sources after H7JTXRIL
column: backburner
status: tasked
created: 2026-12-08T23:22:04+0100
updated: 2026-12-08T23:22:19+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T23:22:04+0100
---

# reaching-defs and slice still have two ordering sources after H7JTXRIL

## Approval log

- 2026-12-08T23:22:04+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Scope

Left by TRDD-H7JTXRIL (fix fc82129f). (1) dfg/reaching.rs build_def_use_chains: block_defs_before_use is a HashSet and .max_by_key(|d| d.line) breaks a tie on line by iteration order, which changes which chain gets a use; not hit by the one fixture, read by the worker and by me. (2) dfg/extractor.rs finalize still pushes DfgInfo.edges in HashMap order (defs_by_var); DfgInfo has 127 references and only the slice and reaching-defs outputs were made stable. (3) If two control edges with different labels reach one slice line, the label is now the lowest one, not the first in build_pdg order; no fixture shows that case. (4) The old-output comparison of the control label was done on slice 18 only. Wanted: a fixture that hits each, red first.

## Acceptance conditions

- [ ] each source above has a fixture and is either made deterministic or named as intentionally unordered
