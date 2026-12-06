---
trdd-id: PVG9CZPB
title: whatbreaks on a Rust file misses use crate imports
column: complete
status: archived
created: 2026-12-06T21:13:57+0100
updated: 2026-12-06T22:30:13+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:13:57+0100
---

# whatbreaks on a Rust file misses use crate imports

Run 2026-12-06 with a debug build of the working tree (whatbreaks.rs had a worker's unfinished edits): 'tldr whatbreaks <repo>/crates/tldr-mcp/src/cache.rs <repo>/crates/tldr-mcp/src --quick' prints Importing modules 0 files, exit 0. crates/tldr-mcp/src/tools/mod.rs:22 has 'use crate::cache::L1Cache' and lib.rs:14 has 'pub mod cache'. A false 'nothing breaks'. Recheck at a clean HEAD first. Acceptance: use crate::, use super:: and mod declarations are found for a Rust file target, with tests.

## Approval log

- 2026-12-06T21:13:57+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:30:13+0100 — COMPLETE by main-agent@tldr-code. Fixed in 0c86975f; whatbreaks_rust_v1 passes. Unsupported forms are listed in docs/commands/callgraph.md..

## Acceptance checklist

- [x] Fixed in 0c86975f; whatbreaks_rust_v1 passes. Unsupported forms are listed in docs/commands/callgraph.md.
