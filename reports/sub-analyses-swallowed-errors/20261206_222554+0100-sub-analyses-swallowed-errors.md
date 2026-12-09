# TRDD-Q7VXK3M2 - sub-analyses swallow per-file errors

## State at HEAD before this work (653cf1e5 + e266474c already in)
Done already: complexity/cohesion core reports carry `warnings` (header + `skipped <path>: <err>`, cap 20 + "and N more"); `todo` lifts them with the analysis prefix; `tldr cohesion` shows them (e266474c); dead has `files_skipped` + `warnings` (O66FM8TN).
Still broken, each reproduced on an HEAD build (separate `git archive` tree + target dir, nothing changed in place):
1. No count in complexity/cohesion JSON; `tldr todo` text "Files skipped: N" printed the number of warning LINES (3 files -> 11).
2. `tldr dead` on a folder where every file failed: only `Skipped <path>` lines, no "nothing was analyzed" entry (todo too).
3. Header missing when failing source files sit next to files that are skipped on purpose: markdown counted as a successful attempt in cohesion (core + `tldr cohesion` dir loop) and in complexity.
4. Header wording differed from the decision ("all N files failed" vs "nothing was analyzed: N of N files failed").

## Changes
- core `quality/complexity.rs`: `ComplexityReport.files_skipped` (omitted when 0); header text; `skipped_file_warnings`/`MAX_SKIP_WARNINGS`/`is_zero` now `pub`; a format/markup file that yields no function is not counted as an attempt.
- core `quality/cohesion.rs`: `CohesionReport.files_skipped`; header text; `has_class_extractor`, `supports_cohesion_file` (pub); a language with no class extractor is `UnsupportedLanguage` (deliberate skip, checked before the file is read; `.h` still read first for the C++ promotion).
- core `analysis/dead.rs`: `nothing_analyzed_warning(analyzed_modules, skipped)`.
- cli `commands/dead.rs`, `commands/remaining/todo.rs` (run_dead_analysis): insert that header; todo: `TodoReport.files_skipped` (max over analyses, not a sum: they overlap) lifted from each sub-report, text header uses it (or "Warnings: N" when no file was skipped); `remaining/types.rs` field.
- cli `patterns/cohesion.rs` + `patterns/types.rs`: `files_skipped`, reuse the core warning builder (deleted the duplicate copy), directory loop skips files with no class extractor, no longer counting them as attempts.
- tests: new `crates/tldr-core/tests/skipped_files_v1.rs` (7), `crates/tldr-cli/tests/skipped_files_v1.rs` (7); header wording updated in `todo_warnings_v1.rs` and `small_command_fixes_v1.rs`; core cohesion/complexity unit tests.

## Decision record (reason corrected by the coordinator)
A run where every file failed stays Ok + exit 0 + explicit warning. Reason: an Err would change the exit code of the standalone commands on a folder whose only file is unparseable, while the same file among others exits 0; one skipped-files warning channel covers both cases. (TRDD-RX6JWVVZ already turns an Err into a todo warning, so todo would not be the deciding factor.)

## The 5 checkboxes
1. Both swallow sites read in full; behaviour on a whole-directory failure recorded from a RUN: reports_dev/sub-analyses-swallowed-errors/allfail-run-old-vs-new.txt (3 UTF-16 .py files; HEAD vs new; exit 0 both). HEAD todo: per-analysis "all 3 files failed" headers, no count, no dead header; new: `files_skipped: 3` on cohesion, dead and todo, and "<analysis>: nothing was analyzed: 3 of 3 files failed; the empty result is not a clean result" for dead, complexity and cohesion.
2. `dead_code_analysis_refcount` read in full (crates/tldr-core/src/analysis/dead.rs): it takes in-memory slices, has no `?`, no Err construction; its only exit is the final `Ok(DeadCodeReport{..})`. No input reaches an Err path. The skipped-file list is built by its callers (`collect_module_infos*` in cli dead.rs), which is where the header is now added.
3. Done: `files_skipped` + `warnings` reach the JSON of complexity, cohesion (`tldr cohesion`), dead, todo; text: dead/todo/cohesion print them. Asserted on keys/messages PRESENT; absent-when-clean asserted separately.
4. Total failure stays Ok: see decision record above.
5. Red-proofed: core test file against HEAD in place (before any edit): 5 failed / 2 passed (the 2 clean-run controls). CLI test file against a `git archive HEAD` tree: 4 failed / 3 passed (2 clean-run controls + dead partial). Green after: core 7/7, cli 7/7.

## Commands (all rc=0 after the change, one cargo at a time, CARGO_BUILD_JOBS=3)
`-p tldr-core --test skipped_files_v1` 7; `-p tldr-cli --test skipped_files_v1` 7; `todo_warnings_v1` 5; `small_command_fixes_v1` 10; `todo_text_skipped_files_test` 2; `skipped_file_warning_tests` 6; `skipped_files_todo_bugbot_test` 4; `patterns_test` 59; `cli_patterns_contracts_tests` 29; `language_command_matrix` 872; `exhaustive_matrix` 677; lib: core `quality::` 526, core `analysis::dead` 64, cli `cohesion` 23, `todo` 19, `dead` 43. rustfmt --check on my files ok. Clippy not run (main agent).

## Not covered / not verified
- Scope kept to the card sites. NOT extended: `quality/health.rs`, `quality/smells.rs`, `wrappers/todo.rs`, the daemon `dead` route, which consume the same reports and drop `warnings`/`files_skipped`; TRDD-O66FM8TN owns the other ~36 sites.
- `collect_module_infos*` (cli dead.rs) ignores an `extract_from_tree` Err (`if let Ok`): such a file is neither in `skipped` nor in module_infos. If it happens on every file the dead header is not emitted; if on some, "N of N" counts only parse failures.
- The "nothing analyzed" claim for dead is derived from module_infos being empty, not from an attempted-files count.
- todo `files_skipped` is the maximum over analyses, a lower bound of the distinct files skipped.
- Tool-contract deviation: one `sed -i` (visibility `pub(crate)` -> `pub` of `is_zero`) and `sed` on a scratch capture in reports_dev; `git archive HEAD` used to build the HEAD tree.
- The invariant "files_skipped == warnings.len()" of `skipped_file_warning_tests.rs` holds only when something was analysed; in an all-failed run the header is one extra entry.

## Review round (post-fix)
- Fixed: `lift_files_skipped` no longer splits the `lift_warnings` doc (todo.rs re-read); `has_class_extractor` and `extract_classes` now share ONE table (`class_extractor`), so they cannot drift; `files_skipped` documented as a lower bound (max over analyses); dead header limit documented in `nothing_analyzed_warning`.
- Rejected: moving `skipped_file_warnings`/`MAX_SKIP_WARNINGS`/`is_zero` out of `quality::complexity` - the CLI cohesion loop and the todo path need the identical builder, a second copy is what the earlier code had and drifted; they are additive public items, no neutral module exists for them. A second `attempted` counter for dead - needs the collector in cli dead.rs reworked beyond the card; limit disclosed instead.
- Header wording "nothing was analyzed: N of N files failed" is the coordinator's decision text for this task (2026-12-06), not mine.
- Core test red-proof: run in place on HEAD code before any edit: 5 failed, 2 passed (clean-run controls). Re-run after the table refactor: core skipped_files_v1 7/7, quality::cohesion lib 65, cli skipped_files_v1 7/7, todo_warnings_v1 5, cli lib todo 19, patterns_test 59, language_command_matrix 872.
- Not run: clippy, full workspace tests (main agent, after the fan-out merges). CHANGELOG is the main agent's: besides the entry below, the existing todo-warnings-v1 entry (TRDD-Q7VXK3M2, ~line 841) still quotes `<analysis>: all N files failed` and "`tldr cohesion` does not show them yet" - both stale.

## Review round 2
- The coupling card (TRDD-0M2P188T) was finished earlier and is committed (d240c4fb: `broad_root_kind` skip present in coupling.rs); this task is the coordinator's second assignment, TRDD-Q7VXK3M2.
- dead "N of N": fixed at the source instead of reworded. `collect_module_infos_with_refcounts` (cli dead.rs, both the file and the folder branch) used `if let Ok(..)` on `extract_from_tree`, dropping the file with no entry; it now pushes a `Skipped <path>: <err>` warning, so every attempted file is either a module or a skipped entry and N of N is exact. (`collect_module_infos`, the call-graph path, already reported extract failures.) The dead rustdoc limit note remains accurate only for the daemon route.
- C headers: reviewer feared a false all-failed. A pure-C `.h` is skipped on purpose in core (no warning, no header); tests added (`cohesion_pure_c_headers_are_not_failures`, failing sources next to a C header still get the header). Known limit: the CLI `tldr cohesion` folder loop still counts a pure-C `.h` as an attempt (it cannot see the C++ promotion without reading the file), so there the header can be missing, never false.
- Helpers moved to a neutral module `quality/skipped_files.rs` (`is_zero`, `MAX_SKIP_WARNINGS`, `skipped_file_warnings`); complexity.rs imports them privately, cohesion and the CLI use the new path.
- todo text now says "Files skipped: N (items exclude them; at least, each analysis counts its own)"; blank line and long doc line tidied.
- Re-run after all edits, all rc=0: core skipped_files_v1 9, core lib quality:: 526, analysis::dead 64; cli skipped_files_v1 7, todo_warnings_v1 5, small_command_fixes_v1 10, todo_text_skipped_files_test 2, skipped_file_warning_tests 6, skipped_files_todo_bugbot_test 4, patterns_test 59, cli_patterns_contracts_tests 29, language_command_matrix 872, exhaustive_matrix 677; cli lib cohesion 23, todo 19, dead 43.
- Deviation: 4 more one-line `sed -i` path renames (use paths to the moved helpers). Clippy and full workspace tests still for the main agent.

## Docs to apply
CHANGELOG (under ## Unreleased): "- **Skipped files are counted, and a wholly failed run says so** (skipped-counts-v1, TRDD-Q7VXK3M2). `tldr cohesion`, the complexity report and `tldr todo` gain an additive `files_skipped` count (absent when 0) next to `warnings`; `tldr dead` and `tldr todo` now carry `dead: nothing was analyzed: N of N files failed; the empty result is not a clean result` when every file failed (the complexity and cohesion headers use the same wording, replacing `all N files failed`). The run still exits 0: an error exit would differ from the same file among others. A markdown or other no-class file next to failing sources no longer hides that header. `tldr todo` text prints the number of files, not warning lines (`Files skipped: 3`, was 11)."
