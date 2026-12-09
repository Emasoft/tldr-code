# Corrected production-only bucket counts — `read_to_string` error handling

Repo: `~/Code/tldr-code`. Read-only survey; no source edited.

## Why this correction was needed

The prior survey bucketed 176 sites (73 SILENT / 25 PANIC / 75 PROPAGATED / 3 WARNED) by
excluding only paths containing `/tests/`. That missed two other test-only shapes:

- a file included as a **separate module** via `#[cfg(test)] mod <name>;` in its parent
  `mod.rs`/`lib.rs` (e.g. `analysis/clones_integration_tests.rs`, declared test-only at
  `analysis/mod.rs:119`);
- a site sitting **inside an inline `#[cfg(test)] mod tests { ... }` block** within an
  otherwise-production file (brace-depth membership, not "line number > marker").

It also (discovered during this re-survey, not part of the original ask but necessary for an
honest count) undercounted three ways `grep`/`ugrep` false-positives an actual call site:
`ugrep --include=*.rs` matched 2 non-`.rs` files (`.md` docs containing embedded Rust
snippets) because ugrep's glob semantics differ from GNU grep's; a handful of hits are
`use` imports, doc-comments, or string literals inside taint/fix pattern tables (not calls);
and one hit is the `fn read_to_string_tolerant(...)` **definition** line, not a call.

## Corrected counts vs. old counts

| Bucket | OLD (wrong) count | CORRECTED production-only count | Delta |
|---|---|---|---|
| SILENT | 73 | **56** | −17 |
| PANIC | 25 | **0** | −25 |
| PROPAGATED | 75 | **94** | +19 |
| WARNED | 3 | **4** | +1 |
| **Total** | 176 | **154** | −22 |

Every one of the old survey's 25 "PANIC" sites was test-only (an inline `#[cfg(test)]` block
or a `#[cfg(test)] mod` file) — no production call site attaches `.unwrap()`/`.expect(...)` to
a `read_to_string` statement anywhere in the crates tree. Verified independently: a second
pass scanning the full multi-line statement (not just the grep-matched line) of all 154
production sites for `.unwrap()`/`.expect(` found zero matches.

## Raw sites and the exclusion breakdown

Raw `read_to_string`/`.read_to_string(` hits under `crates/` (via `find -name '*.rs' | xargs
grep`, not `ugrep --include`, to avoid the glob false-positives above): **216**.

| Exclusion reason | Count | Note |
|---|---|---|
| (a) path contains `/tests/`, or under `benches/`/`examples/` | 13 | task-specified reason 1 |
| (b) file declared `#[cfg(test)] mod <name>;` in its parent mod.rs/lib.rs | 7 | task-specified reason 2 — see list below |
| (c) site's own line falls inside an inline `#[cfg(test)] mod { ... }` block (brace-depth, not line-number heuristic) | 27 | task-specified reason 3 |
| non-call: `use` import / `//` or `///`/`//!` doc-comment mentioning `read_to_string` | 10 | grep false positive, not one of the 3 asked-for reasons, but a real call-site miscount |
| non-call: string literal inside a taint/fix pattern table (`("", "fs::read_to_string")`, `("read_to_string", "use std::io::Read;")`) | 4 | same as above |
| non-call: `fn read_to_string_tolerant(...)` definition line | 1 | same as above |
| **Total excluded** | **62** | 216 − 62 = **154 production sites** |

**Reason (b) — the 7 sites, all in `clones_integration_tests.rs` + 2 in `architecture_tests.rs`**
(both declared `#[cfg(test)] mod …;` in `analysis/mod.rs`):
```
analysis/architecture_tests.rs:267
analysis/architecture_tests.rs:405
analysis/clones_integration_tests.rs:99
analysis/clones_integration_tests.rs:196
analysis/clones_integration_tests.rs:244
analysis/clones_integration_tests.rs:465
analysis/clones_integration_tests.rs:466
```
(The task's own example cited 4 sites in `clones_integration_tests.rs`; the actual count in
that file is 5, plus 2 more in `architecture_tests.rs` sharing the same exclusion reason.)

## PANIC production survivors

**None.** Zero production sites reach a `.unwrap()`/`.expect(...)` on a `read_to_string`
statement.

## SILENT production survivors — all 56, `path:line` + handling

```
crates/tldr-core/src/types.rs:790            match std::fs::read_to_string(&p) {
crates/tldr-core/src/types.rs:997            match std::fs::read_to_string(&p) {   // _ => Language::JavaScript
crates/tldr-cli/src/commands/dead.rs:267     if let Ok(source) = std::fs::read_to_string(path) {
crates/tldr-cli/src/commands/dead.rs:316     if let Ok(source) = std::fs::read_to_string(file_path) {
crates/tldr-cli/src/commands/slice.rs:488    std::fs::read_to_string(path)   // .ok()? chain
crates/tldr-cli/src/commands/contracts/specs.rs:160        if let Ok(source) = std::fs::read_to_string(test_path) {
crates/tldr-cli/src/commands/contracts/specs.rs:223        let source = match std::fs::read_to_string(file_path) {
crates/tldr-cli/src/commands/contracts/invariants.rs:323   let source = match std::fs::read_to_string(path) {
crates/tldr-cli/src/commands/daemon/start.rs:199            let pid = std::fs::read_to_string(&pid_path)   // .ok() chain
crates/tldr-cli/src/commands/daemon/pid.rs:244              if file.read_to_string(&mut content).is_err() {
crates/tldr-cli/src/commands/daemon/daemon_registry.rs:99   let mut registry = match std::fs::read_to_string(&path) {
crates/tldr-cli/src/commands/daemon/daemon_registry.rs:222  let migrated = match std::fs::read_to_string(&active_path) {
crates/tldr-cli/src/commands/daemon/warm.rs:317             if let Ok(content) = fs::read_to_string(&ignore_path) {
crates/tldr-cli/src/commands/daemon/warm.rs:460             if let Ok(content) = fs::read_to_string(path) {
crates/tldr-cli/src/commands/remaining/secure.rs:513        let source = match read_to_string_tolerant(file) {
crates/tldr-cli/src/commands/remaining/vuln.rs:194          match tldr_core::fs::read_to_string_tolerant(file_path) {
crates/tldr-cli/src/commands/remaining/definition.rs:3768   let Ok(source) = fs::read_to_string(path) else {
crates/tldr-cli/src/commands/bugbot/check.rs:222            if let Ok(current) = std::fs::read_to_string(file) {
crates/tldr-cli/src/commands/bugbot/first_run.rs:100        match std::fs::read_to_string(&path) {
crates/tldr-cli/src/commands/bugbot/first_run.rs:381        if let Ok(contents) = std::fs::read_to_string(file) {
crates/tldr-cli/src/commands/archived/diff_impact.rs:407    if let Ok(source) = std::fs::read_to_string(test_file) {
crates/tldr-core/src/wrappers/todo.rs:307                   if let Ok(source) = fs::read_to_string(target) {
crates/tldr-core/src/wrappers/todo.rs:324                   if let Ok(source) = fs::read_to_string(&file_path) {
crates/tldr-core/src/analysis/dead.rs:969                   if let Ok(content) = std::fs::read_to_string(path) {
crates/tldr-core/src/analysis/dead.rs:1032                  if let Ok(content) = std::fs::read_to_string(path) {
crates/tldr-core/src/analysis/change_impact.rs:531          if let Ok(content) = std::fs::read_to_string(file) {
crates/tldr-core/src/analysis/references.rs:662             let content = match std::fs::read_to_string(entry.path()) {
crates/tldr-core/src/analysis/impact.rs:762                 let source = match std::fs::read_to_string(file) {
crates/tldr-core/src/patterns/mod.rs:127                    let content = match std::fs::read_to_string(file_path) {
crates/tldr-core/src/bin/callgraph_resolution_stats.rs:150  if let Ok(source) = fs::read_to_string(root.join(&file_ir.path)) {
crates/tldr-core/src/quality/debt.rs:2474                   let source = match std::fs::read_to_string(filepath) {
crates/tldr-core/src/quality/hotspots.rs:745                std::fs::read_to_string(&full_path)   // .ok()? chain
crates/tldr-core/src/quality/smells.rs:608                  let source = std::fs::read_to_string(path).unwrap_or_default();
crates/tldr-core/src/surface/ruby.rs:93                     let Ok(source) = std::fs::read_to_string(&file_path) else {
crates/tldr-core/src/surface/typescript.rs:409              let Ok(source) = std::fs::read_to_string(file_path) else {
crates/tldr-core/src/surface/resolve.rs:807                 let Ok(content) = std::fs::read_to_string(pkg_json_path) else {
crates/tldr-core/src/surface/resolve.rs:919                 if let Ok(content) = std::fs::read_to_string(package_json_path) {
crates/tldr-core/src/surface/rust_lang.rs:507               let Ok(source) = std::fs::read_to_string(root_file) else {
crates/tldr-core/src/surface/lua.rs:91                      let source = match read_to_string_tolerant(file_path).map_err(|e| {
crates/tldr-core/src/surface/javascript.rs:362              let Ok(source) = std::fs::read_to_string(file_path) else {
crates/tldr-core/src/surface/javascript.rs:456              let Ok(source) = std::fs::read_to_string(file_path) else {
crates/tldr-core/src/surface/swift.rs:104                   let Ok(manifest) = std::fs::read_to_string(&manifest_path) else {
crates/tldr-core/src/surface/python.rs:476                  let source = match std::fs::read_to_string(file_path) {
crates/tldr-core/src/surface/luau.rs:122                    let source = match read_to_string_tolerant(file_path).map_err(|e| {
crates/tldr-core/src/search/bm25.rs:316                     if let Ok(content) = fs::read_to_string(path) {
crates/tldr-core/src/inheritance/mod.rs:149                 let source = match std::fs::read_to_string(file_path) {
crates/tldr-core/src/diagnostics/runner.rs:391              let _ = out.read_to_string(&mut stdout);
crates/tldr-core/src/diagnostics/runner.rs:394              let _ = err.read_to_string(&mut stderr);
crates/tldr-core/src/semantic/chunker.rs:214                let content = match std::fs::read_to_string(path) {
crates/tldr-core/src/semantic/enrichment.rs:90              if let Ok(source) = std::fs::read_to_string(path) {
crates/tldr-core/src/ast/function_finder.rs:985             std::fs::read_to_string(source_or_path).ok()?
crates/tldr-core/src/callgraph/import_resolver.rs:646       let content = match std::fs::read_to_string(module_file) {
crates/tldr-core/src/callgraph/import_resolver.rs:885       let content = match std::fs::read_to_string(init_file) {
crates/tldr-core/src/callgraph/import_resolver.rs:1015      let content = match std::fs::read_to_string(file) {
crates/tldr-core/src/callgraph/builder_v2.rs:903             if let Ok(source) = fs::read_to_string(root.join(&file_ir.path)) {
crates/tldr-core/src/callgraph/type_resolver.rs:1466        match std::fs::read_to_string(path) {
```

(For sites shaped `match … { Ok(x) => …, Err(_) | _ => <fallback, no message> }` the whole
multi-line `match` arm was inspected, not just the grep-matched first line, to confirm the
`Err` arm carries no `eprintln!`/`warn!`/error-vec push before calling it SILENT.)

## METHOD — exact cfg(test) membership decision

1. **Raw sites:** `find crates -name '*.rs' -type f | xargs grep -n 'read_to_string'` (216
   hits). Deliberately not `ugrep --include=*.rs` — that flag matched 2 `.md` files in this
   ugrep build, a false positive GNU-grep's `--include` would not produce.
2. **Reason (a):** drop any hit whose path contains `/tests/`, or `/benches/`, or `/examples/`.
3. **Reason (b):** for every `mod.rs`/`lib.rs` in the tree, grep every `mod <name>;` /
   `pub mod <name>;` declaration and check whether the **immediately preceding line** carries
   `#[cfg(test)]`. For each such module, resolve `<name>` to `<dir>/<name>.rs` or
   `<dir>/<name>/mod.rs`; drop any hit whose file matches one of those paths exactly.
4. **Reason (c):** for every remaining file, scan for `#[cfg(test)]` markers; where the next
   non-attribute line opens a `mod … {` block, count brace depth (`{`/`}` characters, ignoring
   string/comment context) from that block's opening `{` until it returns to 0 — that is the
   block's true `[start_line, end_line]`. Drop any hit whose line number falls inside any such
   range. This is brace-depth membership, not "line number > the `#[cfg(test)]` marker" — the
   over-broad heuristic that produced the original miss.
5. Three additional non-call filters applied (not part of the original 3 reasons, found while
   verifying): drop `use` lines, `//`/`///`/`//!` comment lines, string-literal occurrences
   inside `("", "fs::read_to_string")`-shaped pattern tables, and the one
   `fn read_to_string_tolerant(...)` definition line — none of these are call sites.
6. Bucketed the surviving 154 sites by extracting each site's **full statement** (opening at
   the `read_to_string` token, tracking `(){}[]` depth until it returns to ≤0 at a `;`, up to
   60 lines forward) and pattern-matching, in priority order: WARNED (`eprintln!`/`warn!`/
   error-vec push) → SILENT via `let _ =` → PANIC (`.unwrap()`/`.expect(`) → PROPAGATED (`?`,
   `.context(...)？`, `return Err(`) → SILENT (`.ok()`, `.unwrap_or*`, `if let Ok`, `let Ok(..)
   else`, wildcard match arm, `continue`, `return None`/`return Ok(`).
