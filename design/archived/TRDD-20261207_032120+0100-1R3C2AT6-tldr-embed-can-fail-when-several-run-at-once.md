---
trdd-id: 1R3C2AT6
title: tldr embed can fail when several run at once
column: complete
status: archived
created: 2026-12-07T03:21:20+0100
updated: 2026-12-07T18:50:18+0100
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
implementation-commits: [21c5d06a]
---

# tldr embed can fail when several run at once

By the worker of 2U7D9PNS, three tldr embed processes started together on different folders gave one exit 1, No such file or directory. A race in the embedding cache (semantic feature). Not reproduced by the main agent.

## Approval log

- 2026-12-07T03:21:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T18:32:23+0100 — column → dev by main-agent@tldr-code.
- 2026-12-07T18:50:18+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column dev).

## Notes

- 2026-12-07: fixed in 21c5d06a (cache.lock around open cleanup and flush). Cause inferred, the error names no path. Not covered: an older tldr binary running at the same time, a race in the model download (not ruled in or out), lost updates between concurrent flushes. During the repro the worker printed the user's Hugging Face token variables into the session transcript (owner told to rotate) and downloaded arctic-embed-xs into the shared HF cache outside /tmp.

## Acceptance

- [x] Reproduced: 3 parallel tldr embed runs failed 23 of 60 before the fix (worker repro)
- [x] New unit test fails on HEAD (2 of 2, NotFound at flush) and passes on the fix (5 of 5); 14 cache tests, clippy and fmt pass
- [x] Parallel embed runs pass after the fix: 60 of 60 with a fresh cache (worker repro, not rerun by the main agent)
