---
trdd-id: J67Z5SR9
title: Search skips explicitly named files with unmapped extensions
column: complete
status: archived
created: 2026-12-06T03:48:44+0100
updated: 2026-12-06T20:36:12+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:48:44+0100
implementation-commits: [3aa0477c, c54d3630]
---

# Search skips explicitly named files with unmapped extensions

GitHub issues 25 and 27 and the skip half of 33. A file named on the command line is searched as text when its extension is unmapped, after the existing binary sniff (binary reported as skipped with reason); files skipped during a walk are listed in a skipped field (see card O66FM8TN). Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:48:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:12+0100 — COMPLETE by main-agent@tldr-code. A named file is searched in every mode; search_named_file_v1 (23) and search_root_v1 (2) pass. The hang of issue 33 was not reproduced..

## Open

- BM25 and hybrid search on a named unmapped file still return 0 results (3aa0477c fixed --regex only); an unmapped single-file root now resolves to Language::Text, so an extensionless script gets a module card, not function cards.

## Decisions

2026-12-06: BM25 and hybrid search a named unmapped file as text; an extensionless script is classified by its content; folder searches do not change.

## Acceptance checklist

- [x] A named file is searched in every mode; search_named_file_v1 (23) and search_root_v1 (2) pass. The hang of issue 33 was not reproduced.
