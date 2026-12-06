---
trdd-id: MYB7R6UC
title: Skipped files are still hidden in health, smells and cohesion next to C headers
column: complete
status: archived
created: 2026-12-06T22:52:02+0100
updated: 2026-12-06T23:15:06+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T22:52:02+0100
---

# Skipped files are still hidden in health, smells and cohesion next to C headers

Left by TRDD-Q7VXK3M2, by the worker's report, not re-checked: quality/health.rs and the low-cohesion part of quality/smells.rs drop the skipped-file warnings of the reports they use; tldr cohesion on a folder can omit the 'nothing was analyzed' line when every source file failed next to pure-C .h files; the daemon dead route lacks that line. No test reaches the extract_from_tree error arm of commands/dead.rs or the 'Warnings: N' line of todo text.

## Approval log

- 2026-12-06T22:52:02+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:52:10+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-06T23:15:06+0100 — COMPLETE by main-agent@tldr-code. fixed in a61ac348; leftovers on FTUZ01GV and U7HXF1C9.

## Acceptance

- [x] health, smells --deep, cohesion next to C headers and the daemon dead route report skipped files (a61ac348)
- [x] The two untested lines: todo Warnings line pinned by a unit test; the extract_from_tree error arm is unreachable by the worker's reading of every callee, so it has no test
