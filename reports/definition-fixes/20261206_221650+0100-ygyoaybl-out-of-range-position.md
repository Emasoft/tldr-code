# TRDD-YGYOAYBL: out-of-range definition position (test vs exit code)

Verdict: production is right, test was stale; test was ALREADY fixed at HEAD by commit 7e4b0900 (2026-09-13, `remaining_test.rs::definition_command::test_definition_invalid_position` now asserts `.failure()` + stderr has `9999` and the file line count). The card body does not contradict "fix the test": it leaves the question open and requires the contract to be established from source/docs/history. No production change; `definition.rs` untouched this task. Files changed: `crates/tldr-cli/tests/definition_fixes_v1.rs` (new tests only). `remaining_test.rs` mutated twice for the red proof and restored (git diff --stat empty).

## Card checkboxes
1. Contract established (from source, tests, history, not from convenience): `find_symbol_at_position` (definition.rs) validates the position before parsing and returns `invalid_argument("line N out of range (file has M lines)")` / `("column C out of range on line N (line has B bytes)")`; `run()` wraps it as `definition not found for FILE:L:C: invalid argument: ...`, exit 1. Introduced by ef5f6cf7 (2026-05-06, language-coverage-fixes-v1 P4.BUG-N3) with the comment that out-of-range positions used to echo the whole file; the non-zero exit of unresolved positions comes from 397e1144 (2026-05-04, med-cleanup-bundle-v1 M2) (attribution inferred from message-string `git log -S`). `language_coverage_fixes_v1::test_n3_definition_oob_returns_bounded_error` has pinned "exit non-zero, `out of range`, stderr < 1024 bytes" since then. No doc, help text or code comment promises exit 0: searched one path per call with `--lang markdown` for `out of range|out-of-range|invalid position|graceful|placeholder|empty result` in docs/, skills/ and README.md (only unrelated hit: docs/MCP.md:115 and its skills copy, "degrades gracefully to BM25-only"); `graceful|placeholder|exit 0` in definition.rs has ONE hit, read in full: the comment in `is_scope_node` (lines 826-959) that says a plain-text file's "placeholder tree root is an empty Bash `program`", unrelated to positions or exit codes (an earlier line here said "no hit"; that was wrong). docs/commands/ast.md says nothing about out-of-range. The only statement of the opposite was the stale test comment "gracefully handles invalid positions (returns placeholder, exit 0)" from the initial release (d64deada).
2. Pre-existence: NOT measured at a pre-wave checkout (the brief forbids checkout/stash). Evidence by git log only: the error path predates the 2026-09-10 wave by 4 months (ef5f6cf7, 397e1144), so the stale assertion contradicted production since 2026-05-06 at the latest; why the 2026-09-08 baseline did not list it is not established here.
3. Exactly one side fixed: the test (done in 7e4b0900). Production left alone because its behaviour is deliberate, documented by an earlier test, and the message already names the line asked for and the line count.
4. Red proof, by editing only my test file, restored after each (never definition.rs):
   - expected value mutated (`contains("9999")` -> `"9998"`): `test_definition_invalid_position` FAILED, `Unexpected stderr, failed (var.contains(9998) && var.contains(13))` (reports_dev/definition-fixes/redproof-expected-mutated.txt, exit 101);
   - input mutated (line `9999` -> valid line `12`): FAILED `Unexpected success` (redproof-mutated.txt, exit 101);
   - restored: passes (exit 0), `git diff --stat` on remaining_test.rs and definition.rs empty.
   - New tests in definition_fixes_v1 pin behaviour that already holds, so they could not fail first; their assertion helper is proven by `oob_assertion_rejects_a_success` (a fabricated exit-0 result must panic).

## What each position does (target/debug/tldr, 4-line file `def a(): / return 1 / (empty) / x = a()`)
- line 9999, line 5 (count+1), line 0: exit 1, stdout empty, `line N out of range (file has 4 lines)` (0 is rejected like past-the-end; `-f json`, `-f text`, `-q` identical, error is on stderr in every format).
- column past the end (`4 8`, `3 5`): exit 1, `column C out of range on line N (line has B bytes)` (units are bytes).
- column == line length (`4 7`), a column on punctuation (`4 6`), empty line column 0 (`3 0`): in range, so no out-of-range error; exit 1 with `unresolved at FILE:L:C — symbol '' not found in scope`. The message is accurate but does not say that no identifier is at that spot; left unchanged (not an out-of-range case, no instruction to change it).
- valid position (`4 4`, `1 0`): exit 0.

## New tests (definition_fixes_v1)
`out_of_range_lines_exit_1_and_name_the_line_and_the_line_count` (9999, 5, 0 x json/text), `a_column_past_the_end_of_the_line_exits_1_and_names_column_line_and_length`, `an_in_range_position_on_no_identifier_exits_1_with_an_unresolved_message`, `the_same_file_with_a_valid_position_exits_0`, `oob_assertion_rejects_a_success`.

## Commands (all exit 0)
definition_fixes_v1 64 passed; definition_workspace_cross_file_v1 6; remaining_test definition 11; sibling_resolver_gaps_v1 8; med_cleanup_bundle_v1 1; med_low_schema_cleanup_v1 2; language_coverage_fixes_v1 definition 1; `cargo clippy -p tldr-cli --all-targets -- -D warnings` exit 0 (CARGO_BUILD_JOBS=3); rustfmt --check on definition_fixes_v1.rs ok.

## Docs to apply (docs/commands/ast.md: read lines 270-302; section `## definition` starts at 272; insert the paragraph below as a new paragraph right after line 287, the one-line paragraph that starts `The position form (`FILE LINE COLUMN`)` and ends `as does any symbol that is not found.`, before `**Example:**`)
`A line outside the file (0 or past the last line) or a column past the end of its line is an error: exit 1, nothing on stdout, and stderr names the position asked for and the file's line count (or the line's length in bytes). A position inside the file that lands on no identifier also exits 1 (`unresolved at ...`).`

## Not verified
- Pre-existence at a pre-wave checkout (see 2). Other languages not probed (the check is language independent, before parsing). Multi-byte lines: the column limit counts bytes.
- History attribution is inferred: `git log -S` matched the message strings, not the exit-code change itself (397e1144 / 86f261f5 for the non-zero exit of unresolved positions; ef5f6cf7 for the out-of-range messages).
- The red-proof mutations edited the shared `remaining_test.rs` for two short windows; no check that another worker built during them. The new definition_fixes_v1 tests pin behaviour that already held (no failing-first run possible); `oob_assertion_rejects_a_success` proves the helper, not the CLI.
- Scratch files for the position probes were in /tmp/ygy (not reports_dev). The "no identifier" test pins only exit 1 and the absence of "out of range", not the message wording.
