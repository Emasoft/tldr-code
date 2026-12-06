---
trdd-id: W1K1JKFY
title: All-languages regex search may show callers from another language and builds a needless call graph
column: complete
status: archived
created: 2026-12-06T18:05:27+0100
updated: 2026-12-06T19:52:53+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T18:05:27+0100
implementation-commits: [04cf4eb8]
---

# All-languages regex search may show callers from another language and builds a needless call graph

Follow-up to issue #18 (36a07368, TRDD-Z7CK9I4C). Both points are inferred from the code, not run. 1) RegexAllLangs enriches every card from the call graph of the one detected language; the name-only fallback in try_enrich_with_callgraph could give a TypeScript function the callers of a same-named Python function. 2) A match only in Markdown or JSON yields module cards, which the enrichment loop skips, yet the whole-project call graph is still built: the CPU runaway of TRDD-20BE6NQT. Fix: enrich only cards in the language of the graph, and skip the build when no card can have callers.

## Acceptance checklist

- [x] Mixed-language test with the call graph on: no card shows callers from another language
- [x] A run whose cards are all module cards does not build the call graph
- [x] --hybrid scope and lint checked

## Approval log

- 2026-12-06T18:05:27+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T19:52:53+0100 — COMPLETE by main-agent@tldr-code. Fixed in 04cf4eb8; search and hybrid suites pass.

## Decisions

2026-12-06: a card can have callers only if it is not a module card and its file belongs to the language set the call-graph builder walks. Other cards are never enriched, by name or otherwise. When no card qualifies, the graph is not built. When a needed build fails, the report carries a warning and search_mode drops +callgraph.
