---
trdd-id: IVDU1YAM
title: Search truncates at top-k with no notice
column: complete
status: archived
created: 2026-12-06T03:48:40+0100
updated: 2026-12-06T18:13:47+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:40+0100
implementation-commits: [89143762]
---

# Search truncates at top-k with no notice

GitHub issue 19. total_results keeps its meaning; add total_matches and truncated; text prints showing N of M; -k 0 means no limit (breaking change from returning nothing, CHANGELOG) with a stderr note on large counts. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:40+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 HOLD - the owner has not approved this behaviour change; the earlier approved true was stamped automatically by trddgrep new. Do not implement until the owner answers.
2026-12-06 USER (verbatim, answering the hold question for #18/#19/#22): "#18 search all langs, #19 counts + -k 0, #22 exit 2,  remember to test those and to update --help and skills and readme with the changes syntax (verify also if other parts of those 3 were outdated/stale and update them)". HOLD lifted.
- 2026-12-06T18:13:47+0100 — COMPLETE by main-agent@tldr-code. fixed in 89143762, owner-approved behaviour.

## Acceptance checklist

- [x] Text and JSON say when results are cut, and whether the total is exact (search_top_k_notice_v1 passes, rerun by the main agent)
- [x] -k 0 returns everything in all search modes (same suite)
- [x] make lint and cargo fmt --check exit 0 (main agent)
- [x] --help, README, docs and skill search text updated (diff read by the main agent)
