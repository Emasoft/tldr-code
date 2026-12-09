# File-open / read_to_end / .read(&mut) error-handling bucketing survey

Scope: crates/{tldr-core,tldr-cli,tldr-daemon,tldr-mcp}/src, patterns
`File::open`, `read_to_end`, `.read(&mut` (grep with quoted `--include='*.rs'`).
Raw grep hit count: 32 lines. After removing comments/doc-comments/string-literal
occurrences (linter-rule text, taint-pattern tables, code-fixture strings) and
classifying test vs production by reading surrounding code, below are the real
call sites.

## Non-call hits excluded (comments, doc text, string data — not actual reads)

- tldr-core/src/security/vuln.rs:802 — comment mentioning `File::open(path)`.
- tldr-core/src/security/taint.rs:2559, 2589 — string literals in a taint
  source/sink pattern table (`("", "File::open")`), not a call.
- tldr-cli/src/commands/patterns/resources.rs:1623 — commented-out example line.
- tldr-cli/src/commands/remaining/types.rs:1638 — doc comment.
- tldr-cli/src/commands/remaining/api_check.rs:1197,1200,1566,1570,2607,2614,
  2619,2625,2626,3138,3145 — this file implements a linter RULE that detects
  `File::open` usage in *other* code; all occurrences are rule metadata,
  string literals, or the rule's own unit test fixture, not a live read site.
- tldr-cli/src/commands/remaining/vuln.rs:637-638 — comments.
- tldr-cli/src/commands/archived/behavioral.rs:59 — string literal in a data
  list (`"std::fs::File::open"`), not a call.

## Test-code sites (excluded from production buckets)

- crates/tldr-core/src/analysis/architecture_tests.rs:403 — `File::open` inside
  a `&str` code-fixture constant (`RUST_RAII`). File is declared
  `#[cfg(test)] mod architecture_tests;` in analysis/mod.rs:105 — whole file is
  test code even without its own `#[cfg(test)]` attribute (the exact
  different-file case flagged in the task). Not a real call either way.
- crates/tldr-core/src/fix/benchmark_tests.rs:1493 — `File::open(...).unwrap()`
  inside a `&str` source-snippet used as benchmark/test input. File is declared
  `#[cfg(test)] mod benchmark_tests;` in fix/mod.rs:39 — whole file is test code.
- crates/tldr-cli/src/commands/bugbot/check.rs:3015, 3035 — `File::open(path)?`
  inside `format!()`-built code-template strings (mutation-testing fixtures).
  Both sites are inside `mod tests` (`#[cfg(test)] mod tests {` opens at
  check.rs:836 and the module runs to EOF at line 3943) — test code.

**Test-site total: 5** (2 file-level fixture files fully test-scoped +
3 individually-verified sites inside an inline `#[cfg(test)] mod tests`).

## Out-of-scope match (not a file read)

- crates/tldr-daemon/src/lib.rs:137 — `stream.read(&mut buf).await?` reads
  from a `tokio::net::UnixStream` (a network socket), not a file. Matches the
  `.read(&mut` grep pattern but is not a `File::open`-adjacent file-read site;
  excluded from the file-read buckets. For completeness: the error is
  PROPAGATED (`?`) up through `handle_status`'s `anyhow::Result`.

## Production sites — bucketed

### crates/tldr-core/src/encoding.rs — `is_binary_file` (pub fn, Result<bool, TldrError>)

- `encoding.rs:357` · PROPAGATED · `std::fs::File::open(path)?` — open failure returns via `?`.
- `encoding.rs:362` · PROPAGATED · `reader.read(&mut buffer)?` — read failure returns via `?`.

### crates/tldr-core/src/metrics/file_utils.rs — `is_binary_file` (pub fn, plain `bool`, no Result)

- `file_utils.rs:315` · SILENT · `Err(_) => false, // Treat open errors as non-binary` — instead: **default** to "not binary" on open failure.
- `file_utils.rs:318` · SILENT · `Err(_) => false, // Treat read errors as non-binary` — instead: **default** to "not binary" on read failure.
  - **Deliberate/defensible flag:** both carry an explicit inline comment stating the
    intended fallback semantics ("treat as non-binary"), and the function's own
    signature (`bool`, not `Result`) makes silent fallback the only option available
    to the caller — this looks like an intentional, documented default rather than
    an oversight. Note this duplicates `is_binary_file` in `encoding.rs` (same name,
    divergent error contract — SILENT here vs PROPAGATED there) but that duplication
    is out of scope for this survey.

### crates/tldr-core/src/semantic/cache.rs — `load_with_lock` (fn, TldrResult<...>)

- `cache.rs:200` · PROPAGATED · `let file = File::open(path)?;` — open failure returns via `?`.

### crates/tldr-cli/src/commands/daemon/salsa.rs — `QueryCache::load_from_file` / `try_load_payload`

- `salsa.rs:472` · PROPAGATED · `let file = File::open(path)?;` — open failure returns via `?`.
  - **Deliberate/defensible flag:** the function's own doc comment (lines 459-470)
    states the graceful-discard contract explicitly: every *content*-level failure
    (bad magic, checksum, parse, stale schema) is caught and downgraded to a fresh
    empty cache + `eprintln!` warning (see `try_load_payload` below), and "only a
    missing file … is propagated as a real error to the caller." So this
    PROPAGATED site is a deliberate, documented exception carved out of an
    otherwise WARNED-style function, not an inconsistency.
- `salsa.rs:530` · PROPAGATED · `reader.read_to_end(&mut data).map_err(|e| format!("read payload: {}", e))?` — read failure mapped to a `String` reason and returned as `Err`, which the caller (`load_from_file`) catches and turns into a WARNED discard-and-reset (`eprintln!` + `fs::remove_file` + `with_defaults()`). Bucketed as PROPAGATED at this call site because the immediate handling is `?`; the WARNED behavior happens one level up in the caller.

### crates/tldr-cli/src/commands/daemon/stats.rs — `read_and_aggregate_stats` (fn, anyhow::Result<...>)

- `stats.rs:216` · PROPAGATED · `let file = fs::File::open(stats_path)?;` — open failure returns via `?` (anyhow).

## Per-bucket totals (production sites only; counted after classification, per STEP 4)

| Bucket | Count | Sites |
|---|---|---|
| PROPAGATED | 6 | encoding.rs:357, encoding.rs:362, cache.rs:200, salsa.rs:472, salsa.rs:530, stats.rs:216 |
| SILENT | 2 | file_utils.rs:315, file_utils.rs:318 |
| WARNED | 0 | -- |
| PANIC | 0 | -- |

**Total production sites: 8.**
**Test-code lines: 4** (architecture_tests.rs:403, benchmark_tests.rs:1493, bugbot/check.rs:3015, bugbot/check.rs:3035).
**Excluded non-call hits (comments/doc-comments/string-literal data): 19.**
**Out-of-scope network-read hit: 1** (tldr-daemon/src/lib.rs:137, a `UnixStream::read`, not a file read).

Reconciliation: 8 (production) + 4 (test) + 19 (excluded) + 1 (out-of-scope) = 32,
exactly matching the raw grep line count.

## Bound statement

This is an **exact count**, not a lower/upper bound: every one of the 32 raw
grep hits was individually read and classified (production / test / excluded /
out-of-scope), and the four totals above sum to 32 with no residue.

## Addendum — verbatim excluded lines + exact commands run

### Exact grep invocation used

```bash
grep -rn --include='*.rs' -E 'File::open|read_to_end|\.read\(&mut' \
  ~/Code/tldr-code/crates/tldr-core/src \
  ~/Code/tldr-code/crates/tldr-cli/src \
  ~/Code/tldr-code/crates/tldr-daemon/src \
  ~/Code/tldr-code/crates/tldr-mcp/src \
  > raw_hits.txt
```

The include-glob was quoted (`--include='*.rs'`) exactly as required. No unquoted grep was run.

### The 19 excluded lines, verbatim (path:LINE  raw line text)

```
~/Code/tldr-code/crates/tldr-core/src/security/vuln.rs:802:                // File::open(path)`) is NOT suppressed here — it survives
~/Code/tldr-code/crates/tldr-core/src/security/taint.rs:2559:            ("", "File::open"),
~/Code/tldr-code/crates/tldr-core/src/security/taint.rs:2589:            ("", "File::open"),
~/Code/tldr-code/crates/tldr-cli/src/commands/patterns/resources.rs:1623:                // let f = File::open(...)?;
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/types.rs:1638:    /// `let file = File::open(path)?` — `path` is tainted untrusted data
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:1197:                "File::open without contextual error mapping makes failures hard to triage"
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:1200:                "File::open(path).with_context(|| format!(\"opening {}\", path.display()))?"
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:1566:        // Built-in Rust rules: RS001 Mutex, RS002 File::open, RS003
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:1570:            "File::open",
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:2607:/// Check for File::open without context propagation.
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:2614:    if line_text.contains("File::open(")
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:2619:        let column = line_text.find("File::open(").unwrap_or(0) as u32;
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:2625:            api_call: "File::open".to_string(),
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:2626:            message: "File::open used without contextual error mapping".to_string(),
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:3138:        let finding = check_file_open_without_context(rule, "lib.rs", 8, "let f = File::open(p)?;");
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/api_check.rs:3145:            "let f = File::open(p).with_context(|| \"open\".to_string())?;",
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/vuln.rs:637:                    // (e.g. `let file = File::open(path)?` — path is
~/Code/tldr-code/crates/tldr-cli/src/commands/remaining/vuln.rs:638:                    // tainted, File::open is the sink, no propagation).
~/Code/tldr-code/crates/tldr-cli/src/commands/archived/behavioral.rs:59:    "std::fs::read", "std::fs::write", "std::fs::File::open",
```
