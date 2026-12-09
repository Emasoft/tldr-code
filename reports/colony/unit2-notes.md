# Unit 2 — wire skip-list into todo/bugbot reports (TRDD-BKALIK1B / TRDD-O66FM8TN)

## Files touched
- crates/tldr-cli/src/commands/remaining/todo.rs — `run_dead_analysis`: dropped the
  stderr `eprintln!` loop, now sets `report.files_skipped`/`report.warnings` on the
  `DeadCodeReport` before serializing (same fields, same hand-rolled `Serialize`,
  as tldr-core/src/types.rs:2521 — `files_skipped`, `warnings`).
- crates/tldr-cli/src/commands/bugbot/dead.rs — two call sites:
  - `compose_born_dead` (unscoped, currently unused by any production caller):
    dropped the stderr loop, appends `skipped_file_findings(&skipped)` to the
    returned `Vec<BugbotFinding>`.
  - `compose_born_dead_scoped` (the one `bugbot check` actually calls): tier-1 and
    tier-2 loops previously used `if let Ok((tree,..)) = parse_file(file)` and
    silently dropped `Err`. Now `match`es on the result and pushes
    `tldr_core::fs::skipped_file_warning(file, e)` into a new `skipped: Vec<String>`,
    which is likewise turned into findings via `skipped_file_findings`.
  - New private helper `skipped_file_findings(&[String]) -> Vec<BugbotFinding>`:
    `finding_type: "skipped-file"`, `severity: "low"`, `message` = the full
    `Skipped <path>: <reason>` string. This rides the existing `findings` vec all
    the way into `BugbotCheckReport.findings` in check.rs with zero changes needed
    there — no new report-level field, no signature change on the public
    `compose_born_dead*` functions.

## New test file
- crates/tldr-cli/tests/skipped_files_todo_bugbot_test.rs — 2 tests:
  1. `todo_dead_detail_reports_every_unreadable_file_by_name_in_warnings` — runs
     `tldr todo <fixture> --detail dead -f json -l python` against
     `design/reproducers/TRDD-BKALIK1B/` (3 readable + 5 undecodable .py files),
     asserts `sub_results.dead_code.files_skipped == 5` and `warnings` names each
     of the 5 unreadable files (and none of the 3 readable ones). Control:
     `functions_analyzed > 0` asserted first.
  2. `bugbot_check_reports_a_scoped_unreadable_file_as_a_skipped_file_finding` —
     builds a throwaway git repo, commits `lib.rs` (main/helper), then
     uncommitted: adds `unused_func` to lib.rs (real born-dead target = control)
     and drops an untracked `weird.rs` containing the raw UTF-16BE bytes of the
     `u16be.py` fixture (proven-undecodable elsewhere in this repo). Runs
     `tldr --lang rust --format json bugbot check <repo> --no-fail --no-tools`.
     Asserts a `born-dead` finding for `unused_func` (control, checked first),
     then a `skipped-file` finding naming `weird.rs`, severity `low`.

## Standard-by-standard status
1. Single wire field, no hedge — done (`files_skipped`/`warnings` exact keys;
   `finding_type`/`severity`/`message` exact keys).
2. Non-vacuous control — done in both tests, asserted BEFORE the skip assertions
   (`functions_analyzed > 0` for todo; a real `born-dead` finding for bugbot).
3. Warning names the skipped file — done, `.contains(name)` checks per file.
4. Red-proof — done for every assertion group, independently, by breaking only
   the production line each group guards (via the Edit tool, never sed/scripts),
   confirming a real failure, then reverting. Exact messages observed:
   - todo control (`report.total_functions = 0`): panic at line 70,
     `"control failed: expected >0 functions analyzed ... functions_analyzed:0"`.
   - todo files_skipped (dropped the `files_skipped` assignment): panic at line 77,
     `assertion left == right failed ... left: Some(0) right: Some(5)`.
   - todo warnings (`report.warnings = Vec::new()`): panic at line 91,
     `"expected a warning naming bad.py, got: []"`.
   - bugbot control (`findings = Vec::new()` before extend): panicked further down
     the assertion chain (control block itself never printed its own message
     because the born-dead filter came up empty — the panic fired on the very
     first `assert!(!born_dead.is_empty() ...)` in that group).
   - bugbot skipped-file (dropped the `.extend(skipped_file_findings(...))` call):
     panic at line 215, `"expected a 'skipped-file' finding for weird.rs, got: ..."`.
   - bugbot severity (`severity: "medium"` in `skipped_file_findings`): panic at
     line 226, `assertion left == right failed ... left: "medium" right: "low"`.
   All six breaks reverted via the Edit tool afterward; `diff` against a
   pre-redproof backup confirmed byte-identical restoration of both source files.

## Verification
- `cargo build -p tldr-cli` — clean, zero warnings.
- `cargo test -p tldr-cli --test skipped_files_todo_bugbot_test` — 2/2 pass.
- `cargo test -p tldr-cli` (full suite, 1435+ tests across all integration
  binaries) — all green EXCEPT one PRE-EXISTING, UNRELATED failure:
  `cli_tests.rs::test_structure_json_output`. Verified this fails identically
  on `git stash` (i.e. on unmodified `main`, before any of this unit's changes) —
  not caused by this change, out of scope for this task.

## Not done / explicitly out of scope
- Did not touch `crates/tldr-cli/src/commands/bugbot/check.rs` or
  `crates/tldr-cli/src/commands/bugbot/types.rs` — the skip list rides the
  existing `findings`/`errors` machinery, so no report-struct change was needed
  there.
- `compose_born_dead` (the unscoped variant) has no production caller anywhere
  in the repo (verified via repo-wide grep) — fixed for consistency with the
  reference pattern and because it's a public fn, but it is currently dead code
  itself; not in scope to remove it.
