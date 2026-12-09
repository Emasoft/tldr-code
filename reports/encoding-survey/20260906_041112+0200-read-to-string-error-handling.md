# `read_to_string` error handling survey — tldr-code

Scope: every `std::fs::read_to_string(...)` / `fs::read_to_string(...)` /
`.read_to_string(&mut buf)` call site under `crates/`, excluding any path
containing `/tests/`. Comment lines, string-literal data (taint-source
tables), a module-doc code example, and a wrapper-function call
(`read_to_string_tolerant`, a separate UTF-8-tolerant helper in
`tldr_core::fs`) were excluded as false-positive greps.

Raw grep hits: 184. Excluded false positives: 8 (see "Exclusions" below).
**Real call sites analyzed: 176.**

## Count table

| Bucket | Count |
|---|---|
| PROPAGATED (`?` / `.map_err(..)?` — error travels up, command fails) | 75 |
| SILENT (error discarded, file skipped, no user-visible message) | 73 |
| PANIC (`.unwrap()` / `.expect(..)`) | 25 |
| WARNED (skipped but reported — pushed to a result/errors field) | 3 |
| **Total** | **176** |

The dominant behavior is a even split between "fail the whole command"
(PROPAGATED) and "silently drop this one file and carry on" (SILENT) —
together 84% of all call sites. Only 3 call sites actually surface a
message to the user when a file can't be decoded; everywhere else the
caller either aborts everything or says nothing at all about the skipped
file.

## Exclusions (grep false positives, not real call sites)

| path:line | why excluded |
|---|---|
| `tldr-cli/src/commands/remaining/secure.rs:410` | doc comment describing *historical* (pre-fix) behavior of a `?` propagation |
| `tldr-cli/src/commands/remaining/vuln.rs:189` | comment referencing `fs::read_to_string` |
| `tldr-cli/src/commands/remaining/vuln.rs:194` | calls `tldr_core::fs::read_to_string_tolerant(..)`, the tolerant wrapper — not raw `fs::read_to_string` (matched grep only because the wrapper's name contains the substring) |
| `tldr-core/src/patterns/mod.rs:359` | comment |
| `tldr-core/src/security/taint.rs:2557,2558,2587` | string literals in a taint-source name table, not calls |
| `tldr-core/src/fix/mod.rs:20` | module-doc (`//!`) code example |

## SILENT bucket — exhaustive (73 call sites)

Format: `path:line` — handling snippet.

```
crates/tldr-cli/src/commands/archived/diff_impact.rs:407 — if let Ok(source) = ... { }  (no else)
crates/tldr-cli/src/commands/bugbot/check.rs:183 — if let Ok(current) = ... { }  (no else)
crates/tldr-cli/src/commands/bugbot/check.rs:222 — if let Ok(current) = ... { }  (no else)
crates/tldr-cli/src/commands/bugbot/first_run.rs:100 — Err(_) => { /* malformed state, treat as first-run */ }
crates/tldr-cli/src/commands/bugbot/first_run.rs:295 — .ok()?
crates/tldr-cli/src/commands/bugbot/first_run.rs:302 — .ok()?
crates/tldr-cli/src/commands/bugbot/first_run.rs:381 — if let Ok(contents) = ... { }  (no else)
crates/tldr-cli/src/commands/contracts/invariants.rs:323 — Err(_) => return
crates/tldr-cli/src/commands/contracts/specs.rs:160 — if let Ok(source) = ... { }  (no else)
crates/tldr-cli/src/commands/contracts/specs.rs:223 — match { Ok(s)=>s, Err(_) => continue }
crates/tldr-cli/src/commands/daemon/daemon_active.rs:93 — .ok()?
crates/tldr-cli/src/commands/daemon/daemon_registry.rs:99 — match { Err(_) treated as empty registry }
crates/tldr-cli/src/commands/daemon/daemon_registry.rs:222 — Err(_) => None
crates/tldr-cli/src/commands/daemon/pid.rs:244 — .is_err() { return None; }
crates/tldr-cli/src/commands/daemon/start.rs:199 — .ok() chain, no message
crates/tldr-cli/src/commands/daemon/warm.rs:317 — if let Ok(content) = ... { }  (no else)
crates/tldr-cli/src/commands/daemon/warm.rs:460 — if let Ok(content) = ... { }  (no else)
crates/tldr-cli/src/commands/dead.rs:267 — if let Ok(source) = ... { }  (no else)
crates/tldr-cli/src/commands/dead.rs:316 — if let Ok(source) = ... { }  (no else)
crates/tldr-cli/src/commands/remaining/definition.rs:3514 — .ok()?
crates/tldr-cli/src/commands/remaining/definition.rs:3768 — let Ok(source) = .. else { continue; }
crates/tldr-cli/src/commands/remaining/explain.rs:1629 — .ok()?
crates/tldr-cli/src/commands/slice.rs:488 — .map(..) chain on Result, no error message
crates/tldr-core/src/analysis/change_impact.rs:531 — if let Ok(content) = ... { }  (no else)
crates/tldr-core/src/analysis/dead.rs:969 — if let Ok(content) = ... { }  (no else)
crates/tldr-core/src/analysis/dead.rs:1032 — if let Ok(content) = ... { }  (no else)
crates/tldr-core/src/analysis/deps.rs:2808 — .ok()?
crates/tldr-core/src/analysis/impact.rs:762 — Err(_) => return false
crates/tldr-core/src/analysis/references.rs:662 — match { Err(_) skipped }
crates/tldr-core/src/ast/function_finder.rs:985 — .ok()?
crates/tldr-core/src/bin/callgraph_resolution_stats.rs:150 — if let Ok(source) = ... { }  (no else)
crates/tldr-core/src/callgraph/builder_v2.rs:903 — if let Ok(source) = ... { }  (no else)
crates/tldr-core/src/callgraph/import_resolver.rs:646 — Err(_) => return vec![]
crates/tldr-core/src/callgraph/import_resolver.rs:885 — Err(_) => return reexports
crates/tldr-core/src/callgraph/import_resolver.rs:1015 — Err(_) => return false
crates/tldr-core/src/callgraph/imports.rs:322 — .ok()?
crates/tldr-core/src/callgraph/module_index.rs:1076 — .ok()?
crates/tldr-core/src/callgraph/module_index.rs:1091 — .ok()?
crates/tldr-core/src/callgraph/module_index.rs:1403 — .ok()?
crates/tldr-core/src/callgraph/module_index.rs:1408 — .ok()?
crates/tldr-core/src/callgraph/module_index.rs:1779 — .ok()?
crates/tldr-core/src/callgraph/module_index.rs:1788 — .ok()?
crates/tldr-core/src/contracts/resolve.rs:224 — .ok()?
crates/tldr-core/src/diagnostics/runner.rs:391 — let _ = out.read_to_string(&mut stdout);  (Read trait, subprocess stdout, error discarded)
crates/tldr-core/src/diagnostics/runner.rs:394 — let _ = err.read_to_string(&mut stderr);  (same, stderr)
crates/tldr-core/src/inheritance/mod.rs:149 — match { Err(_) skipped, no message }
crates/tldr-core/src/patterns/mod.rs:127 — Err(_) => { files_skipped += 1; continue; }  (bare counter, no message text)
crates/tldr-core/src/quality/debt.rs:2466 — Err(_) => return Ok((vec![], ..))  (succeeds silently)
crates/tldr-core/src/quality/hotspots.rs:745 — .map(..).unwrap_or(0)
crates/tldr-core/src/quality/smells.rs:608 — .unwrap_or_default()
crates/tldr-core/src/search/bm25.rs:316 — if let Ok(content) = ... { }  (no else)
crates/tldr-core/src/search/text.rs:179 — Err(e) => { /* skip binary/encoding-issue files */ }
crates/tldr-core/src/semantic/enrichment.rs:90 — if let Ok(source) = ... { }  (no else)
crates/tldr-core/src/surface/javascript.rs:362 — let Ok(source) = .. else { continue; }
crates/tldr-core/src/surface/javascript.rs:456 — let Ok(source) = .. else { continue; }
crates/tldr-core/src/surface/python.rs:226 — .ok()?
crates/tldr-core/src/surface/python.rs:476 — Err(_) => { /* skip files that cannot be read as UTF-8 */ }
crates/tldr-core/src/surface/resolve.rs:807 — let Ok(content) = .. else { return fallback_root_entry_files(..); }
crates/tldr-core/src/surface/resolve.rs:919 — if let Ok(content) = ... { }  (no else)
crates/tldr-core/src/surface/resolve.rs:1085 — .ok()?
crates/tldr-core/src/surface/ruby.rs:93 — let Ok(source) = .. else { continue; }
crates/tldr-core/src/surface/rust_lang.rs:507 — let Ok(source) = .. else { return; }
crates/tldr-core/src/surface/swift.rs:104 — let Ok(manifest) = .. else { return Vec::new(); }
crates/tldr-core/src/surface/typescript.rs:409 — let Ok(source) = .. else { continue; }
crates/tldr-core/src/types.rs:790 — Err(_) => false
crates/tldr-core/src/types.rs:997 — match { .. _ => Language::JavaScript }  (fallback on read failure, no message)
crates/tldr-core/src/types.rs:1865 — .ok()?
crates/tldr-core/src/types.rs:1891 — .ok()?
crates/tldr-core/src/types.rs:1926 — .ok()?
crates/tldr-core/src/types.rs:1997 — .ok()?
crates/tldr-core/src/wrappers/todo.rs:307 — if let Ok(source) = ... { }  (no else)
crates/tldr-core/src/wrappers/todo.rs:324 — if let Ok(source) = ... { }  (no else)
```

Notable pattern: `.ok()?` (22 of the 73) is the single most common SILENT
idiom — it turns the UTF-8 decode failure into `None` and short-circuits
the enclosing `Option`-returning function with zero trace of why. The
second most common is `if let Ok(x) = ... { }` with no `else` arm (16 of
73) — the file is quietly treated as if it never existed.

## PROPAGATED — representative examples (75 total)

```
crates/tldr-cli/src/commands/dice.rs:148    .map_err(|e| anyhow!(...))?
crates/tldr-cli/src/commands/dice.rs:182    .map_err(|e| anyhow!(...))?
crates/tldr-cli/src/commands/diagnostics.rs:603  .map_err(|e| anyhow!(...))
crates/tldr-cli/src/commands/taint.rs:73    bare `?`
crates/tldr-cli/src/commands/available.rs:86  bare `?`
crates/tldr-cli/src/commands/remaining/api_check.rs:1792  bare `?`
crates/tldr-core/src/callgraph/type_resolver.rs:1466  Err(e) mapped into a typed SkipReason and returned as Err — the CALLER must handle it
```

## PANIC — representative examples (25 total)

```
crates/tldr-cli/src/commands/contracts/test_recognizer.rs:660,674,688,702,716,730,744  .unwrap()  (7 sites, all unit tests in this file)
crates/tldr-cli/src/commands/daemon/pid.rs:415       .unwrap()
crates/tldr-cli/src/commands/remaining/secure.rs:1551  .expect("report file must exist")
crates/tldr-cli/src/commands/remaining/ast_cache.rs:193,212,231,244  .unwrap()  (test code)
crates/tldr-core/src/analysis/clones_integration_tests.rs:99,196,244,465,466  .unwrap() / .unwrap_or_else(|e| panic!(...))
crates/tldr-core/src/callgraph/languages/python.rs:1483,1738  .unwrap() (hardcoded /tmp fixture path, test code)
```
All 25 PANIC sites are in test/benchmark code (unit `#[test]` functions or
`_integration_tests.rs` helper files) — none are on a production/CLI code
path.

## WARNED — all 3 sites (the only ones that actually tell the user)

```
crates/tldr-core/src/fix/check.rs:169       Err(e) => attempts.push(FixAttempt { message: format!("Cannot read source file: {}", e), .. })
crates/tldr-core/src/semantic/chunker.rs:214  Err(e) => skipped.push(SkippedFile { reason: format!("Read error: {}", e), .. })
crates/tldr-core/src/callgraph/builder_v2.rs:104  Err(e) => FileParseResult { error: Some(format!("Failed to read file: {}", e)), .. }
```
(`tldr secure`'s `read_to_string_tolerant` + `warnings.push(...)` path in
`remaining/vuln.rs` also warns, but it goes through the separate tolerant
wrapper, not raw `fs::read_to_string` — see Exclusions.)

## DIRECTORY WALKS — loop/iterator vs single-file read

Of the 73 SILENT call sites, an automated backward-scan (30 lines, looking
for `for .. in`, `.iter()`, `.par_iter()`, `WalkDir`) found:

- **35 sites** sit inside a loop/iterator over many files — one bad file
  is dropped (or `continue`d past) while the overall command still
  succeeds and reports on the files it *could* read. Examples:
  `analysis/dead.rs:969/1032` (walking a directory tree), `dead.rs:316`
  (directory scan loop), `surface/javascript.rs:362/456` and
  `surface/typescript.rs:409` (module-graph traversal `for file_path in
  files`), `callgraph/builder_v2.rs:903` (`for` over `file_ir` entries),
  `bugbot/check.rs:183/222` (loop over changed files).
- **38 sites** are single-file reads (`.ok()?` helpers that read one
  specific file — a manifest, a state file, a config, an `__init__.py` —
  and return `None`/fallback for that one lookup). Examples: all the
  `types.rs` / `module_index.rs` / `surface/*.rs` `.ok()?` manifest
  readers, `daemon/daemon_active.rs:93` (reads one PID/state file),
  `bugbot/first_run.rs:295/302` (reads one metadata file).

The same shape holds for PROPAGATED and PANIC: the PROPAGATED bare-`?`
sites are almost all single "read the one file the user named on the CLI"
call sites (so failing loudly is correct — there's nothing else to scan),
while the PANIC sites are all test helpers reading one fixture file per
call. WARNED's 3 sites are all inside a loop/attempt sequence (fix-attempt
loop, chunking-file loop, parallel file-parse map) — which is exactly why
they bothered to collect a message instead of just erroring out: the
command needs to keep going and report per-file status.
