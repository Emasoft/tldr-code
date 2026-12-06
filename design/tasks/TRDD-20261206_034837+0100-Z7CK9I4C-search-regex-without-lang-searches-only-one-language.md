---
trdd-id: Z7CK9I4C
title: Search regex without lang searches only one language
column: backburner
status: tasked
created: 2026-12-06T03:48:37+0100
updated: 2026-12-06T03:54:33+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: false
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:37+0100
---

# Search regex without lang searches only one language

GitHub issue 18. Plan: --regex without --lang searches every language present (deliberate default change, CHANGELOG), JSON languages_searched. Extra acceptance: measure the cost on a large tree before landing; if much slower, gate behind a flag and keep a notice naming skipped languages instead. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:37+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 HOLD - the owner has not approved this behaviour change; the earlier approved true was stamped automatically by trddgrep new. Do not implement until the owner answers.

## Acceptance

Gate: on an idle host (load average below the core count), time the same --regex query on a tree of at least 20,000 files with and without the change; if the new default is more than 2x slower, ship it behind a flag and keep a notice naming the skipped languages.
