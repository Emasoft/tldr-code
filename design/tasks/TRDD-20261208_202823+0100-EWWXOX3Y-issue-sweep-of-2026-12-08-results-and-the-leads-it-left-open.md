---
trdd-id: EWWXOX3Y
title: Issue sweep of 2026-12-08 results and the leads it left open
column: todo
status: tasked
created: 2026-12-08T20:28:23+0100
updated: 2026-12-08T20:28:46+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: audit
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T20:28:23+0100
---

# Issue sweep of 2026-12-08 results and the leads it left open

## Approval log

- 2026-12-08T20:28:23+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T20:28:46+0100 — column → todo by main-agent@tldr-code.

## Results

2026-12-08 worker sweep of the open GitHub issues on a debug build of HEAD 8b4ed05e, small synthetic fixtures, load 31-39 (reports/H5A8IN11/20261208_201922+0100-issue-sweep.md, local, read whole; worker measurements, not re-run by me). FIXED on a small fixture: 15, 16, 17, 18, 19 (with a gap), 20, 21 (inferred, 3000 files not 37,700), 24, 25, 26, 27, 28, 31 (duplicate of 24), 32. These are candidates for the owner to close; closing is the owner's call and nothing was posted. #22: points 1 and 2 fixed (outside-target note, explicit PATH not containing target errors), point 3 (no progress output during a long scan) open, and a possible gap where an explicit PATH inside a large repo does not bound the scan (the fixture sat inside the tldr-code repo and timed out at 120 s, so this is an observation, not a proven regression). #35: not reproduced on a 42-file tree, its own 330-file reproducer was killed at 120 s on a debug build, so INCONCLUSIVE, not closeable. #19 gap: JSON total_results shows the capped count (total_matches 15 counts cards, matching lines are 30) and the tldr references -n 20 case in a comment was not run. Not checked: 21 and 22 at real scale, 35 in a release build, .diff in 25. Untouched: 29, 30, 33 (deferred, MPAX06TU), 34 (hold), 5, 23.

## Acceptance conditions

- [ ] each lead is reproduced at real scale or on a release build, then carded as a bug or shown harmless: 22 point 3 and PATH bound, 35 reproducer, 19 total_results and references -n
