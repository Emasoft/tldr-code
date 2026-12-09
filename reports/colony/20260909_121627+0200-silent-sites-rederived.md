# Silent `read_to_string` sites — re-derived on current HEAD

Repo: `~/Code/tldr-code`. Read-only survey; nothing under `crates/` edited.

## 1. Method

- Script: `scripts_dev/read_site_survey.py` (implements the 6-step METHOD from
  `reports/encoding-survey/20260906_044251+0200-CORRECTED-production-only.md`, applied literally
  — including the step-6 priority order PROPAGATED (`?`) before catch-all SILENT, which classifies
  `read_to_string(...).ok()?` as PROPAGATED, not SILENT, since `.ok()` discarding the `Err` doesn't
  change that a `?` token is present).
- Command: `uv run read_site_survey.py ~/Code/tldr-code` (venv at
  `scripts_dev/.venv`, Python 3.12).
- HEAD: `3ecb2af`.
- Raw hits (`find crates -name '*.rs' -type f | xargs grep -n 'read_to_string'`, `/target/`
  excluded): **221**.

| Exclusion reason | Count |
|---|---|
| (a) path contains `/tests/`, `/benches/`, `/examples/` | 16 |
| (b) file declared `#[cfg(test)] mod <name>;` in its parent mod.rs/lib.rs | 7 |
| (c) site inside an inline `#[cfg(test)] mod { ... }` block (brace-depth on lexically-cleaned text) | 27 |
| non-call (`use` line, doc-comment, string-literal pattern-table entry, `fn read_to_string_tolerant` definition) | 17 |
| **Total excluded** | **67** |

Check: 221 − 67 = **154 production sites**.

Two mechanical bugs were found and fixed while building the script (both against a straight
character-counting implementation of step 6's brace-depth instruction):

1. **cfg(test) range detection must ignore braces inside strings/comments.** A naive per-character
   `{`/`}` count over the raw file text mis-closed the `#[cfg(test)] mod tests { ... }` block in
   `bugbot/first_run.rs` early (net +3 unmatched `{` inside string/char literals in that block),
   which put two real `.unwrap()` test-only sites outside the detected range and produced a false
   PANIC(2) result. Fixed by counting depth on a lexically-cleaned copy of the file (line comments,
   block comments — nested — string/byte/raw-string literals, and char/byte-char literals blanked
   to spaces, newlines preserved).
2. **The non-call filter's pattern-table check was too narrow.** The original regex only matched
   the two exact literal strings quoted in the 2026-09-06 report
   (`("", "fs::read_to_string")`, `("read_to_string", "use std::io::Read;")`); current HEAD also has
   `("", "std::fs::read_to_string")` in `crates/tldr-core/src/security/taint.rs` (two occurrences),
   which is a string literal in an `AstSourcePattern`/`AstSinkPattern` table, not a call. Generalized
   to: if the lexically-cleaned line no longer contains `read_to_string` (i.e. the token was inside
   a string/comment on that line), it's a non-call.

## 2. Bucket counts

| Bucket | Count |
|---|---|
| WARNED | 1 |
| SILENT | 56 |
| PANIC | 0 |
| PROPAGATED | 97 |
| **Total** | **154** |

(154 production sites, all in exactly one bucket — matches the exclusion-check total above.)

## 3. Current SILENT sites (56)

`file:line | statement (first line) | verdict from unit-3 or NEW`

```
crates/tldr-cli/src/commands/archived/diff_impact.rs:407 | if let Ok(source) = std::fs::read_to_string(test_file) { | warn
crates/tldr-cli/src/commands/bugbot/check.rs:183 | if let Ok(current) = std::fs::read_to_string(file) { | warn
crates/tldr-cli/src/commands/bugbot/check.rs:222 | if let Ok(current) = std::fs::read_to_string(file) { | warn
crates/tldr-cli/src/commands/bugbot/first_run.rs:100 | match std::fs::read_to_string(&path) { | silent
crates/tldr-cli/src/commands/bugbot/first_run.rs:381 | if let Ok(contents) = std::fs::read_to_string(file) { | warn
crates/tldr-cli/src/commands/contracts/invariants.rs:323 | let source = match std::fs::read_to_string(path) { | warn
crates/tldr-cli/src/commands/contracts/specs.rs:160 | if let Ok(source) = std::fs::read_to_string(test_path) { | warn
crates/tldr-cli/src/commands/daemon/daemon_registry.rs:99 | let mut registry = match std::fs::read_to_string(&path) { | silent
crates/tldr-cli/src/commands/daemon/daemon_registry.rs:222 | let migrated = match std::fs::read_to_string(&active_path) { | silent
crates/tldr-cli/src/commands/daemon/pid.rs:244 | if file.read_to_string(&mut content).is_err() { | silent
crates/tldr-cli/src/commands/daemon/start.rs:199 | let pid = std::fs::read_to_string(&pid_path) | silent
crates/tldr-cli/src/commands/daemon/warm.rs:317 | if let Ok(content) = fs::read_to_string(&ignore_path) { | silent
crates/tldr-cli/src/commands/daemon/warm.rs:460 | if let Ok(content) = fs::read_to_string(path) { | silent
crates/tldr-cli/src/commands/dead.rs:285 | if let Ok(source) = std::fs::read_to_string(path) { | silent
crates/tldr-cli/src/commands/dead.rs:337 | if let Ok(source) = std::fs::read_to_string(file_path) { | silent
crates/tldr-cli/src/commands/remaining/definition.rs:3768 | let Ok(source) = fs::read_to_string(path) else { | warn
crates/tldr-cli/src/commands/remaining/secure.rs:461 | match read_to_string_tolerant(file) { | NEW
crates/tldr-cli/src/commands/remaining/secure.rs:517 | let source = match read_to_string_tolerant(file) { | silent
crates/tldr-cli/src/commands/remaining/vuln.rs:194 | match tldr_core::fs::read_to_string_tolerant(file_path) { | warn
crates/tldr-cli/src/commands/slice.rs:488 | std::fs::read_to_string(path) | silent
crates/tldr-core/src/analysis/change_impact.rs:531 | if let Ok(content) = std::fs::read_to_string(file) { | warn
crates/tldr-core/src/analysis/dead.rs:976 | if let Ok(content) = std::fs::read_to_string(path) { | warn
crates/tldr-core/src/analysis/dead.rs:1039 | if let Ok(content) = std::fs::read_to_string(path) { | warn
crates/tldr-core/src/analysis/impact.rs:762 | let source = match std::fs::read_to_string(file) { | silent
crates/tldr-core/src/analysis/references.rs:662 | let content = match std::fs::read_to_string(entry.path()) { | warn
crates/tldr-core/src/bin/callgraph_resolution_stats.rs:150 | if let Ok(source) = fs::read_to_string(root.join(&file_ir.path)) { | silent
crates/tldr-core/src/callgraph/builder_v2.rs:111 | let failure = match crate::fs::read_to_string_tolerant(&scanned.path) { | NEW
crates/tldr-core/src/callgraph/builder_v2.rs:933 | if let Ok(source) = fs::read_to_string(root.join(&file_ir.path)) { | warn
crates/tldr-core/src/callgraph/import_resolver.rs:646 | let content = match std::fs::read_to_string(module_file) { | silent
crates/tldr-core/src/callgraph/import_resolver.rs:885 | let content = match std::fs::read_to_string(init_file) { | warn
crates/tldr-core/src/callgraph/import_resolver.rs:1015 | let content = match std::fs::read_to_string(file) { | warn
crates/tldr-core/src/callgraph/type_resolver.rs:1466 | match std::fs::read_to_string(path) { | propagate
crates/tldr-core/src/diagnostics/runner.rs:391 | let _ = out.read_to_string(&mut stdout); | warn
crates/tldr-core/src/diagnostics/runner.rs:394 | let _ = err.read_to_string(&mut stderr); | warn
crates/tldr-core/src/fix/check.rs:169 | let source = match std::fs::read_to_string(config.file) { | NEW
crates/tldr-core/src/inheritance/mod.rs:149 | let source = match std::fs::read_to_string(file_path) { | warn
crates/tldr-core/src/patterns/mod.rs:127 | let content = match std::fs::read_to_string(file_path) { | silent
crates/tldr-core/src/quality/debt.rs:2474 | let source = match std::fs::read_to_string(filepath) { | warn
crates/tldr-core/src/quality/hotspots.rs:745 | std::fs::read_to_string(&full_path) | warn
crates/tldr-core/src/quality/smells.rs:623 | let source = std::fs::read_to_string(path).unwrap_or_default(); | warn
crates/tldr-core/src/search/bm25.rs:316 | if let Ok(content) = fs::read_to_string(path) { | warn
crates/tldr-core/src/semantic/chunker.rs:214 | let content = match std::fs::read_to_string(path) { | silent
crates/tldr-core/src/semantic/enrichment.rs:90 | if let Ok(source) = std::fs::read_to_string(path) { | silent
crates/tldr-core/src/surface/javascript.rs:362 | let Ok(source) = std::fs::read_to_string(file_path) else { | warn
crates/tldr-core/src/surface/javascript.rs:456 | let Ok(source) = std::fs::read_to_string(file_path) else { | warn
crates/tldr-core/src/surface/python.rs:476 | let source = match std::fs::read_to_string(file_path) { | warn
crates/tldr-core/src/surface/resolve.rs:807 | let Ok(content) = std::fs::read_to_string(pkg_json_path) else { | silent
crates/tldr-core/src/surface/resolve.rs:919 | if let Ok(content) = std::fs::read_to_string(package_json_path) { | silent
crates/tldr-core/src/surface/ruby.rs:93 | let Ok(source) = std::fs::read_to_string(&file_path) else { | warn
crates/tldr-core/src/surface/rust_lang.rs:507 | let Ok(source) = std::fs::read_to_string(root_file) else { | warn
crates/tldr-core/src/surface/swift.rs:104 | let Ok(manifest) = std::fs::read_to_string(&manifest_path) else { | warn
crates/tldr-core/src/surface/typescript.rs:409 | let Ok(source) = std::fs::read_to_string(file_path) else { | warn
crates/tldr-core/src/types.rs:790 | match std::fs::read_to_string(&p) { | warn
crates/tldr-core/src/types.rs:997 | match std::fs::read_to_string(&p) { | warn
crates/tldr-core/src/wrappers/todo.rs:307 | if let Ok(source) = fs::read_to_string(target) { | warn
crates/tldr-core/src/wrappers/todo.rs:324 | if let Ok(source) = fs::read_to_string(&file_path) { | warn
```

Matched 53 of 56 by `(path, statement-first-line)` against
`reports/colony/silent-sites-decisions.md` (via the 2026-09-06 report's own SILENT list, which
carries the statement text the decisions file's `path:line` keys refer to). 3 are NEW — no
2026-09-06 site shares their path + statement text.

## 4. Diff vs the 2026-09-06 list

**Survey sites no longer SILENT** (same file, same statement text, different bucket now):

| Site (old) | Now | Why |
|---|---|---|
| `crates/tldr-cli/src/commands/contracts/specs.rs` — `let source = match std::fs::read_to_string(file_path) {` | **WARNED** | The `Err` arm now calls `eprintln!("Warning: Failed to read {}: {}", ...)` before `continue` (comment cites `TRDD-O66FM8TN`) — this was unit-3's own recommended fix, since implemented. |
| `crates/tldr-core/src/ast/function_finder.rs` — `std::fs::read_to_string(source_or_path).ok()?` | **PROPAGATED** | Unchanged code; reclassified under the method's own literal step-6 priority (a `?` token present ⇒ PROPAGATED beats the catch-all SILENT bucket, regardless of `.ok()` having already discarded the `Err`). The 2026-09-06 report bucketed this one site SILENT as an apparent one-off judgment call, not derivable from the priority order as written. |
| `crates/tldr-core/src/surface/lua.rs` — `let source = match read_to_string_tolerant(file_path).map_err(|e| {` | **PROPAGATED** | Unchanged code; the statement's `})? {` a few lines down (inside the 60-line window) is a genuine `?` that bubbles the underlying IO error up through `TldrError::parse_error` — a real propagation, not a swallow. |
| `crates/tldr-core/src/surface/luau.rs` — `let source = match read_to_string_tolerant(file_path).map_err(|e| {` | **PROPAGATED** | Same shape/reason as `lua.rs` above. |

**NEW SILENT sites** (no 2026-09-06 counterpart by path + statement text):

| Site | Statement | Why SILENT |
|---|---|---|
| `crates/tldr-cli/src/commands/remaining/secure.rs:461` | `match read_to_string_tolerant(file) {` | Catch-all — no `?`, no `.unwrap()/.expect(`, no `eprintln!`/`warn!` in the match arms. |
| `crates/tldr-core/src/fix/check.rs:169` | `let source = match std::fs::read_to_string(config.file) {` | Same shape. |
| `crates/tldr-core/src/callgraph/builder_v2.rs:111` | `let failure = match crate::fs::read_to_string_tolerant(&scanned.path) {` | Same shape. |

Also note (found while cross-checking, not itself a diff row): 21 sites match the literal shape
`read_to_string(...).ok()?;` at HEAD (only 1 — `function_finder.rs:985` — was in the 2026-09-06
list). Per this method's step-6 priority as written, all 21 are bucketed **PROPAGATED** (see
method note above), so they do not appear in section 3's SILENT list; flagging their existence
here since a stricter, non-literal reading of "silently swallows the read error" would treat
`.ok()?` as silent regardless of the `?` token (the original error carries no message either way).

## 5. Ambiguities not resolved mechanically

- **`.ok()?` bucket assignment is genuinely ambiguous.** Step 6's text lists `?` as a PROPAGATED
  trigger and `.ok()` as a SILENT trigger, with PROPAGATED checked first — but doesn't address the
  compound `.ok()?` idiom, where the `Err` is discarded by `.ok()` *before* the `?` operator ever
  runs (so the "propagation" is of a `None`, not of the original read error). Applying the priority
  order literally classifies these 21 sites PROPAGATED; a semantically-motivated reading would call
  them SILENT (or a fourth bucket of their own). This survey followed the literal priority order per
  the task's instruction to use the method exactly; a human should confirm which reading is intended
  before these 21 sites are used for any downstream count.
- **3 NEW SILENT sites have no unit-3 verdict** (section 3/4) — genuinely new code since
  2026-09-06, not previously reviewed; no verdict to carry forward.
- **excl_a 16 vs the 2026-09-06 report's 13** and **raw 221 vs 216** are attributed to code added
  to the tree since 2026-09-06 (new test files, new call sites) rather than to a method difference —
  not independently verified against the diff between the two HEADs (out of scope for this task).
