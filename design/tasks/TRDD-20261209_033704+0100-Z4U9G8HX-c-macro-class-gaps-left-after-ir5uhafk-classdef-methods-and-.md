---
trdd-id: Z4U9G8HX
title: C++ macro class gaps left after IR5UHAFK - ClassDef.methods and D1 recovery limits
column: backburner
status: tasked
created: 2026-12-09T03:37:04+0100
updated: 2026-12-09T03:37:04+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-09T03:37:04+0100
---

# C++ macro class gaps left after IR5UHAFK - ClassDef.methods and D1 recovery limits

Left open on purpose when TRDD-EVR9DZBA and TRDD-IR5UHAFK were closed (agent's own narrowing of scope, no owner sign-off). (1) walk_for_defs ClassDef.methods omits the body-first declaration member of a macro class (item d of IR5UHAFK). (2) D1 limits - macro_class_later_members recovers later members only for a contiguous run of function_definition and comment siblings closed by an ERROR starting with a closing brace; a field, a declaration or an access label in that run recovers nothing, and the namespace case is untested. Both need a dump of the real node shapes first. Also has_cpp_macro_misparse_ancestor is duplicated in extractor.rs and interface.rs. The archived EVR9DZBA card still reads stays open next to a ticked box 5; it is frozen and this card is the correction.

## Approval log

- 2026-12-09T03:37:04+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
