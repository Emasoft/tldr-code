# TRDD-30GUQQ9K - call-graph build speed, round 2 (byte-identical)

Scope: crates/tldr-core/src/callgraph only. crates/tldr-core/src/ast was NOT touched; no ast change is needed for what is reported here. No new dependency, no output change, no change to the S1 scope (no narrowing, no skip, no TLDR_CALLGRAPH_MAX_FILES).

Files changed (9): callgraph/builder_v2.rs, module_path.rs, var_types.rs, type_resolver.rs, languages/mod.rs, languages/typescript.rs, languages/go.rs, languages/java.rs, languages/rust_lang.rs. Also done first as asked: the unused `mut` at builder_v2.rs (it was mine, from the chunked Step 10 loop).

## Method
- Output check: `tldr calls <tree> --max-items 1000000 -f json` and `tldr search --regex "def main" <janitor 3.9.9> --lang python`, cmp against the baseline binary, on: tldr-mcp (Rust), a copy of the callgraph sources (Rust), janitor 3.11.1 and 3.9.9 (Python), unbrowse-local/src (TypeScript), GoModel/internal/server and GoModel/internal (Go), playwright-java (a few Java files only: weak check). Every step below was byte-identical on all of them (cmp, exit 0).
- Instructions retired from `/usr/bin/time -l` (load independent). Per-step numbers are a DEBUG build of the shared checkout (one change at a time). The FINAL numbers are RELEASE (fat LTO, codegen-units 1, line tables, no strip: CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=false), built in isolated copies under /private/tmp: baseline = `git archive HEAD` (6030f60c; nothing under callgraph/ changed up to 0a920991) and candidate = the same plus only my 9 files; own target dir; copies and target dirs removed afterwards.
- Raw logs: reports_dev/search-callgraph-s1/30GUQQ9K/ (gitignored).

## The cost, from the profile
`TreeWalker` was already a plain TreeCursor depth-first walk: no `node.child(i)` and no cursor rebuilt per node in it, so item 1 is not a quadratic walk. The cost was the NUMBER of full walks: for a Python file the build walked the tree 3 times at module level (defined names; definitions and imports; var types) plus, for every function, one walk for calls and another for value refs. Non-Python files were parsed twice (handler parse_imports parses on its own, then the builder parses again).

## Changes, each measured (debug instructions retired, before to after)
1. KEEP, walks: one module-level walk collects defined names, the definition/import nodes and the var-type nodes (document order), the later passes iterate those lists. var_types.rs. Python: janitor 3.9.9 89.48e9 to 78.97e9 (-11.7%), search 99.94e9 to 89.64e9 (-10.3%). Non-Python trees: +-0.3% (noise).
2. KEEP, walks: calls and value refs of one function in one walk (`extract_python_calls_and_refs`, shared `python_value_ref`). 3.9.9: 78.97e9 to 75.24e9 (-4.7%), search -4.1%. A unit test checks it equals the two separate walks (calls, then refs, same order) on nested functions, methods, kwargs and returns.
3. KEEP, parses (item 2): `parse_imports_from_tree` on the language handler trait (default re-parses, so unchanged for languages not overridden); TypeScript/JavaScript, Go, Java and Rust override it and use the tree the builder already parsed. module_path.rs parses first, then imports. TypeScript 79.92e9 to 65.12e9 (-18.5%), Go server 26.77e9 to 20.97e9 (-21.7%), GoModel/internal 177.86e9 to 139.56e9 (-21.5%), Rust callgraph copy 42.77e9 to 37.28e9 (-12.8%).
4. KEEP, Step 10 (item 3): `apply_type_resolution` runs in parallel per chunk of 128 files (`prepare_file_irs`, rayon, order preserved) and the resolution that follows stays serial and sorted. Single-core instructions +0.2..0.7% (clone and chunk overhead); wall gain on multi-core below. Memory: at most 128 cloned FileIR alive; RSS +4..8%.
5. KEEP, algorithm (item 4): a per-file index of identifier tokens (built on the second request) answers the backward searches of find_type_annotation, find_constructor_assignment and the three generic resolvers for a plain-identifier receiver (`lines_before_with_token`, `rfind_token`). Python 3.9.9 75.15e9 to 66.01e9 (-12.2%), search 85.75e9 to 76.76e9 (-10.5%); other languages unchanged.
6. REVERTED (no clear gain): extending the token index to dotted receivers (`self.session`) and to the TypeScript annotation/constructor resolvers. Debug instructions: Python -0.1%, TypeScript +0.9%. Release instructions, isolated, one run each: TypeScript 18.85e9 to 20.47e9 (+8.6%), Python -0.2..-0.9%, Go unchanged. Time was not shown worse (see the follow-up section: hyperfine E against F, user+sys about equal, wall too noisy). The code is saved as reports_dev/search-callgraph-s1/30GUQQ9K/type_resolver.rs.F_rejected.txt.

Equivalence argument for 5 (why it is byte-identical): every consumer accepts a line only if the name sits on identifier boundaries (find_var_in_line or is_boundary), so the candidate lines (those holding the name as a whole identifier token) are exactly the lines it can accept, in the same nearest-first order. A unit test compares the token variant with the substring variant filtered by boundary, with and without a ScanScope, over CRLF, UTF-8, `$` and prefix cases. Names that are not plain identifiers keep the old substring search.

Item 3 shared-state check: apply_type_resolution and what it calls (resolve_receiver_type, find_best_vartype, enclosing_class_for_call, first_base_for_class) read the file and write the task own FileIR clone; the only static state in type_resolver.rs and resolution.rs is the thread-local SCAN_CACHE (grep for static, thread_local, Mutex, Atomic, OnceLock, Cell). Hash order never reaches output (the token index is only looked up by key).

Item 2 count: Python is parsed once per file in the build (extract_python_definitions); `extract_python_imports` (imports.rs:438) is not called by the builder (builder_v2.rs:43 is a `use`), module_path.rs:44 is the non-Python branch. Non-Python was 2 parses per file; now 1 for TypeScript/JavaScript, Go, Java, Rust. NOT done: kotlin, csharp, php, scala, ruby, lua, luau, elixir, ocaml, c, cpp, swift still re-parse in their handler (no fixture tree here to prove byte-identity); the trait default keeps them correct. I counted by reading the code and from the sample, not with a parse counter.

## Final, release, isolated copies (HEAD 6030f60c vs HEAD plus my 9 files)
Instructions retired (`calls`, single run each; every output cmp-identical to the baseline):
| tree | base | candidate | change |
|---|---|---|---|
| mcp (Rust) | 0.947e9 | 0.787e9 | -17.0% |
| callgraph sources (Rust) | 9.86e9 | 8.34e9 | -15.4% |
| janitor 3.11.1 (Python) | 22.41e9 | 18.13e9 | -19.1% |
| janitor 3.9.9 (Python) | 24.86e9 | 20.05e9 | -19.3% |
| unbrowse-local/src (TS) | 23.57e9 | 18.85e9 | -20.0% |
| GoModel/internal/server (Go) | 7.88e9 | 6.08e9 | -22.9% |
| GoModel/internal (Go) | 55.05e9 | 43.15e9 | -21.6% |
| search --regex "def main" 3.9.9 | 27.17e9 | 22.19e9 | -18.3% |

Hyperfine (-N, warm-up 1, 8 runs, both orders, medians; the machine was shared with other workers, so multi-core wall has large spread; single-core is stable):
Single core (`env RAYON_NUM_THREADS=1`), wall / user+sys / instructions:
- 3.9.9: base 1754 and 1826 ms (user 1614+sys 136), candidate 1220 and 1212 ms (user 1086+sys 131), single-core wall about 30 to 34% lower (Python); TypeScript about 19 to 21% lower. Instructions 23.46e9 to 18.37e9 (-21.7%).
- TypeScript: base 1681 and 1677 ms, candidate 1363 and 1326 ms; 22.4e9 to 17.7e9 (-21.3%).
- GoModel/internal: base 3514 ms (the other order hit an outlier run of 49 s from machine load, ignore), candidate 3132 and 3331 ms; 50.9e9 to 38.9e9 (-23.5%).
Multi core (default threads), wall medians:
- 3.9.9: base 2087 and 2137 ms (sd 285/187), candidate 984 and 954 ms (sd 72/96): about 2.2x faster.
- TypeScript: base 2613 (one 8.5 s outlier) and 1182 ms, candidate 1326 and 874 ms (order effects; noisy).
- GoModel/internal: base 1532 and 1140 ms, candidate 878 and 852 ms.
Single-core efficiency gain (instructions, about -20%) and multi-core wall gain (parallel type resolution on top, about 2x on Python) are separate; the machine-wide ceiling still applies.
Max RSS (hyperfine medians): 3.9.9 70 to 77 MiB (+10%), TypeScript 75 to 77 MiB, Go 123 to 128 MiB; about +2 to +10% overall.

## What is left, in order (release single-thread samples, leads not measured gains)
1. `lines_before` (type_resolver) is still about 25% of single-thread time on Python and TypeScript: TypeScript, Go and Rust receivers use needles with a space or `:=` that need a full-file substring scan per distinct name; the token index does not pay off there (step 6).
2. Handlers of non-Python languages walk the whole tree three or four times (parse_imports, extract_calls, extract_definitions, var types): TreeWalker was about 35% of TypeScript debug time. Fusing them is per language and invasive.
3. `named_child(i)` loops in class handling (class bases and class body) cost O(i) per call in tree-sitter, so they are quadratic in the number of members; `node.parent()` re-descends from the root. Both untested here; expected small except on huge classes.
4. `parse_imports_from_tree` for the 12 languages not done (above); per-file `LanguageRegistry::with_defaults()` was 0 to 1.6% of samples, not worth it.

## Checks
- `cargo clippy -p tldr-core --lib --tests -- -D warnings` exit 0 (the two unused functions are gone: `extract_python_var_types` removed, `extract_python_calls` kept as `#[cfg(test)]` reference for the equivalence test). `cargo fmt --check -p tldr-core` clean.
- Unit tests added: calls_and_refs equals separate walks; token variant equals boundary-filtered substring scan.
- Suites, one at a time (rc 0, passed/failed/ignored). Ignored means skipped by an #[ignore] attribute, not run; none of these needs /tmp/repos.
  - tldr-core lib callgraph: 1062 / 0 / 3 (elixir dump_elixir_ast_debug, python click core x2 are ignored)
  - tldr-core tests: callgraph_tests 29/0/0; cross_file_types_test 35/0/0; impact_analysis_test 12/0/0; type_aware_integration_tests 4/0/0; interface_multilang_tests 13/0/0; anon_callback_coverage 1/0/0; go_struct_extraction_test 14/0/0; val002_whatbreaks_affected_tests_test 3/0/0; val010_change_impact_git_path_test 2/0/0; definition_info_test 8/0/0; search_tests 34/0/1 (IgnoreSpec stub); structure_search_test 5/0/0
  - tldr-cli (calls, impact, whatbreaks, hubs, dead, references, search): cli_graph_tests 32; definition_fixes_v1 64; definition_workspace_cross_file_v1 6; determinism_and_stderr_hygiene_v1 13; explain_callers_cross_lang_v1 8; high_bundle_progress_determinism_coverage_v1 7 (isolated copy); hubs_line_population_v1 4; impact_file_arg_v1 3; impact_reference_sites_v1 3; inheritance_and_dead_cleanup_v1_test 1; naming_majority_determinism_v1 2; non_judgment_call_bugs_v1 16; references_doc_languages_v1 5; search_all_langs_v1 12; search_callgraph_scope_v1 5; search_exact_token_v1 3; search_match_lines_v1 8; search_named_file_v1 23; search_root_v1 2; search_top_k_notice_v1 16; sibling_resolver_gaps_v1 19; typescript_large_file_perf_v1 3 passed, 3 ignored (80 MB / 512 MiB / 768 MiB fixtures); whatbreaks_aliases_v1 16; whatbreaks_importers_v1 22; whatbreaks_root_v1 26; whatbreaks_rust_v1 11; whatbreaks_spelling_v1 7. All 0 failed.
  - tldr-daemon: callgraph_build_failure_not_cached_test 2; dead_handler_reports_skipped_files_test 3 (isolated copy); search_handler_named_file_test 3 (isolated copy). 0 failed.
  - tldr-mcp: search_named_file_mcp_v1 5; skipped_files_dead_test 1 (both isolated copy). 0 failed.
  - Most suites ran in the shared checkout (with other workers uncommitted edits); the first attempt of 5 suites failed for reasons outside my change (a compile error from another worker in output.rs/temporal.rs, and ENOSPC when the disk filled), so those 5 were re-run in an isolated copy (HEAD plus my 9 files, own target dir): all pass.
- Not run: bench_* and the daemon/mcp suites not listed; `impact` and `whatbreaks` output was not diffed byte for byte against a baseline binary (their suites pass); only `calls` and `search` were.

## Follow-up checks after review
- JavaScript, JSX and TSX: `calls` (no --lang, auto-detected) cmp-identical between the baseline and both candidates (E kept, F rejected) on CLAUDE_CONFIG_EDITOR, claude-mods, fastedit and visual-comunicator. Only visual-comunicator is proven to exercise the TypeScript handler on every file kind: its output (19.9 MB) holds edges whose src_file ends in .tsx, .jsx (14 files in that tree; one is animations.jsx), .js and .ts. CLAUDE_CONFIG_EDITOR and claude-mods outputs hold .ts and .tsx files; fastedit is a mixed tree whose output also holds Python entries, so it adds little for JavaScript. .jsx is covered by one tree. The builder and the TypeScript handler both parse with the TSX grammar (handler parse_source: LANGUAGE_TSX; builder: TsDialect::Tsx for typescript and javascript). Java and Rust are still only covered by the small Java tree and the two Rust trees.
- Thread-count independence of the parallel type pass: `calls` with RAYON_NUM_THREADS=1 and =3 on GoModel/internal, and =1 on janitor 3.9.9, are cmp-identical to the baseline output (candidate E, release).
- Rejection of the dotted/TypeScript token index (F), measured again with hyperfine on unbrowse-local/src (10 runs, warm-up 1, both orders, release, loaded machine). Instructions: E 17.89e9, F 19.45e9 (+8.7%). CPU time (user+sys) was LOWER for F in all four pairs: single core E 2856 and 3163 ms, F 2777 and 2904 ms; multi core E 3290 and 3223 ms, F 3134 and 3111 ms (about 2 to 9% lower). Wall time was too noisy to separate them (wall 7 to 10 s against 2.4 s of user time). The earlier isolated run also had F faster on wall (1.16 s against 1.38 s). So F trades more instructions for a few percent less CPU time; reverting it is a judgment call for the parent, made here because it adds code and state for a gain that is within noise. Re-measure on a quiet machine before deciding. The code is kept in reports_dev/search-callgraph-s1/30GUQQ9K/type_resolver.rs.F_rejected.txt.
- Wording: the suites listed above are the hand-picked call-graph, impact, whatbreaks, hubs, dead, references and search suites (45 test files plus `--lib callgraph`), not every test of the crates. TypeScript single-core wall: 1681 to 1363 ms and 1677 to 1326 ms, about 19 to 21% lower. The deletions of my own isolated copies and target dirs were requested by the coordinator.

## Docs to apply (CHANGELOG, under Unreleased; no README/docs/skill change needed)
- perf(callgraph): the call-graph build is about 20% cheaper in CPU instructions and about 2x faster in wall time on multi-core for Python projects, with identical output. Python files are walked fewer times (one collecting walk and one walk per function instead of five), TypeScript, JavaScript, Go, Java and Rust files are parsed once instead of twice, the receiver-type pass runs in parallel per chunk of 128 files, and the backward receiver searches of the Python and generic resolvers use a per-file token index. (TRDD-30GUQQ9K)
