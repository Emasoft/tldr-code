# taint-test-discriminate — is `ruby_io_popen_with_user_input_via_compute_taint` caused by the 7 uncommitted files?

Test: `ruby_io_popen_with_user_input_via_compute_taint` in `crates/tldr-core/tests/rr_module_function_integ_test.rs:62`
Panic message (identical in every run, current tree and HEAD worktree):
```
thread 'ruby_io_popen_with_user_input_via_compute_taint' (...) panicked at crates/tldr-core/tests/rr_module_function_integ_test.rs:62:5:
[ast_only] expected at least one UserInput source; got sources=[]
```

## STEP 0 — disk check

```
$ df -h ~
Filesystem      Size  Used Avail Use% Mounted on
/dev/disk3s1s1  1.9T  1.8T   47G  98% /
```
47 GB free ≥ 25 GB → proceeded.

## STEP 1 — current tree (7 uncommitted files present)

Command (run 3×):
```
cargo test --manifest-path ~/Code/tldr-code/Cargo.toml -p tldr-core --test rr_module_function_integ_test ruby_io_popen_with_user_input_via_compute_taint
```

| run | exit code | result |
|---|---|---|
| 1 | 101 | FAIL |
| 2 | 101 | FAIL |
| 3 | 101 | FAIL |

Full-binary run (same command without the test-name filter):
```
$ cargo test --manifest-path ~/Code/tldr-code/Cargo.toml -p tldr-core --test rr_module_function_integ_test
test result: FAILED. 20 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
```
exit=101

Raw output captured to:
- `reports_dev/verify-review-fixes/current-run1.txt`
- `reports_dev/verify-review-fixes/current-run2.txt`
- `reports_dev/verify-review-fixes/current-run3.txt`
- `reports_dev/verify-review-fixes/current-full.txt`
- `reports_dev/verify-review-fixes/current-summary.txt`

## STEP 2 — HEAD baseline (no changes applied)

Detached worktree created and left in place (not removed, as instructed):
```
WT=/private/tmp/claude-501/-Users-USER-Code-tldr-code/4e847799-d52d-4932-8fc6-f22a8391e3b1/scratchpad/head-verify

$ git -C ~/Code/tldr-code worktree add --detach "$WT" HEAD
Preparing worktree (detached HEAD 02d3c4c)
HEAD is now at 02d3c4c docs(TRDD-SFY0AS3N): capture the bugbot ls-files --full-name diagnosis

$ git -C "$WT" status --short
(empty — clean)
```

Test commands (target dir shared: `CARGO_TARGET_DIR=~/Code/tldr-code/target`):
```
CARGO_TARGET_DIR=~/Code/tldr-code/target cargo test --manifest-path "$WT/Cargo.toml" -p tldr-core --test rr_module_function_integ_test ruby_io_popen_with_user_input_via_compute_taint
```

| run | exit code | result |
|---|---|---|
| 1 | 101 | FAIL |
| 2 | 101 | FAIL |
| 3 | 101 | FAIL |

Full-binary run at HEAD:
```
$ CARGO_TARGET_DIR=.../target cargo test --manifest-path "$WT/Cargo.toml" -p tldr-core --test rr_module_function_integ_test
test result: FAILED. 20 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
```
exit=101 — identical pass/fail counts and identical panic message/line to the current tree.

Raw output captured to:
- `reports_dev/verify-review-fixes/head-run1.txt`
- `reports_dev/verify-review-fixes/head-run2.txt`
- `reports_dev/verify-review-fixes/head-run3.txt`
- `reports_dev/verify-review-fixes/head-full.txt`
- `reports_dev/verify-review-fixes/worktree-add.txt`
- `reports_dev/verify-review-fixes/worktree-status.txt` (empty — proves worktree was clean)
- `reports_dev/verify-review-fixes/current-summary.txt` (all exit codes, both trees)

## VERDICT: PRE-EXISTING

The test fails identically (same panic message, same line, 3/3 runs, same 20-passed/1-failed
binary totals) both in the current working tree (with the 7 uncommitted files) and in a clean
detached worktree checked out at HEAD (`02d3c4c`) with no modifications applied. The 7
uncommitted files in `~/Code/tldr-code` were NOT touched, staged, committed,
stashed, reset, or checked out at any point. The `head-verify` worktree at
`/private/tmp/claude-501/-Users-USER-Code-tldr-code/4e847799-d52d-4932-8fc6-f22a8391e3b1/scratchpad/head-verify`
was left in place per instructions and was not removed.
