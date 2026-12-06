---
trdd-id: MJ0QUIHF
title: cargo doc with warnings denied fails in tldr-core
column: complete
status: archived
created: 2026-12-06T21:13:45+0100
updated: 2026-12-07T00:13:21+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: docs
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:13:45+0100
---

# cargo doc with warnings denied fails in tldr-core

Left by TRDD-TR484D21, closed without it. RUSTDOCFLAGS='-D warnings' cargo doc -p tldr-core fails crate-wide, as recorded in that card. Acceptance: it passes for every workspace crate.

## Approval log

- 2026-12-06T21:13:45+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T00:13:21+0100 — COMPLETE by main-agent@tldr-code. doc build clean.

## Acceptance

- [x] cargo doc --workspace --no-deps with -D warnings exits 0, by the worker's run; the last links changed in ca6e5c54
