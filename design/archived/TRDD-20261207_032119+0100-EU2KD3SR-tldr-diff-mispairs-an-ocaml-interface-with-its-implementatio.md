---
trdd-id: EU2KD3SR
title: tldr diff mispairs an OCaml interface with its implementation
column: complete
status: archived
created: 2026-12-07T03:21:19+0100
updated: 2026-12-07T11:42:20+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T03:21:19+0100
---

# tldr diff mispairs an OCaml interface with its implementation

tldr diff one.ml one.mli, with 'let read path = path' and 'val read : string -> string', reports read as deleted. An .mli file is split into tokens instead of val declarations. Ignored test agg13_11_ocaml_diff_ml_vs_mli_pairs_declarations_with_bindings (quality_metrics_and_schema_v1).

## Approval log

- 2026-12-07T03:21:19+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T04:43:12+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T11:42:20+0100 — COMPLETE by main-agent@tldr-code. fixed in 41747af9, verified in a clean copy.

## Acceptance

- [x] diff of two .mli files reports whole declarations by name; diff of an .ml with its .mli pairs equal names; the two agg13_11 tests fail without the fix

## Notes

Fixed in 41747af9. Not fixed, same class of problem: a C header against its source and .d.ts files still give plain inserts or token rows, and .pyi is not supported (tldr diff y.pyi y.py: Unsupported language: .pyi). A val/let pair is always one update, even when the implementation matches the signature.
