---
trdd-id: 1VQ21MO3
title: Five analysis bugs the rewritten tests exposed
column: dev
status: tasked
created: 2026-12-07T00:26:36+0100
updated: 2026-12-07T00:26:40+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:26:36+0100
---

# Five analysis bugs the rewritten tests exposed

Found while making the tests of TRDD-2U7D9PNS run without clones (report reports/tmp-repos-tests/20261207_002237+0100-tmp-repos-tests.md, section Product observations). Each was seen by the worker and not yet reproduced by the main agent.

## Approval log

- 2026-12-07T00:26:36+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] Java reaching-defs does not report a field read through this. as definitely uninitialized, and p18_nonreg_java_reaching_defs_no_field_definite_fp runs
- [ ] Lua definition resolves on the m of function m.reset() when local m is defined above
- [ ] Swift explain lists an unqualified caller inside another extension of the same type, as impact does
- [ ] OCaml interface lists functor and record modules of a small file, or a reason is recorded here
- [ ] Go specs --from-tests reads a plain testing test file, or a reason is recorded here
- [ ] med_cleanup_bundle_v1 m14_smells_notes_deep_only_analyzers is explained and passes
