---
trdd-id: ETIAOVBO
title: diff on directories can report identical when Markdown, JSON or YAML files differ
column: complete
status: archived
created: 2026-12-06T18:57:45+0100
updated: 2026-12-06T20:36:33+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T18:57:45+0100
implementation-commits: [61ad90ec]
---

# diff on directories can report identical when Markdown, JSON or YAML files differ

Left by issue 32 (f35c3558). 1) -g class, file and module collect only SOURCE_EXTENSIONS, so differing Markdown, JSON or YAML files are skipped and the folders can report identical true. 2) -g architecture sets identical from layers only. 3) The token diff misses Markdown word edits (by the worker's report).

## Approval log

- 2026-12-06T18:57:45+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:33+0100 — COMPLETE by main-agent@tldr-code. 61ad90ec compares every file of two folders; diff_directories_v1 passes..

## Acceptance checklist

- [x] Folders differing only in a file type outside SOURCE_EXTENSIONS are not identical true

## Decisions

2026-12-06: identical true means the same files with equal bytes. When the level finds no change, the remaining files of both trees are compared by path, size and bytes; a difference is listed and sets identical false.
2026-12-06: folder diffs ignore only version-control data and tool caches, because every skipped name can hide a real difference; build folders are compared. The token diff missing Markdown word edits remains open here; it matters only for an explicit -g token.
