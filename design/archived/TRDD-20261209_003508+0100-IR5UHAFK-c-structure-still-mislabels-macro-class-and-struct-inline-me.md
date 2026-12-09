---
trdd-id: IR5UHAFK
title: C++ structure still mislabels macro-class and struct inline methods as function
column: complete
status: archived
created: 2026-12-09T00:35:08+0100
updated: 2026-12-09T03:24:09+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-09T00:35:08+0100
implementation-commits: [fa6885bc, d4f6ba02]
---

# C++ structure still mislabels macro-class and struct inline methods as function

## Approval log

- 2026-12-09T00:35:08+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-09T03:24:09+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column backburner).

## Scope

Left by TRDD-EVR9DZBA (commit 3253d7da), per the fix worker's report reports/EVR9DZBA/20261209_002630+0100-fix.md (V by its probes): (a) a body-first member right after an access label of an export-macro class (card shape: public: void Run() {...}) is a declaration in the misparse and gets NO definition in structure; (b) the later members hoisted to top level (card shape Stop) are still labelled function; (c) inline methods of a plain C++ struct are labelled function because struct_specifier is missing from is_inside_class_or_impl (ast/extractor.rs about L4058); (d) walk_for_defs ClassDef.methods omits the body-first declaration member (I). The test test_structure_labels_inline_methods_of_macro_class_method asserts only the shapes that pass; no test pins the broken ones. Wanted: red tests for (a) to (c) first, then fixes, without changing interface output for macro classes (has_cpp_macro_misparse_ancestor).

## Acceptance conditions

- [x] (a) to (c) each have a red test and are fixed or named as intentionally unchanged

## Carried from EVR9DZBA (2026-12-09)

D1 limits, by reading macro_class_later_members (callgraph/languages/cpp.rs 222-250): later members are recovered only when the run after the first member is function_definition and comment siblings closed by an ERROR node starting with a closing brace. A field, a declaration, an access label, or any other node in that run makes it return nothing, so those members stay free functions, as before 3253d7da. The namespace case is not tested. This is conservative by design (a free function after a complete class is never taken in) and is not a regression. Fixing it needs a dump of the real node shapes for those cases first.

## Wider verify of fa6885bc (2026-12-09)

By ir5-wide.txt (result lines read by search, not whole): one cargo run of 8 tldr-cli test files on the HEAD working tree, --test-threads 4, start gate one sample 30.8, load 47 at the end, exit 0: exhaustive_matrix 677 passed, cpp_export_macro_class_v2 11, cpp_structure_labels_v1 3, and the other five files all ok with 0 failed. Not covered: the full tldr-cli suite (known-red set on 2U7D9PNS), doctests, a C control with a pre-fix baseline. Coupling noted: extractor.rs calls two pub(crate) CppHandler helpers and duplicates has_cpp_macro_misparse_ancestor from interface.rs; follow-up only. target-shared removed.
Item (d) of the Scope (walk_for_defs ClassDef.methods omits the body-first member) was not in the acceptance box and was not changed; it is not claimed fixed. D1 limits (field, declaration or access label among later members, namespace case) are unchanged and stay conservative.
