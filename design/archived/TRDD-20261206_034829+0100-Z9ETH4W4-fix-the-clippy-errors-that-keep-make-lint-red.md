---
trdd-id: Z9ETH4W4
title: Fix the clippy errors that keep make lint red
column: complete
status: archived
created: 2026-12-06T03:48:29+0100
updated: 2026-12-06T12:01:31+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:29+0100
implementation-commits: [5ac79452, 40da241e]
---

# Fix the clippy errors that keep make lint red

At least 6 errors under rust 1.100 (needless_bool in tldr-core callgraph/cross_file_types.rs, surface/cpp.rs, surface/examples.rs, surface/resolve.rs, security/taint.rs; needless_late_init in fix/rust_lang.rs); clippy stopped at tldr-core so other crates may add more. Acceptance: make lint exits 0.

## Approval log

- 2026-12-06T03:48:29+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 make lint exits 0 from the surface commit on; make lint does not cover --all-targets, and cargo clippy -p tldr-cli --tests still fails on older lints in daemon/daemon.rs, daemon/logging.rs and three test files, to be carded separately.
- 2026-12-06T12:01:31+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column backburner).

## Acceptance checklist

- [x] make lint exits 0 at 40da241e (clippy fixes 5ac79452 + 40da241e)
- [x] No allow attributes added (diffs of 5ac79452 and 40da241e)
