---
trdd-id: H7JTXRIL
title: slice and reaching-defs still print a different order between runs
column: complete
status: archived
created: 2026-12-07T15:35:49+0100
updated: 2026-12-08T23:39:51+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T15:35:49+0100
implementation-commits: [fc82129f]
---

# slice and reaching-defs still print a different order between runs

Left by TRDD-YOUSV7MR (7d3fd472). Per the reaching-defs worker's acceptance runs (TRDD-OWNND9E0), HEAD gave 2 to 7 distinct slice outputs on 114 of 2906 calls, differing only in array order and dep_label. Per the stable-output worker, reaching-defs also varies between runs. Not re-measured by the main agent. Wanted: both print the same bytes on every run, with a red test.

## Approval log

- 2026-12-07T15:35:49+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T23:39:51+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Locator findings 2026-12-08

From the locator report reports/H5A8IN11/20261208_212234+0100-bugcards-locate.md (partly read by the worker) plus my own read of pdg/extractor.rs build_pdg L141-369. Unordered OUTPUT sources, reaching-defs: dfg/reaching.rs build_def_use_chains ends with def_chains.into_values().collect() (a HashMap, about L435) and def_ids_to_definitions (about L746) iterates a HashSet with no sort; both feed the printed arrays. Slice side: the unordered INPUT is DfgInfo.edges, pushed in HashMap order at dfg/extractor.rs finalize L2576-2597; build_pdg appends the data edges in that order, and get_slice_rich (pdg/slice.rs 159-282) stable-sorts edges by (from_line, to_line) only, so edges tied on both lines and the first-wins dep_label depend on that order. I read build_pdg: node definitions and uses are sorted before use, and the node maps are deterministic, so they are not a source. Not read: the CLI slice and reaching_defs run bodies, the type of DfgBuilder.variables, the rest of the dfg HashMap and HashSet users. Run-to-run effect not run. Fix direction: sort at the source (finalize edges by def_line, use_line, var; sort def_use_chains and the def_ids output by a total key) and a test that runs the command in two processes and compares bytes.
Upgrade after my own reads (V): build_reaching_defs_report_with_params (reaching.rs 622-780) uses build_def_use_chains output directly with no sort, and fills blocks[].in_set and out from def_ids_to_definitions, which iterates a HashSet with no sort; dfg/extractor.rs finalize loops over the HashMap defs_by_var to push the edges. Still unread: pdg/slice.rs 159-282 first hand, the CLI slice and reaching_defs run bodies. Sorting dfg.edges changes every consumer of that field, so run tldr references and impact on DfgInfo.edges before choosing the fix site. The run-to-run effect has not been run.
Blast radius of sorting DfgInfo.edges (tldr references DfgInfo, V): 127 references, the shown 20 are bugbot l2 (context, daemon_client, ir), the archived dfg command, daemon.rs, output.rs format_dfg_text and tldr-core dataflow/abstract_interp.rs; the rest were not listed. A test cannot pin the present edge order, since it varies per process, so sorting at the source (finalize, by def_line, use_line, var, then ref columns) can only make output stable. Chosen fix site, to be confirmed by the worker: sort in finalize and sort the reaching-defs def_use_chains and the def_ids_to_definitions output by a total key; keep get_slice_rich's stable sort. Acceptance test: run the command twice in separate processes and compare bytes, for slice and reaching-defs on the dataflow fixture.
First-hand read of pdg/slice.rs get_slice_rich 159-282 (V): edges are collected in pdg.edges order; the node dep_type and dep_label are set by the FIRST edge seen for the target line, inside that loop and before the sort, so they follow pdg.edges order; then edges.sort_by_key((from_line, to_line)) and dedup_by on (from, to, dep_type, label) which removes only ADJACENT duplicates, so two edges on the same line pair with different labels can print in either order. Both are order-dependent without the finalize sort. A local fix is available regardless of the finalize decision: sort by (from_line, to_line, dep_type, label) and pick the dep_label from the sorted edges. The chosen fix site above is PROVISIONAL until the CLI run bodies and the other edges consumers are read; the run-to-run variation itself is still unrun.

## Verification status 2026-12-08

Fix fc82129f is PROVISIONAL: its green runs (new test 4/4, pdg 23, dfg 223, cli_remaining 9, fmt, clippy) were the worker's, on the working tree, loads 18-34, per its reports. A cold clean-copy verify of fc82129f (which also contains 3B555AX7's f00a982a, so it proves HEAD, not f00a982a alone) is dispatched by my session-only cron 2dfd51fe and a worker. Control-label preservation was compared with the old binary on slice 18 only. Residual sources are on TRDD-XJ7S8JUM. The scope extension (compute_block_gen sort) was accepted by me after the fact on the red-to-green diff.
CLOSING, superseding the provisional line above. Cold clean-copy verify of fc82129f, reports/verify-fc82/*-cold-verify.md and *-cold-verify-2.md (read by me; n7 output read whole): stable_slice_reaching_output_v1 4 passed, reaching_defs_elixir_ocaml_v1 4 passed, reaching_defs_false_alarms_v1 39, exhaustive_matrix reaching-defs cells 18, cli_remaining slice and reaching 9, tldr-core pdg:: 23 and dfg:: 223, fmt and clippy exit 0; 312 plus 8 tests, 0 failed, loads at step starts 14-26 in the second run, builds capped at 4 jobs. n7 reused artifacts. Scope of the claim: the dataflow fixture, 12 separate processes per command; the residual ordering sources (max_by_key HashSet tie, DfgInfo.edges HashMap order, two-control-edge label, old-output comparison on slice 18 only) are on TRDD-XJ7S8JUM. The cron 2dfd51fe is deleted.

## Acceptance conditions

- [x] slice and reaching-defs print the same bytes in 12 separate processes on the dataflow fixture, with a test that failed before the fix (3 of 4); wider coverage tracked in TRDD-XJ7S8JUM
