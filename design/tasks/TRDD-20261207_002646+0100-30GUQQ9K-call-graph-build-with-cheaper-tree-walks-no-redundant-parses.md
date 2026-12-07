---
trdd-id: 30GUQQ9K
title: Call graph build with cheaper tree walks, no redundant parses and parallel type resolution
column: todo
status: tasked
created: 2026-12-07T00:26:46+0100
updated: 2026-12-07T18:50:25+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: refactor
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:26:46+0100
---

# Call graph build with cheaper tree walks, no redundant parses and parallel type resolution

Second speed round after commit 4673d923. Profile in reports/search-callgraph-s1/20261207_000732+0100-s1-baseline-profile.md. Walking parsed trees (about 10.7k samples) costs more than parsing them (about 8.6k). Output must stay byte-identical.

## Approval log

- 2026-12-07T00:26:46+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T18:50:25+0100 — column → todo by main-agent@tldr-code.

## Acceptance

- [ ] Calls, impact, search and whatbreaks output is byte-identical to the build before, on several languages
- [ ] Call-graph suites of tldr-core, tldr-cli, tldr-daemon and tldr-mcp pass
- [ ] Instructions before and after are measured on the same command and recorded here
- [x] Landed in d067ea9c: calls output byte-identical on 21 folders; Lua and Scala samples had no calls at all, C++, Kotlin and Swift none across files

## Notes

- 2026-12-07: moved back to todo: no worker is on it now; open boxes stay as listed.
