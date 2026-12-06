---
trdd-id: 7QZZLAG8
title: diff on folders hides other changed files once one source change is found
column: complete
status: archived
created: 2026-12-06T21:29:11+0100
updated: 2026-12-06T22:13:08+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:29:11+0100
---

# diff on folders hides other changed files once one source change is found

Left by TRDD-DTRI819U. A folder diff compares non-source files only when the chosen level found no change, so a changed README is not listed next to a changed function. Documented in docs/commands/tools.md, so the output is not silent about the rule, but the list is incomplete. Also: -g token and -g expression with --semantic-only report a comment-only edit in code, while the other levels hide it. Acceptance: the folder report lists or counts the files it did not compare, and --semantic-only treats comments the same at every level.

## Approval log

- 2026-12-06T21:29:11+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:13:08+0100 — COMPLETE by main-agent@tldr-code. fixed in dced7e98.

## Acceptance checklist

- [x] Fixed in dced7e98; diff_gaps_v1, diff_identical_v1, diff_directories_v1 and the diff unit tests pass, make lint and cargo fmt clean. A real pnpm tree and Windows were not tested.
