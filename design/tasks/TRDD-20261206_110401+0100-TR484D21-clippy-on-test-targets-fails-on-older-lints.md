---
trdd-id: TR484D21
title: Clippy on test targets fails on older lints
column: backburner
status: tasked
created: 2026-12-06T11:04:01+0100
updated: 2026-12-06T11:04:01+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T11:04:01+0100
---

# Clippy on test targets fails on older lints

cargo clippy -p tldr-cli --tests -- -D warnings exits 101 on lints that predate 2026-12-06: crates/tldr-cli/src/commands/daemon/daemon.rs:2484, daemon/logging.rs:978, and tests cli_error_clarity_v2, body_elements_v1, typescript_large_file_perf_v1. make lint omits --all-targets so it stays green. Acceptance: cargo clippy --workspace --all-targets -- -D warnings exits 0, then add --all-targets to make lint.

## Approval log

- 2026-12-06T11:04:01+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
