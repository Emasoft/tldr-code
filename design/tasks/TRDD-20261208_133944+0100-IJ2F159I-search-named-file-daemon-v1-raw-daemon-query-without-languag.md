---
trdd-id: IJ2F159I
title: search_named_file_daemon_v1 raw_daemon_query_without_language_matches_the_cold_cli fails on HEAD
column: todo
status: tasked
created: 2026-12-08T13:39:44+0100
updated: 2026-12-08T13:40:00+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T13:39:44+0100
---

# search_named_file_daemon_v1 raw_daemon_query_without_language_matches_the_cold_cli fails on HEAD

## Approval log

- 2026-12-08T13:39:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T13:40:00+0100 — column → todo by main-agent@tldr-code.

## Context

Found by the CUGF3G0B clean-copy verify: tests/search_named_file_daemon_v1.rs raw_daemon_query_without_language_matches_the_cold_cli panics at line 161 (results array) on HEAD and on 7d71515e alike, so it is not caused by the 3b work. The raw daemon query without language is now answered with a miss by a served daemon, which may be the new cause or a pre-existing one; the card owner must read the test and decide.
