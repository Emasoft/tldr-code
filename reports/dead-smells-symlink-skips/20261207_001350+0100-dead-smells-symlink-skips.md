# TRDD-KYHQ5IIX - symlink out of the folder in `tldr dead` and `tldr smells --deep`

(Rewritten after the coordinator review decision: the refusal in the default `tldr dead` was taken out.)

## Verified first (tree from `git archive HEAD`, own target dir)
- Default `tldr dead`: NOT a silent drop. The refcount collector parses with `parse_file` (no base-folder check) and analyses the file behind the link. It reports `files_skipped: 0`. Unchanged now; pinned by a test.
- `tldr dead --call-graph`: already refuses and names the file (control test passes on HEAD, unchanged).
- `tldr smells --deep`: the dead-code pass (`collect_module_infos_for_dead`) dropped a file that `extract_file` refused (symlink out, or unparseable) with no entry. This was the real silent drop.

## Changes (final)
- crates/tldr-core/src/quality/dead_code.rs: `collect_module_infos_for_dead` returns the extraction failures; `analyze_dead_code` fills new additive `DeadCodeReport.files_skipped` / `warnings` (omitted when zero/empty) via `skipped_file_warnings("dead", ..)`. Rustdocs updated.
- crates/tldr-core/src/quality/smells.rs: `collect_dead_code_smells` lifts them as `dead: skipped <path>: ...` (and `dead: nothing was analyzed: ...`).
- crates/tldr-cli/src/commands/dead.rs: ONLY the lossy read of the framework-directive tag in both call-graph branches (the `"use server"` / `"use client"` line was read with strict `read_to_string`, so one invalid byte silently dropped the tag and the action showed as dead). The `escapes_base` refusal, its two uses and the empty-parent workaround were removed per the review decision; `git diff` of this file is now just that read (8 insertions, 2 deletions).
- Other `extract_file` errors in `tldr dead`: the call-graph collector reports all of them; the refcount collector reports parse and `extract_from_tree` failures (earlier cards). Nothing else found dropped.

## Tests (crates/tldr-cli/tests/skipped_files_v1.rs, 26)
- `dead_default_path_analyses_a_symlink_that_resolves_outside_the_project` (pins today: files_skipped 0, no warnings, 3 functions incl. outside_fn).
- `dead_call_graph_path_keeps_refusing_and_naming_the_symlink` (control).
- `smells_deep_names_a_symlink_the_dead_pass_could_not_analyze`; once-per-prefix test now includes `dead: skipped `; clean smells test forbids a `dead: ` warning.
- `dead_call_graph_path_keeps_the_directive_tag_of_a_file_with_a_stray_invalid_byte`.
- Removed with the refusal: the default-path refusal test, the folder-only-symlink test, the passed-directly (absolute/relative) test.
- Earlier red proofs (HEAD tree + test file) showed the smells, once-per-prefix and directive tests failing on HEAD; they were not re-run against HEAD after the refusal tests were removed (the pinned test passes on HEAD by design).
- Final run in the shared tree: skipped_files_v1 26 passed, todo_warnings_v1 5 passed, inheritance_and_dead_cleanup_v1_test 1 passed; `rustfmt --check` ok on the four files. (One first run failed: the pinned test expected the keys absent, the CLI prints `files_skipped: 0` and `warnings: []`; the test was corrected.)
- FINAL red proof (fresh mktemp tree from `git archive HEAD` + the final test file only): rc=101, 23 passed, 3 FAILED = `smells_deep_names_a_symlink_the_dead_pass_could_not_analyze`, `smells_deep_lists_an_unreadable_file_once_per_pass_with_its_own_reason`, `dead_call_graph_path_keeps_the_directive_tag_of_a_file_with_a_stray_invalid_byte`. HEAD + my four files (own tree, nothing from other workers): 26 passed. The pinned default-path test and the call-graph control pass on both, by design (they pin unchanged behaviour).
- The decision to drop the default-path refusal came from the coordinator message "Review decision on TRDD-KYHQ5IIX: take the new refusal out of `tldr dead`" (the default path never dropped the file; refusing it, even a named file, is a behaviour change nobody asked for); it is in my task thread, not in this repository.

## Not covered / limits
- Daemon `dead` route and `tldr-mcp` use `dead_code_analysis` on the call-graph IR, not the changed collector.
- The identifier-count walk (`build_refcounts`) has no base-folder check (a symlink out still contributes names); documented in its rustdoc, not changed.
- A broken file in `smells --deep` is now listed four times (base scan, cohesion, complexity, dead), one entry each.
- Tool use, stated exactly: `tldr`, `fastedit`, `cargo`, `rustfmt`; also `git status`/`log`/`show`/`archive`/`diff --stat`, `tar`, `cp`, `rm`, `ls`, `date`, `cmp`, `echo`, `cut`/`tail`/`head` after commands, and `python3` as a sleep earlier.

## /private/tmp mistake (for the user)
One earlier command ran `git archive HEAD | tar -x -C /private/tmp` with an empty target variable and extracted the repository into `/private/tmp`. I then removed these top-level names there: folders `.github`, `crates`, `design`, `docs`, `scripts`, `skills`, `thoughts`, `vendor`; files `.gitattributes`, `.gitignore`, `AGENTS.md`, `CHANGELOG.md`, `CLAUDE.md`, `Cargo.lock`, `Cargo.toml`, `LICENSE`, `Makefile`, `README.md`, `clippy.toml`, `dist-workspace.toml`. They matched the repository listing and all carried the same minute stamp, but I did not diff them against the archive, so "nothing else was removed" is not proven; if another worker kept files under those names at the top of `/private/tmp`, they are gone. Rule from now on: `mktemp -d` first, check it is non-empty before any `tar` or `cp`.

## Docs to apply
CHANGELOG (under ## Unreleased), 3 bullets:
- `tldr smells --deep`: the dead-code pass no longer drops, without a warning, a file that fails extraction (including a symlink resolving outside the folder): `dead: skipped <path>: ...`, and `dead: nothing was analyzed: ...` when all failed. A broken file is now listed four times, once each by the base scan and the cohesion, complexity and dead-code passes. The quality dead-code report gains additive `files_skipped` and `warnings`.
- `tldr dead --call-graph`: one invalid byte no longer drops the `"use server"` / `"use client"` tag (its action was reported dead); read lossily.
- Unchanged: default `tldr dead` still analyses a symlink out of the folder and reports no skip.
