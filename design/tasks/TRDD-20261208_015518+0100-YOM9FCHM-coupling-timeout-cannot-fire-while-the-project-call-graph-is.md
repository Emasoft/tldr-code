---
trdd-id: YOM9FCHM
title: coupling --timeout cannot fire while the project call graph is built
column: todo
status: tasked
created: 2026-12-08T01:55:18+0100
updated: 2026-12-08T01:55:18+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T01:55:18+0100
---

# coupling --timeout cannot fire while the project call graph is built

Found by the 0M2P188T investigation (reports/0M2P188T/20261208_014750+0100-coupling-cause.md, local, Options 2): crates/tldr-cli/src/commands/patterns/coupling.rs checks its timeout only at about lines 1864/1876/1912, while build_project_call_graph (about line 1936) runs with no deadline, so a slow build ignores --timeout. Fix: plumb a deadline or cancel flag into the call-graph build config and check it in the builder loop; test that --timeout 1 on a tree whose build takes longer exits on time with the timeout error. Line numbers come from the worker report; re-derive before editing.

## Approval log

- 2026-12-08T01:55:18+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
