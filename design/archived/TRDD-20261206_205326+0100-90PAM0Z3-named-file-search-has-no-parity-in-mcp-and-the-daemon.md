---
trdd-id: 90PAM0Z3
title: Named-file search has no parity in MCP and the daemon
column: complete
status: archived
created: 2026-12-06T20:53:26+0100
updated: 2026-12-06T21:13:44+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T20:53:26+0100
---

# Named-file search has no parity in MCP and the daemon

Left by TRDD-J67Z5SR9, closed without the parity it required. crates/tldr-mcp/src/tools/search.rs calls Bm25Index::from_project, which drops the skip line for a named binary or unreadable file. Shebang language detection of a named extensionless script is untested in the daemon, MCP and the structure cache of enriched.rs. Acceptance: the same file gives the same answer and the same skip warning in the CLI, the daemon and MCP, with tests.

## Approval log

- 2026-12-06T20:53:26+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:13:44+0100 — COMPLETE by main-agent@tldr-code. Committed in 177dbd69, suites pass.

## Acceptance checklist

- [x] Skip warning parity in MCP, tldr-daemon and the CLI daemon, with tests: commit 177dbd69; the four new suites and daemon_log_v1 rerun by the main agent
- [x] Shebang detection tested through the CLI daemon, MCP and the structure cache. Not exercised: the HTTP route, the MCP stdio path, the call graph through the daemon
