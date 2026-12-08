---
trdd-id: XU7UBPFY
title: Skill doc defects from issue 23
column: todo
status: tasked
created: 2026-12-06T03:49:23+0100
updated: 2026-12-08T21:00:05+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: docs
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:23+0100
implementation-commits: [587060b4, d64f8d19, 83537f1f]
---

# Skill doc defects from issue 23

GitHub issue 23, 14 items. Run all 14 examples against the new binary after the code cards land and fix each.

## Approval log

- 2026-12-06T03:49:23+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Open

Items 1, 4, 11 and 14 remain. The folder diff text in docs/commands/tools.md must also say that architecture level compares layers first, and that the remaining files are skipped once a change is found.
2026-12-06: item 14 waits for the owner: PATH does not narrow a whatbreaks file target.

## Status 2026-12-08

- Re-check on a debug build of dbce356c (worker report reports/xu7/20261208_002850+0100-issue23-items.md, local only): items 1-13 behave as the skill text says, by that report; fixtures sat inside the repo git tree, so the large-repo and no-marker traps of items 1 and 4 were not reproduced. Item 14 (PATH does not narrow a whatbreaks file target) is an owner decision; SKILL.md now says so (83537f1f). Correction to 83537f1f's message: the old fastedit example line was a bare #... marker followed by an explanatory trailing comment, not an 'existing code' placeholder; the trailing comment was removed.
Worker found the folder-diff text already present in docs/commands/tools.md (227-236), saying the remaining files are counted but not listed where the card says skipped; a judgment call, not confirmed by me. Items 1, 4, 11 and 14 stay open.
