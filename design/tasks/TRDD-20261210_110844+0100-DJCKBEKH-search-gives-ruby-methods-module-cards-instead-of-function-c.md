---
trdd-id: DJCKBEKH
title: Search gives Ruby methods module cards instead of function cards
column: todo
status: tasked
created: 2026-12-10T11:08:44+0100
updated: 2026-12-10T12:35:45+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-10T11:08:44+0100
---

# Search gives Ruby methods module cards instead of function cards

Seen 2026-12-10 on a debug build of 3cfa1147: tldr search --regex NEEDLE over a.rb holding 'def NEEDLE_rb' returns one card of kind module. A JavaScript function in the same probe got a function card. Cause not read; likely collect_structure_nodes in search/enriched.rs.

## Approval log

- 2026-12-10T11:08:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Scope

2026-12-10 probe of all code languages, one top-level function each: C, C++, Ruby and Elixir give module cards, the other 15 are right (classes and methods not probed for those). structure finds the definitions in all four. Decision (agent): for these four only, build search cards from ast::extractor::extract_definition_entries, keyed on the language that parsed the file. Moving every language to the extractor is a separate change.
