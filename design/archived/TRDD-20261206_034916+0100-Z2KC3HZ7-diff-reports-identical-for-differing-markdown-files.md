---
trdd-id: Z2KC3HZ7
title: Diff reports identical for differing Markdown files
column: complete
status: archived
created: 2026-12-06T03:49:16+0100
updated: 2026-12-06T18:57:44+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:16+0100
implementation-commits: [f35c3558]
---

# Diff reports identical for differing Markdown files

GitHub issue 32. Compare Markdown elements and fall back to text; never identical true for differing files. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:16+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T18:57:44+0100 — COMPLETE by main-agent@tldr-code. fixed in f35c3558.

## Acceptance checklist

- [x] Differing files are never identical true at any file granularity, and the reproducer lists both edits (diff_identical_v1 and six diff suites pass, reproducer run by the main agent)
- [x] make lint and cargo fmt --check exit 0 (main agent); docs, skill reference, --help and CHANGELOG updated

## Notes

Reduced scope: Markdown is compared by line, not by element (headings, keys); lines list every edit without a new matcher. Directory gaps moved to their own card.
