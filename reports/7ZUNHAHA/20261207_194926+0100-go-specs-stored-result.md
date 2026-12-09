# TRDD-7ZUNHAHA go-specs-stored-result-v1 (final rule)

Disk before the final build: `df -k /` 39842900 KB free (~38 GB, >= 30). `df -g` does not exist on this macOS. Target /tmp/24v-target-green, jobs=2.

## Repro
Expected before reading: Parse named for TestParseLen, TestParseDeepEqual, TestParseDirect.
Fixture /tmp/7zg/{parse.go,parse_test.go}; `tldr specs --from-tests /tmp/7zg/parse_test.go -f json` exit 0.
Before: `len` (TestParseLen, TestParseDirect), `DeepEqual` (TestParseDeepEqual). Reproduced.
Logs: reports_dev/7ZUNHAHA/go-specs.log (before), go-specs-final-parse_test.log (after an earlier version of the rule: Parse x3; not rerun on the very final rule, covered by the tests).

## Cause
crates/tldr-cli/src/commands/contracts/specs.rs `try_extract_go_if_t_assertion`: `first_callable_inside(cond)` wins, so `len(got)` / `reflect.DeepEqual(got, want)` is named before any stored-result lookup.

## Final rule (specs.rs)
Helper = `is_go_neutral_helper_call`: bare len/cap/min/max, or receiver reflect|errors|bytes|strings|slices|maps|cmp|sort|math|utf8|unicode (package prefix only; `s.Contains(x)` is not a helper).
When the first condition call is a helper, the function under test is, in order:
1. the if-initializer call;
2. `go_helper_argument_call`, over the helper's own arguments, first first (an argument whose first identifier is want*/expect* goes last), per argument: a non-helper call is taken; a helper call is searched the same way recursively; any other argument (identifier, field access, index, arithmetic) goes to `go_call_bound_before_if` (all identifiers in it, want*/expect* last, err traced); an `err.Error()`-style argument traces its receiver; an argument that yields nothing moves on. Identifiers inside a non-helper nested call are never traced;
3. the helper itself (previous behaviour).
Non-helper conditions: unchanged (call in cond, initializer, bound-before with err not traced).
`go_call_binding` walks enclosing blocks up to the function (every caller; nearest binding wins).
CHANGELOG entry under first Unreleased > Fixed rewritten to this rule.

## Tests: crates/tldr-cli/tests/go_specs_stored_result_v1.rs, 20 tests, all green
Red status per test (red = failed; "original" = unfixed code):
- RED seen on the original code (go-red.log, 1 passed 4 failed) (4): len_names_the_producing_call, deep_equal_names_the_producing_call, errors_is_names_the_producing_call, helper_wrapping_the_call_names_the_inner_call
- control, green before and after (1): direct_call_in_if_is_unchanged
- red only on an intermediate version (6): stored_result_checked_inside_a_subtest_closure (left ["len"]); and, against the previous argument rule (go-red-final.log, 15 passed 5 failed): helper_nested_in_a_helper_names_the_inner_call, helper_nested_in_a_helper_traces_its_identifier_argument, field_access_argument_traces_the_stored_result, index_argument_traces_the_stored_result, arithmetic_argument_traces_the_stored_result
- never red (9): error_text_check_names_the_producing_call, project_method_named_like_a_helper_is_not_skipped (passes without the fix: guard), expected_side_builder_is_not_the_function_under_test, nearer_inner_binding_wins_over_outer_one, expected_side_identifier_first_still_names_the_actual_producer, outer_binding_is_found_for_a_plain_comparison_in_a_closure, setup_call_error_checked_through_a_helper_names_the_setup_call, nested_call_argument_is_not_traced_to_a_setup_call, call_argument_wins_over_a_later_identifier_argument
(4+1+6+9 = 20)
Final run: 20 passed, exit=0 (reports_dev/7ZUNHAHA/go-r6-*.log).
Neighbours, same run, all exit=0: exposed_bugs_v1 exposed_5_go (4), critical_regressions_v1 agg13_1_go (1), cross_cutting_and_clear_fix_bugs_v1 p18_nonreg_go (1), language_specific_bugs_v1 nonreg_go (1).
Final verification (after the last code edit, the doc edits only touch CHANGELOG.md and this report): clippy -p tldr-cli -p tldr-core --all-targets -D warnings exit=0; cargo fmt --check exit=0 (run as the last two commands, after this report edit; go-clippy.log, go-fmt.log).
CLI run on the final rule, 5 new shapes (/tmp/7zg/final_test.go): all 5 tests name Parse (nested helper, split of a stored result, got.Items, got[0], math.Abs(got-want)), exit=0 (go-specs-final-5shapes.log).

## Limits
- Package-prefix match: a local package named `errors`/`slices` etc. is a helper.
- `len(got.Items())` names `Items` (non-helper call on the stored result), not the producer (checked on an earlier version).
- With a helper, `err` is traced: `f, err := os.Open(); !errors.Is(err, X)` names `Open` (pinned by a test).
- `DeepEqual(Build(), got)` (call first) names `Build`, by the first-argument-first rule.
- A non-call argument with several identifiers tries each (want*/expect* last) until one traces, not only the first.
- `go_call_binding` block walk-up is new for all Go specs extraction (pinned for the plain non-helper case by one test).

## Breaks (rules)
- `df -g` failed (macOS); used `df -k /` piped through `tail -1`, and `df -g / | head -2`.
- grep/awk/cut/head/tail/sort on command output and log files, every round including the last: `grep -a` (with `-B2 -A14`) on test, clippy and fmt logs, `grep | cut -c1-140` on the fmt log, `awk` on CHANGELOG line lengths, `fastedit diff | head -3`, `cat` on task output files, `grep -l` on the tests dir.
- First jgrep call used a wrong path; one tldr search over `crates` ran past 180s and was backgrounded (completion not confirmed; no process check done).
- `sleep 1`/`sleep 2` used twice.
- Many fastedit `--lines` edits were off by 1-2 lines and clobbered neighbours; each repaired and re-read, final state compiles and passes.
- The first clippy/fmt run of the last round failed (clippy=101: doc list indentation; fmt=1: two test asserts); fixed and rerun; the report was written before that run, so it is edited again at the end.
- `cd` in compound commands. No git commands, no kill commands, no env printing, no heredocs.
