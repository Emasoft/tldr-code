---
trdd-id: M5XFEKJT
title: C++ classes with an export macro get the macro as their name
column: complete
status: archived
created: 2026-12-07T03:21:20+0100
updated: 2026-12-07T18:31:57+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T03:21:20+0100
implementation-commits: [d53940c7]
---

# C++ classes with an export macro get the macro as their name

For 'class TINYXML2_LIB XMLNode', extract and interface name every class TINYXML2_LIB and extract also lists each as a function; inheritance names them correctly. Ignored test test_n1_extract_cpp_macro_prefixed_classes_are_named_and_not_functions (cross_command_consistency_v3).

## Approval log

- 2026-12-07T03:21:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T18:31:57+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column dev).

## Notes

- 2026-12-07: fixed in d53940c7. extract and interface now name class MACRO Name after Name. Red on HEAD: un-ignored test panics, HEAD binary names a.h classes TINYXML2_LIB. Green: 4 test runs pass, clippy and fmt clean. Left open in TRDD-Y5QF9M88: structure definitions, call graph, final and template forms, multi-base truncation, bodyless type nodes.

## Acceptance

- [x] extract names class MACRO Name after Name and lists no such function (test_n1_extract_cpp_macro_prefixed_classes_are_named_and_not_functions, red on HEAD, green at d53940c7)
- [x] interface names it after Name and lists no such function (unit test plus HEAD vs fixed binary on a.h)
- [x] inheritance keeps the right name and no longer lists variables st and p as classes (160 lib tests pass)
