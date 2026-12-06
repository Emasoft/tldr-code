---
trdd-id: Z7CK9I4C
title: Search regex without lang searches only one language
column: dev
status: tasked
created: 2026-12-06T03:48:37+0100
updated: 2026-12-06T17:25:37+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:37+0100
blocked-by: []
pre-block-column: 
---

# Search regex without lang searches only one language

GitHub issue 18. Plan: --regex without --lang searches every language present (deliberate default change, CHANGELOG), JSON languages_searched. Extra acceptance: measure the cost on a large tree before landing; if much slower, gate behind a flag and keep a notice naming skipped languages instead. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:37+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 HOLD - the owner has not approved this behaviour change; the earlier approved true was stamped automatically by trddgrep new. Do not implement until the owner answers.
2026-12-06 USER (verbatim, answering the hold question for #18/#19/#22): "#18 search all langs, #19 counts + -k 0, #22 exit 2,  remember to test those and to update --help and skills and readme with the changes syntax (verify also if other parts of those 3 were outdated/stale and update them)". HOLD lifted.
2026-12-06: PAUSED by main agent when the owner ordered the self-regulation redesign. The stopped worker left uncommitted edits (CHANGELOG.md, README.md, search.rs, output.rs, enriched.rs, docs/commands/search.md, skills/tldr-code SKILL.md and references/search.md, new tests/search_all_langs_v1.rs); not yet reviewed. Known defect in those docs: match_count called "uncapped total" (should say not capped to 20; regex run stops at max(top_k*10,200)).
- 2026-12-06T17:16:02+0100 — column → blocked. parked on wip/search-18-all-langs (78180bb1) until self-regulation TRDD-20BE6NQT lands
- 2026-12-06T17:25:37+0100 — column → dev. owner 2026-12-06: fix the bugs before structural changes Cleared blocked-by (--clear-blocker override).

## Acceptance

Gate: on an idle host (load average below the core count), time the same --regex query on a tree of at least 20,000 files with and without the change; if the new default is more than 2x slower, ship it behind a flag and keep a notice naming the skipped languages.
