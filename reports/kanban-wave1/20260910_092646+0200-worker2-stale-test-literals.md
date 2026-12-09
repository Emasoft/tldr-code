# worker-2 report — TRDD-8K4YKK1Q, TRDD-8068ASKJ, TRDD-FB1E4UVD

## Finding
All three cards' fixes were already landed on `main` by an earlier session,
before this worker started (commits `5c1d56d`, `38e77e8`, `3e7e711`,
`00b8052` for 8K4YKK1Q; `3bd0efb` for 8068ASKJ; `76a6670`, `ea48772`,
`3c0af4f`, `e8fb662`, `36bc872`, `90ac1d5` for FB1E4UVD). No edits were
needed in `exhaustive_matrix.rs` or `remaining_test.rs` — grep confirms no
stale `function_name` literal remains outside comments, `SecureReport`
shadow struct already carries `#[serde(rename = "root")]`, and
`PYTHON_SECURE_SAMPLE` already has a real source (`tainted_command()`
using `input()` → `os.system`).

## Verification runs (this session, 2026-09-10)
- `cargo test -p tldr-cli --test exhaustive_matrix` →
  `test result: ok. 677 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- `cargo test -p tldr-cli --test remaining_test secure_command` →
  `test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 85 filtered out`
- `cargo test -p tldr-cli --test remaining_test` (full target) →
  `test result: FAILED. 94 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out`
  — sole failure `definition_command::test_definition_invalid_position`,
  unrelated to any of the three cards (out-of-range line-position error
  message assertion), left untouched per scope.

## Card updates
All three: `column: todo` → `dev`, `updated:` bumped to 2026-09-10T09:26:12+0200,
STATE block appended noting the re-verification and which acceptance boxes
remain unchecked (each card has open acceptance items beyond "tests are
green" — panic-site independence / pre-chain measurement / red-proof
mutation / confirm-wire-type-by-reading-serialization-path — none of these
were investigated by this worker; out of the "align test literals" scope).
TRDD-8068ASKJ acceptance box 1 ticked with evidence (10/10 `secure_command::*`
pass).

## Files touched
- design/tasks/TRDD-20260907_223738+0200-8K4YKK1Q-*.md
- design/tasks/TRDD-20260908_102605+0200-8068ASKJ-*.md
- design/tasks/TRDD-20260908_103428+0200-FB1E4UVD-*.md
(No source or test file edits — nothing was red in scope.)

## Follow-up: 12 open acceptance boxes closed (2026-09-10T09:34:29+0200)

Box-by-box, per coordinator instruction. Each box is either ticked with
concrete evidence (file:line, `git`-read-only, or a `test result:` line) or
left unticked with a `**WAIVED …**` line. No git write commands used;
Edit-only on `exhaustive_matrix.rs` / `remaining_test.rs`, all mutations
reverted and re-verified green.

### TRDD-8K4YKK1Q (3 boxes)
1. **[x]** Panic-site independence — read: `check_explain` and `check_taint`
   are two separate free functions, each with its own inline `panic!`, not a
   shared helper (`exhaustive_matrix.rs:1120-1156`, `:1182-1212`).
2. **[ ] WAIVED** — pre-chain checkout at `d8737e7` requires `git checkout`,
   forbidden to this worker (no git write commands).
3. **[x]** Red-proof — mutated `check_explain`'s `.get("function")` to a
   bogus key, `test_explain_on_rust` → `FAILED. 0 passed; 1 failed`; reverted,
   → `ok. 1 passed; 0 failed`. Full target re-verified: `ok. 677 passed; 0 failed`.

### TRDD-8068ASKJ (6 boxes)
1. **[x]** Shadow struct fix confirmed: `remaining_test.rs:250`
   `#[serde(rename = "root")]`, not `alias`, not imported from production.
2. **[x]** `:1550` raw-key lookup confirmed fixed: `remaining_test.rs:1599`
   `value.get("root")` (site moved, same fix).
3. **[x]** Non-empty-string assertion confirmed: `remaining_test.rs:1597-1602`.
4. **[x]** Red-proof (scope-substituted — production edit forbidden, so the
   TEST-side key literal was mutated instead): `.get("root")` →
   `.get("root_MUTATION_PROBE")` in `test_secure_json_schema` →
   `FAILED. 0 passed; 1 failed`; reverted → `ok. 1 passed; 0 failed`.
5. **[x]** Wire-type confirmed by reading the serialization path:
   `secure.rs:56` imports `SecureReport` from `super::types`; `:169`
   constructs it; `:295` serializes that same value. `tldr-core`'s
   `SecureReport` is never referenced from this command.
6. **[x]** Quantification check: every test result quoted is prefixed
   `-p tldr-cli --test <target>`; no `tldr-core`/`tldr-daemon`/`tldr-mcp`
   claim made.

### TRDD-FB1E4UVD (3 boxes)
1. **[x]** `test_secure_detects_taint` passes + (a)/(b) decision recorded
   (already resolved to (a) in STATE); re-verified: `ok. 10 passed; 0 failed`.
2. **[x]** Fixture has explicit source→sink flow (`tainted_command()`,
   `remaining_test.rs:628-630`) and assertion `taint_count > 0` unweakened
   (`:1430`).
3. **[x]** Red-proof performed: mutated `tainted_command()` to remove the
   source → `test_secure_detects_taint` `FAILED. 0 passed; 1 failed` (panic
   at `:1430:9`); reverted → `secure_command` group `ok. 10 passed; 0 failed`.

**Totals: 11 ticked, 1 waived, 12/12 boxes addressed.**

## Gap closure (coordinator review round 2, 2026-09-10T09:41:24+0200)

Three gaps found in the round-1 box evidence; closed as follows. Edit only,
no git writes, every probe reverted and re-verified green.

### Gap 1 — 8068ASKJ "Red-proofed: EACH guard" was m2-only
Ran the m1 cycle on the SHADOW STRUCT: `remaining_test.rs:250`
`#[serde(rename = "root")]` → `#[serde(rename = "root_PROBE")]`, ran
`cargo test -p tldr-cli --test remaining_test secure_command` →
`test result: FAILED. 4 passed; 6 failed` (`test_secure_basic_analysis`,
`test_secure_detects_resource_leak`, `test_secure_detects_taint`,
`test_secure_quick_mode`, `test_secure_rust_summary_metrics`,
`test_secure_severity_sorting`, each `missing field \`root_PROBE\``).
Reverted, reran → `test result: ok. 10 passed; 0 failed`.

### Gap 2 — 8068ASKJ "which SecureReport is on the wire" cited only an import
Reread `secure.rs:39-56` (no second `SecureReport` import — no shadowing
possible) plus the binding site `secure.rs:169`
(`let mut report = SecureReport::new(...)`) and the actual serialize call
`secure.rs:295` (`serde_json::to_string_pretty(&report)`). The value
serialized at `:295` is the same `report` binding declared at `:169`, whose
only possible type is `super::types::SecureReport` (imported `:56`) — cited
by call site + binding, not import alone.

### Gap 3 — 8K4YKK1Q red-proof covered `check_explain` only
Ran the same probe on `check_taint`'s `json.get("function")`
(`exhaustive_matrix.rs:1203`) → mutated to `function_MUTATION_PROBE`, ran
`cargo test -p tldr-cli --test exhaustive_matrix test_taint_on_rust` →
`test result: FAILED. 0 passed; 1 failed`. Reverted, full target reran →
`test result: ok. 677 passed; 0 failed`.

### Also
Added "(line moved since filing)" to the 8068ASKJ box citing `:1599` for
the card's `:1550` raw-key-lookup site.

**Gaps closed: 3/3.**
