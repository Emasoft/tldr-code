---
trdd-id: Y5QF9M88
title: C++ export-macro classes still misnamed in structure, callgraph, final and template forms
column: complete
status: archived
created: 2026-12-07T18:27:05+0100
updated: 2026-12-07T23:11:37+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T18:27:05+0100
implementation-commits: [e74b55ff]
---

# C++ export-macro classes still misnamed in structure, callgraph, final and template forms

Follow-up of TRDD-M5XFEKJT. Still wrong after that fix, per its worker report (reports/M5XFEKJT): structure definitions[] emits function XMLNode and class TINYXML2_LIB for class TINYXML2_LIB XMLNode; callgraph/languages/cpp.rs lines about 200, 487 and 720 take the first type_identifier child of class_specifier (judged from code, not run); class EXP A final : public B and template forms keep the macro name in extract and interface; class EXP A : public B, public C loses C; a multi-base class with a body reports a stray x base. Pre-existing status of the last two is inferred, not measured against the old binary.

## Approval log

- 2026-12-07T18:27:05+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T23:11:37+0100 — COMPLETE by main-agent@tldr-code. fix e74b55ff verified on clean copies; gaps moved to follow-up.

## Notes

- 2026-12-07: also open: inheritance and extract list a type that a variable declaration only names (struct timeval tv; gives a node timeval, class Foo f; gives Foo). Measured with both binaries on /tmp/m5x/w.h and v.h: before M5XFEKJT inheritance listed the variables tv/f/st/p, after it lists the type names, as extract already did.

## Acceptance

- [x] structure, calls, extract, interface and inheritance name export-macro classes after the class, not the macro, including final, template and multi-base forms; 6 of 7 new tests red on HEAD, 7 of 7 green with the fix, on clean copies (e74b55ff).
- [x] remaining gaps moved to a follow-up card (later inline members, method labels, interface bases on plain classes, negative test, type-only declarations).
