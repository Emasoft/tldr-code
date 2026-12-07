---
trdd-id: X01ZGFBE
title: DFG extraction treats path, macro and method names as variable uses and misses Go and Python definitions
column: backburner
status: tasked
created: 2026-12-07T11:52:44+0100
updated: 2026-12-07T11:57:04+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T11:52:44+0100
---

# DFG extraction treats path, macro and method names as variable uses and misses Go and Python definitions

The reaching-defs worker of TRDD-OWNND9E0 found that DFG extraction records names that are not variables as uses (path segments after ::, macro names, method names after a dot, match-arm pattern paths, C++ cout/endl) and misses definitions (Go receivers, range and parameters; Python except-as). Its rework is parked on branch wip/reaching-defs-extractor. It changes slice, chop, taint and SSA output: slices gained lines and dropped names. It was not accepted under OWNND9E0, whose brief allowed only report changes. Gate for this card: zero lost slice lines on whole files in every language, Ruby included (rb1 gave no data and rb4 had one unexplained full_gone row in the worker's 70-line sample).

## Approval log

- 2026-12-07T11:52:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Notes

The branch wip/reaching-defs-extractor was made with git commit-tree, so its five files never passed the pre-commit secret scan or UBS. Scan them before any of that code is merged.
