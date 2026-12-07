---
trdd-id: 2U7D9PNS
title: tldr-cli unfiltered run is red — the 2026-09-08 baseline set
column: todo
created: 2026-09-10T14:24:17+0200
updated: 2026-12-07T18:50:24+0100
current-owner: session-claude
task-type: infra
scope: project
min-approval-requirement: none
labels: [test-failure, baseline, suite-health]
status: tasked
implementation-commits: [141d0373]
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:27:00+0100
---

# tldr-cli unfiltered run is red — the 2026-09-08 baseline set

## Symptom

`cargo test -p tldr-cli` with no filter does not go green. It has not gone
green since at least 2026-09-08, and the reds are a stable, enumerated set —
not a moving target. Because the run is red by default, every new red has to be
diffed against this set by hand before anyone can tell whether their change
broke something, which is the actual cost and the reason this card exists.

## Scope

**One acceptance condition: `cargo test -p tldr-cli` (UNFILTERED) exits 0,
captured from cargo's own exit status, never a wrapper's.**

This card owns that condition and nothing else. It exists because
TRDD-DPL55YB3 carried it as an acceptance box it could never satisfy — that
card is about one JSON key, and a whole-crate green run depends on a dozen
unrelated mechanisms. Parking the ambition on a card that cannot deliver it is
how a card stalls forever; it lives here instead, where the dependencies can
be listed honestly.

## Depends on

`blocked-by:` is deliberately EMPTY and this section is prose, because a
non-empty `blocked-by:` would mandate `column: blocked`, and this card is not
blocked — it is a coordination card whose work is to drive the list below to
zero. Recording the dependencies as prose keeps it on the board and workable.

**Carded, with real ids:**

- **TRDD-YGYOAYBL** — `definition_command::test_definition_invalid_position`
  (`remaining_test`): binary exits 1 on an out-of-range line, test asserts
  success.
- **TRDD-3TCJKGWM** — the unit-1 chop regression
  (`chop_resolves_python_init_dunder`). **Do not touch that card from here** —
  it is owned and in flight.

**Uncarded baseline groups.** Names at
`reports/integration-failure-set/20260908_140723+0200-head-integration-failures.md`,
**lines 203-228** (26 tldr-cli names recorded at HEAD `1af53fb`):

| group | count | shape |
|---|---|---|
| flask-fixture-gated (`schema_cleanup_v1`, `schema_unification_v1`, and siblings) | 16 | panic `test fixture missing: /tmp/repos/flask (clone the flask repo before running)` — an unmet environmental precondition, not a code defect |
| `secure_sweep_tests` `path` key | 3 | `test_secure_json_structure`, `test_secure_single_file`, `test_secure_sub_results_structure` |
| help text | 2 | e.g. `m16_similar_help_lists_by_chunk_flag` |
| `line_number` missing | 1 | |
| `daemons=[]` | 1 | |

**Also in the way, in a different crate:** tldr-core's
`ruby_io_popen_with_user_input_via_compute_taint`. It is recorded as
**pre-existing per `reports/colony/classified-failures.txt`** (line 54) and was
**NOT re-measured at a pre-wave commit** — the pre-existing status is inherited
from that report, not established here, and must not be quoted as if it were.

## The trap this card must avoid

Sixteen of the reds are one missing fixture. Making them green by cloning flask
into `/tmp/repos/` on one machine turns a visible unmet precondition into an
invisible one: the suite goes green here and stays red for everyone else, with
no signal saying why. The `#[ignore]` route keeps the precondition legible in
the test list. Whichever is chosen, it must be chosen for a stated reason, and
a green run bought by a machine-local side effect is not a green run.

## Acceptance

- [ ] The 16 fixture-gated tests either carry `#[ignore]` with a reason naming
      the missing fixture, or the flask clone is provisioned by something the
      repo owns (a script, a CI step) rather than by hand on one machine. The
      choice and its reason are recorded here.
- [ ] Every other red above has its own card or a landed fix — none is left as
      a line in this table with nothing behind it.
- [ ] `cargo test -p tldr-cli` UNFILTERED exits 0, cargo's own status, and the
      run is repeated once to catch a load-sensitive pass.
- [ ] The count of reds is re-derived from a fresh run before this card is
      closed, not carried over from the 2026-09-08 report. The set is a
      snapshot and this card must not outlive its accuracy.
- [x] The ten test files of a45817fc are read in full by someone who did not write them
- [ ] The weak tests of a45817fc fail when their fixture is hidden (by the worker's report, four semantic tests and agg12_6; its report counts five, the commit message six)
- [ ] The new fixtures of hygiene_and_crash_fixes_v1 reach the Kotlin and OCaml paths that the old header names; the old tests used real projects on purpose
- [ ] non_judgment_call_bugs_v1 agg17_6: the in-bounds chop test reaches the branch it is named after (now its lines are plain statements, and it accepts any error); the out-of-bounds test asks for the words outside function (now it accepts could not)
- [ ] context_relative_and_ts_colon_v1 one_file puts a root marker (.git) in its fixture, so the graph path is a nested relative path, as in the bug
- [ ] quality_metrics_and_schema_v1 agg13_11 fails without the OCaml fix (EU2KD3SR); real_repo_fixes_v1 test_r2 compares class names (M5XFEKJT)
- [ ] Exact counts: halstead per language, the two one-definition checks of quality_metrics_and_schema_v1, the search mode of ux_and_explain_completeness_v1; the header of non_judgment_call_bugs_v1 about aggregate matches its test
- [ ] hygiene_and_crash_fixes_v1: the cold cache test uses an empty cache folder (now the real one); the semantic tests check that the fixture produced chunks; agg12_6 does not claim that its fixture matters
- [x] bugbot unit tests (check.rs, changes.rs, baseline.rs init_git_repo) ignore the exit status of git commit and run the user's global git hooks; under load the commit failed, HEAD did not exist, and a different test failed on each run. Commit with -c core.hooksPath=/dev/null and assert success.

## Relationships

- TRDD-DPL55YB3 — where the whole-crate-green ambition came from; its box 4 was
  reworded to its own three files and points here.
- TRDD-YM857S4Y — wall-clock thresholds. The `l2_ir_cost_bench_05_taint`
  instance can redden an unfiltered run without any code being wrong.

## Notes

- Sibling red gate, pre-existing at a5bff82, outside any wave card: clippy -p
  tldr-core --lib --tests -D warnings fails at
  crates/tldr-core/tests/perf_abstract_interp_benchmark.rs:394
  (unnecessary_sort_by); fmt is TRDD-U5KJ5A8R.
2026-12-06: the 16 flask tests are ignored with that reason, because a hand-made clone would hide the precondition. All other listed reds pass. Left: an unfiltered run; flask-gated suites outside the list (named in reports/known-red).
2026-12-07: 6 of 38 files that mention /tmp/repos now use inline fixtures (93 tests: 89 run, 4 ignored). List of the other 32 in reports/tmp-repos-tests/20261207_002237+0100-tmp-repos-tests.md. The fixtures were built against current behaviour; the original bugs were not put back to see the tests fail. Product bugs found: TRDD-1VQ21MO3.
The 32 other files: residual_bugs_v1, language_specific_bugs_v1, non_judgment_call_bugs_v1, ux_and_explain_completeness_v1, context_relative_and_ts_colon_v1, quality_metrics_and_schema_v1, real_repo_fixes_v1, hygiene_and_crash_fixes_v1, critical_regressions_v1, cross_command_consistency_v3 (a worker has these ten); then verification_and_metrics_completeness_v1, schema_cleanup_v1 (already ignored), pattern_match_arm_undercount_v1, p19_secondary_fixes_v1, surface_gaps_v1, resources_ast_gate_v1, language_coverage_fixes_v1, vuln_secure_autodetect_parity_v1, interface_extraction_ocaml_elixir_v1, deps_and_surface_graceful_degrade_v1, explain_cross_command_consistency_v1, determinism_and_stderr_hygiene_v1, vuln_js_test_file_suppression_v1_test, vuln_js_res_json_fp_narrowing_v1_test, vuln_format_sql_fp_narrowing_v1_test, typescript_large_file_perf_v1, secure_utf8_tolerance_v1, review_followup_v1, med_cleanup_bundle_v1, hubs_line_population_v1, cross_command_consistency_v1, api_check_and_patterns_accuracy_v1. Some may only mention the folder in comments.
State 2026-12-07 after a45817fc, which wins over the two lists above: 16 of the 38 files use inline fixtures (6 in a47cb0e7, 10 in a45817fc). 22 are left: verification_and_metrics_completeness_v1 and every file after it in the list above.
Correction to the message of 85dc40eb: hygiene_and_crash_fixes_v1 did not build any fixture before a45817fc; it used the clones on purpose. The statement is right for cross_command_consistency_v3 and quality_metrics_and_schema_v1.
Weak tests in a45817fc, by the worker's own report: four semantic tests of hygiene_and_crash_fixes_v1 and agg12_6 (SARIF) still pass when their fixture is hidden, so they prove little.
2026-12-07: the ten files of a45817fc were read in full by a worker who did not write them (by its report). Most tests were found sound; the boxes list the weak ones. It built no old binary, so its verdict that a test passes with the bug present comes from reading.
2026-12-07: e0a5084b closes the bugbot git-hooks box: test-only git() helpers with -c core.hooksPath=/dev/null and asserted exit status in check.rs, baseline.rs, changes.rs. Evidence (clean copies, global pre-commit hook that exits 1): HEAD 573 passed / 13 failed (12 with "invalid object name 'HEAD'" or "Failed to list uncommitted changes", 1 with "error should be BugbotExitError"; the commit message wrongly says all 13), fixed 586 passed. test_critical_exit_code_3 lost a no-op second commit; its AWS-docs keys are now built at run time. Load not reproduced. Follow-up worth doing: the helper message shows stderr only.
2026-12-07 correction to the note above: of the 13 HEAD failures, 11 show "invalid object name 'HEAD'" or "Failed to list uncommitted changes", 1 shows "Failed to list base-ref changes", 1 shows "error should be BugbotExitError". The old access key literal equals the concatenation of the rebuilt pieces (exact-match search on the HEAD copy), so the rebuilt fixture is unchanged. The failing-hook runs covered the code before the ubs:ignore and fixture edits; only the worker ran the final code (586 passed, no failing hook). UBS result of e0a5084b not read: the hook output was empty, the commit went through. Inferred, not checked: the remaining bugbot git calls (first_run.rs, l2/engines/tldr_differential.rs) are production code. The key rebuild was chosen by the owner's fixture rule; a verified ubs:ignore would also have passed UBS.
- 2026-12-07: moved back to todo: no worker is on it now; open boxes stay as listed.

## Unexplained failure 2026-12-06

med_cleanup_bundle_v1::m14_smells_notes_deep_only_analyzers fails on main (the --deep notice is missing from stderr). No baseline run shows when it started.

## Approval log

- 2026-12-07T00:27:00+0100 — column → dev by main-agent@tldr-code. worker rewriting the tests
- 2026-12-07T18:50:24+0100 — column → todo by main-agent@tldr-code.
