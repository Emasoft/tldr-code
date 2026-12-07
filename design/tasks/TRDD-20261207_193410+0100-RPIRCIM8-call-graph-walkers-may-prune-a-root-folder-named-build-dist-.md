---
trdd-id: RPIRCIM8
title: Call graph walkers may prune a root folder named build, dist or target
column: todo
status: tasked
created: 2026-12-07T19:34:10+0100
updated: 2026-12-07T19:34:10+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T19:34:10+0100
---

# Call graph walkers may prune a root folder named build, dist or target

Found while fixing the same bug in definition (TRDD-7ZUNHAHA, definition-skip-root-v1). By the worker's code read, not run: tldr-core callgraph/module_index.rs:217-221 filter_entry calls should_skip_directory (def 1817-1840, names build, dist, target and others) with no depth check, and callgraph/scanner.rs:350 and 487 skip by name for directories with no depth guard (the hidden-name check at 345 does guard depth > 0). So a project root named build, dist or target is likely pruned by every call-graph command. Reproduce first with calls or dead on a root named build, then fix so the root the user passed is always walked.

## Approval log

- 2026-12-07T19:34:10+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
