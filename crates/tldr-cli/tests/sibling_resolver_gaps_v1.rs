//! sibling-resolver-gaps-v1 — regression tests for the P14-B
//! milestone. Closes the sibling-resolver gap pattern found in the
//! Phase-14 audit: P13 fixes that were applied to one command but
//! whose sibling commands sharing the same broken resolver were
//! missed.
//!
//! Bugs covered (by AGG ID, all from
//! `/tmp/audit_phase14/AGGREGATE_REPORT.md`):
//!
//! - **AGG14-1** (HIGH, regression): java `impact
//!   findPaginatedForOwnersLastName` returned `caller_count=2`
//!   with both entries being the same caller (call-graph emitted
//!   `Class.method`, references-fallback emitted bare `method`, and
//!   the dedup keyed on exact string equality). Fix: last-segment
//!   aware dedup in `enrich_impact_with_references`.
//!
//! - **AGG14-4** (MED, sibling-gap): csharp `whatbreaks WriteToken`
//!   reported `caller_count=0` ("Entry point") while `impact
//!   WriteToken` correctly returned 2 callers via the references
//!   enrichment (P13.AGG13-4). Fix: promote
//!   `enrich_impact_with_references` from CLI into tldr-core and call
//!   it from `whatbreaks`'s internal impact path.
//!
//! - **AGG14-5** (MED, sibling-gap): luau `--lang luau` flag bypassed
//!   by `api-check` (scanned 800+ files instead of luau-only) and
//!   `debt` (returned `language=null`). Fix: plumb `cli.lang` into
//!   `ApiCheckArgs::run`; expose a `language` field on `DebtReport`
//!   so consumers can confirm the flag was honoured.
//!
//! - **AGG14-6** (MED): `definition <file> <line> 1` returned
//!   "symbol '<keyword>' not found" across 8 languages because the
//!   resolver returned the keyword node text (`function`/`func`/`fn`
//!   /`def`/`export`/...). Fix: when the symbol-at-position resolves
//!   to a known keyword, advance to the next identifier; for
//!   qualified expressions (`m.reset`, `Class::method`) prefer the
//!   parent dotted/scoped node and fall back to the trailing segment
//!   if the dotted form fails to resolve.
//!
//! - **AGG14-13** (LOW, sibling-gap): lua `references m.reset`
//!   returned only same-module hits while `explain m.open` correctly
//!   resolved cross-module alias callers (P13.AGG13-12). Fix: apply
//!   the same bare-name + `\.<method>(` enrichment to the references
//!   command.
//!
//! - **AGG14-14** (LOW, swift): swift `explain Heap._heapify`
//!   reported `Tests/HeapTests/HeapTests.swift` as the file for
//!   `trickleDownMin`/`trickleDownMax` callees, even though those
//!   methods are defined in `Heap+UnsafeHandle.swift`. Fix: when the
//!   call-graph attributes a callee to a file that doesn't define it,
//!   walk every project file in the graph's edges and pick the
//!   non-test source that does.
//!
//! - **AGG14-19** (LOW, javascript): `cognitive application.js`
//!   returned only 2 functions (`logerror`, `tryRender`) while
//!   `halstead` and `complexity` correctly resolved 19 — the
//!   cognitive walker missed CommonJS-style
//!   `app.X = function name(){}` assignments. Fix: augment the
//!   tree-sitter walker with the AST extractor's function set for
//!   JS/TS, mirroring what halstead already does.
//!
//! Plus non-regression assertions:
//!   - csharp `impact WriteToken` still returns 2 callers
//!     (P13.AGG13-4 must hold).
//!   - definition with col != 1 in lua/rust/python/typescript still
//!     resolves the symbol at that column.
//!   - cognitive on python/rust still returns its previous count
//!     (the JS-only enrichment must not affect non-CommonJS langs).
//!
//! TRDD-2U7D9PNS: these tests used to read real repositories under `/tmp/repos` and
//! silently RETURNED when the clone was missing, so a run counted them as passed.
//! Each now builds a small inline fixture in a temp folder and pins the same
//! behaviour; none depends on a clone.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Write `content` to `<dir>/<rel>` (creating folders) and return the path as a string.
fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

fn run_json(args: &[&str]) -> Value {
    let out = tldr_cmd().args(args).output().expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| {
            format!(
                "parse JSON for `tldr {}`: {}\nstdout: {}\nstderr: {}",
                args.join(" "),
                e,
                stdout,
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .expect("JSON output")
}

fn run_status(args: &[&str]) -> (i32, String, String) {
    let out = tldr_cmd().args(args).output().expect("spawn tldr");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    (code, stdout, stderr)
}

// ============================================================================
// AGG14-1 — java impact dedup (regression)
// ============================================================================

#[test]
fn agg14_1_java_impact_dedupes_callgraph_and_references_fallback() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "src/OwnerRepository.java",
        "package demo;\n\npublic interface OwnerRepository {\n    java.util.List<String> findPaginatedForOwnersLastName(String lastName, int page);\n}\n",
    );
    write(
        d.path(),
        "src/OwnerController.java",
        "package demo;\n\npublic class OwnerController {\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String processFindForm(String lastName) {\n        java.util.List<String> results = this.owners.findPaginatedForOwnersLastName(lastName, 1);\n        return results.isEmpty() ? \"none\" : results.get(0);\n    }\n}\n",
    );
    let repo = d.path().display().to_string();
    let report = run_json(&[
        "impact",
        "findPaginatedForOwnersLastName",
        &repo,
        "--format",
        "json",
    ]);
    let targets = report
        .get("targets")
        .and_then(|t| t.as_object())
        .expect("targets object");
    assert_eq!(
        targets.len(),
        1,
        "expected exactly one target (no homonym in this fixture): {report}"
    );
    let (_, target) = targets.iter().next().unwrap();
    let caller_count = target
        .get("caller_count")
        .and_then(|v| v.as_u64())
        .expect("caller_count u64");
    let callers = target
        .get("callers")
        .and_then(|v| v.as_array())
        .expect("callers array");
    // Pre-fix: caller_count=2 with both entries being processFindForm (call-graph
    // emitted OwnerController.processFindForm, references emitted bare
    // processFindForm). Post-fix: last-segment-aware dedup collapses both to one.
    assert_eq!(
        caller_count, 1,
        "expected caller_count=1 after dedup, got {caller_count}: {target}"
    );
    assert_eq!(callers.len(), 1, "expected one caller entry: {target}");
    assert!(
        callers[0]
            .get("function")
            .and_then(|v| v.as_str())
            .is_some_and(|f| f.ends_with("processFindForm")),
        "the one caller is processFindForm: {target}"
    );
}

// ============================================================================
// AGG14-1 non-regression — csharp impact still returns 2 distinct callers
// ============================================================================

/// A C# writer with `WriteToken` called by `WriteEnd` (same file) and by
/// `WriteTokenAsync` (another file): two distinct callers.
fn csharp_write_token_fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "src/JsonWriter.cs",
        "namespace Demo\n{\n    public abstract class JsonWriter\n    {\n        public virtual void WriteToken(string token)\n        {\n        }\n\n        public virtual void WriteEnd()\n        {\n            WriteToken(\"end\");\n        }\n    }\n}\n",
    );
    write(
        d.path(),
        "src/Async.cs",
        "namespace Demo\n{\n    public class AsyncWriter : JsonWriter\n    {\n        public void WriteTokenAsync(string token)\n        {\n            WriteToken(token);\n        }\n    }\n}\n",
    );
    d
}

#[test]
fn agg14_1_csharp_impact_writetoken_still_two_callers() {
    let d = csharp_write_token_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["impact", "WriteToken", &repo, "--format", "json"]);
    let target = report
        .get("targets")
        .and_then(|t| t.as_object())
        .and_then(|m| m.values().next())
        .expect("at least one target");
    let caller_count = target
        .get("caller_count")
        .and_then(|v| v.as_u64())
        .expect("caller_count u64");
    // P13.AGG13-4 must keep holding: WriteToken has two distinct callers
    // (WriteTokenAsync in another file, WriteEnd).
    assert!(
        caller_count >= 2,
        "P13.AGG13-4 must hold: caller_count >= 2, got {caller_count}: {target}"
    );
}

// ============================================================================
// AGG14-4 — csharp whatbreaks now propagates references-enrichment
// ============================================================================

#[test]
fn agg14_4_csharp_whatbreaks_writetoken_finds_callers() {
    let d = csharp_write_token_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["whatbreaks", "WriteToken", &repo, "--format", "json"]);
    let direct = report
        .pointer("/summary/direct_caller_count")
        .and_then(|v| v.as_u64())
        .expect("summary.direct_caller_count");
    // Pre-fix: 0 ("Entry point — no callers found"). Post-fix: same as
    // `impact WriteToken` because both share the same enrichment.
    assert!(
        direct >= 1,
        "expected >= 1 direct caller (sibling of impact), got {direct}: {report}"
    );
}

// ============================================================================
// AGG14-5 — luau --lang flag honoured by api-check and debt
// ============================================================================

/// One `.luau` file plus a `.lua`, a `.cpp` and a `.py` file, all with a TODO comment.
fn luau_mixed_fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "a.luau",
        "-- TODO: refactor this\nlocal function f(x)\n  return x\nend\nreturn f\n",
    );
    write(
        d.path(),
        "b.lua",
        "-- FIXME: later\nlocal function g(x)\n  return x\nend\nreturn g\n",
    );
    write(
        d.path(),
        "c.cpp",
        "// TODO: cpp\nint f(int x) { return x; }\n",
    );
    write(d.path(), "d.py", "# TODO: py\ndef f(x):\n    return x\n");
    d
}

#[test]
fn agg14_5_luau_api_check_honours_lang_flag() {
    let d = luau_mixed_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["api-check", "--lang", "luau", &repo, "--format", "json"]);
    let findings = report
        .get("findings")
        .and_then(|v| v.as_array())
        .expect("findings array");
    // Pre-fix: scanned the .cpp/.py files too. Post-fix: only luau extensions.
    let bad_ext_count = findings
        .iter()
        .filter_map(|f| f.get("file").and_then(|v| v.as_str()))
        .filter(|p| !(p.ends_with(".lua") || p.ends_with(".luau")))
        .count();
    assert_eq!(
        bad_ext_count, 0,
        "expected zero non-lua/luau files when --lang luau, got {bad_ext_count} bad-ext findings"
    );
    // `files_scanned` tells the filter apart even when no finding is raised: with
    // `--lang luau` one luau file is scanned, without it every file is.
    let scanned = report
        .get("files_scanned")
        .and_then(|v| v.as_u64())
        .expect("files_scanned");
    assert_eq!(
        scanned, 1,
        "--lang luau must scan only the .luau file: {report}"
    );
    let unfiltered = run_json(&["api-check", &repo, "--format", "json"]);
    assert!(
        unfiltered
            .get("files_scanned")
            .and_then(|v| v.as_u64())
            .is_some_and(|n| n > scanned),
        "without --lang more files are scanned (the fixture must tell the flag apart): {unfiltered}"
    );
}

#[test]
fn agg14_5_luau_debt_emits_language_field() {
    let d = luau_mixed_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["debt", "--lang", "luau", &repo, "--format", "json"]);
    let language = report
        .get("language")
        .and_then(|v| v.as_str())
        .expect("language field present");
    assert_eq!(language, "luau", "expected language=luau, got {language}");
    // Only the .luau file is scanned: its TODO is the one issue.
    let issues = report
        .get("issues")
        .and_then(|v| v.as_array())
        .expect("issues array");
    assert!(
        !issues.is_empty(),
        "the TODO in the .luau file must be reported: {report}"
    );
    assert!(
        issues.iter().all(|i| i
            .get("file")
            .and_then(|f| f.as_str())
            .is_some_and(|f| f.ends_with(".luau"))),
        "--lang luau must only scan .luau files: {report}"
    );
}

// AGG14-5 non-regression — debt without --lang on a python tree still works.
#[test]
fn agg14_5_debt_no_lang_does_not_break_python_run() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "m.py",
        "# TODO: fix this\n# FIXME: and this\ndef f(x):\n    if x:\n        if x > 1:\n            return 1\n    return 0\n",
    );
    let repo = d.path().display().to_string();
    let report = run_json(&["debt", &repo, "--format", "json"]);
    // Without --lang the language field is null but the run completes and
    // total_minutes > 0.
    let total_min = report
        .pointer("/summary/total_minutes")
        .and_then(|v| v.as_u64())
        .expect("summary.total_minutes");
    assert!(
        total_min > 0,
        "expected > 0 debt minutes without --lang, got {total_min}"
    );
}

// AGG14-5 non-regression — api-check on python with --lang python still works.
#[test]
fn agg14_5_api_check_python_no_lang_still_works() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "m.py", "def f(x):\n    return x\n");
    let repo = d.path().display().to_string();
    let report = run_json(&["api-check", "--lang", "python", &repo, "--format", "json"]);
    // The report must be well formed under --lang python and must have scanned
    // the python file.
    assert!(
        report.get("findings").is_some(),
        "findings field should exist: {report}"
    );
    assert_eq!(
        report.get("files_scanned").and_then(|v| v.as_u64()),
        Some(1),
        "the python file must be scanned: {report}"
    );
}

// ============================================================================
// AGG14-6 — definition with col=1 (keyword) resolves the actual symbol
// ============================================================================

/// `definition <file> <line> <col>` as JSON: (exit code, stdout, stderr).
fn definition_at(path: &str, line: &str, col: &str) -> (i32, String, String) {
    run_status(&["definition", path, line, col, "--format", "json"])
}

/// Run `definition` at col 1 of `line` and return the resolved symbol name.
fn definition_name_at_col1(path: &str, line: &str, lang: &str) -> String {
    let (code, stdout, stderr) = definition_at(path, line, "1");
    assert_eq!(
        code, 0,
        "{lang} col=1 keyword skip should succeed, got code {code}\nstdout: {stdout}\nstderr: {stderr}"
    );
    let report: Value = serde_json::from_str(&stdout).expect("valid JSON");
    report
        .pointer("/symbol/name")
        .and_then(|v| v.as_str())
        .expect("symbol.name")
        .to_string()
}

#[test]
fn agg14_6_definition_lua_col1_skips_function_keyword() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "files.lua",
        "local m = {}\n\nfunction m.reset()\n  return 1\nend\n\nreturn m\n",
    );
    let name = definition_name_at_col1(&path, "3", "lua");
    assert_ne!(
        name, "function",
        "must not return the 'function' keyword as the resolved symbol"
    );
    // Post-fix: returns "reset" (trailing segment of m.reset). Accept any of:
    // reset, m.reset, m. Reject "function".
    assert!(
        !is_keyword(&name),
        "resolved name should not be a keyword, got {name}"
    );
}

#[test]
fn agg14_6_definition_go_col1_skips_func_keyword() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "router.go",
        "package main\n\nfunc (r *Router) Lookup(path string) int {\n\treturn 1\n}\n",
    );
    let name = definition_name_at_col1(&path, "3", "go");
    assert_ne!(name, "func", "must not return the 'func' keyword");
    assert!(
        !is_keyword(&name),
        "resolved name should not be a keyword, got {name}"
    );
}

#[test]
fn agg14_6_definition_rust_col1_skips_fn_keyword() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "main.rs",
        "use std::io;\n\npub fn run_it(x: i32) -> i32 {\n    x + 1\n}\n",
    );
    let name = definition_name_at_col1(&path, "3", "rust");
    assert_ne!(name, "fn", "must not return the 'fn' keyword");
    assert_ne!(name, "pub", "must not return the 'pub' keyword");
    assert!(
        !is_keyword(&name),
        "resolved name should not be a keyword, got {name}"
    );
}

#[test]
fn agg14_6_definition_python_col1_skips_def_keyword() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "app.py",
        "import os\n\n\ndef _make_timedelta(value):\n    return value\n",
    );
    let name = definition_name_at_col1(&path, "4", "python");
    assert_ne!(name, "def", "must not return the 'def' keyword");
    assert!(
        !is_keyword(&name),
        "resolved name should not be a keyword, got {name}"
    );
}

#[test]
fn agg14_6_definition_ts_col1_skips_export_keyword() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "emitter.ts",
        "export function buildEmitter(x: number): number {\n  return x + 1;\n}\n",
    );
    let name = definition_name_at_col1(&path, "1", "typescript");
    assert_ne!(name, "export", "must not return the 'export' keyword");
    assert_ne!(name, "function", "must not return the 'function' keyword");
    assert!(
        !is_keyword(&name),
        "resolved name should not be a keyword, got {name}"
    );
}

// AGG14-6 non-regression — col != 1 (already-on-identifier) still works.
#[test]
fn agg14_6_definition_col_not_1_still_works_lua() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "files.lua",
        "local m = {}\n\nfunction m.reset()\n  return 1\nend\n\nreturn m\n",
    );
    // Col 9 (1-indexed) is just before `m` in `function m.reset()`.
    let (code, stdout, stderr) = definition_at(&path, "3", "9");
    assert_eq!(code, 0, "col=9 should resolve cleanly\nstderr: {stderr}");
    let report: Value = serde_json::from_str(&stdout).expect("valid JSON");
    assert!(
        report.pointer("/symbol/name").is_some(),
        "non-keyword col should still resolve a symbol"
    );
}

#[test]
fn agg14_6_definition_col_not_1_still_works_python() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "app.py",
        "import os\n\n\ndef _make_timedelta(value):\n    return value\n",
    );
    // Col 5 (1-indexed) sits on the start of the function name in
    // `def _make_timedelta(...)` (after `def ` which is 4 chars).
    let (code, stdout, stderr) = definition_at(&path, "4", "5");
    assert_eq!(
        code, 0,
        "col=5 (on identifier) should resolve cleanly\nstderr: {stderr}"
    );
    let report: Value = serde_json::from_str(&stdout).expect("valid JSON");
    assert_eq!(
        report.pointer("/symbol/name").and_then(|v| v.as_str()),
        Some("_make_timedelta"),
        "{report}"
    );
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "fn" | "func"
            | "function"
            | "def"
            | "defp"
            | "let"
            | "var"
            | "const"
            | "class"
            | "struct"
            | "trait"
            | "interface"
            | "module"
            | "namespace"
            | "package"
            | "import"
            | "use"
            | "using"
            | "export"
            | "pub"
            | "public"
            | "private"
            | "static"
            | "final"
            | "abstract"
            | "override"
            | "async"
            | "return"
            | "if"
            | "else"
            | ""
    )
}

// ============================================================================
// AGG14-13 — lua references picks up cross-module alias callers
// ============================================================================

#[test]
fn agg14_13_lua_references_finds_cross_module_alias_callers() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "script/files.lua",
        "local m = {}\n\nfunction m.reset()\n  return 1\nend\n\nfunction m.open()\n  m.reset()\nend\n\nreturn m\n",
    );
    write(
        d.path(),
        "script/lclient.lua",
        "local files = require \"files\"\nlocal function init()\n  files.reset()\nend\nreturn init\n",
    );
    write(
        d.path(),
        "script/workspace/scope.lua",
        "local files = require \"files\"\nlocal function again()\n  files.reset()\nend\nreturn again\n",
    );
    let repo = d.path().display().to_string();
    let report = run_json(&["references", "m.reset", &repo, "--format", "json"]);
    let refs = report
        .get("references")
        .and_then(|v| v.as_array())
        .expect("references array");
    // Pre-fix: only same-module hits (script/files.lua). Post-fix: the
    // `files.reset()` call sites in the other modules too.
    let in_file = |suffix: &str| {
        refs.iter().any(|r| {
            r.get("file")
                .and_then(|v| v.as_str())
                .is_some_and(|p| p.ends_with(suffix))
        })
    };
    assert!(
        in_file("script/lclient.lua"),
        "expected the cross-module call in lclient.lua: {refs:?}"
    );
    assert!(
        in_file("script/workspace/scope.lua"),
        "expected the cross-module call in workspace/scope.lua: {refs:?}"
    );
    assert!(
        in_file("script/files.lua"),
        "the same-module hits must remain: {refs:?}"
    );
}

// ============================================================================
// AGG14-14 — swift explain callee file attribution prefers definition file
// ============================================================================

#[test]
fn agg14_14_swift_explain_callee_file_is_canonical_definition() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        "struct Heap {\n    var storage: [Int] = []\n\n    mutating func _heapify(_ n: Int) {\n        if n > 0 {\n            trickleDownMin(n)\n        } else {\n            trickleDownMax(n)\n        }\n    }\n\n    mutating func trickleDownMin(_ n: Int) {\n        storage.append(n)\n    }\n\n    mutating func trickleDownMax(_ n: Int) {\n        storage.append(-n)\n    }\n}\n",
    );
    // A test file that defines functions of the same names: the callee must not be
    // attributed to it.
    write(
        d.path(),
        "Tests/HeapTests/HeapTests.swift",
        "import XCTest\n\nfinal class HeapTests: XCTestCase {\n    func trickleDownMin() {\n        XCTAssertTrue(true)\n    }\n\n    func trickleDownMax() {\n        XCTAssertTrue(true)\n    }\n}\n",
    );
    let report = run_json(&["explain", &path, "Heap._heapify", "--format", "json"]);
    let callees = report
        .get("callees")
        .and_then(|v| v.as_array())
        .expect("callees array");
    let trickle: Vec<&Value> = callees
        .iter()
        .filter(|c| {
            c.get("name")
                .and_then(|v| v.as_str())
                .map(|n| n.contains("trickleDownMin") || n.contains("trickleDownMax"))
                .unwrap_or(false)
        })
        .collect();
    assert!(
        trickle.len() >= 2,
        "expected >= 2 trickleDown callees, got {}: {:?}",
        trickle.len(),
        callees
    );
    for c in trickle {
        let file = c.get("file").and_then(|v| v.as_str()).unwrap_or("");
        // Pre-fix: file = the Tests file (wrong).
        assert!(
            !file.contains("/Tests/") && !file.to_lowercase().contains("tests.swift"),
            "callee {} should not be attributed to a test file, got file={file}",
            c.get("name").and_then(|v| v.as_str()).unwrap_or("?")
        );
        assert!(
            file.contains("Heap+UnsafeHandle.swift"),
            "expected canonical Heap+UnsafeHandle.swift, got file={file} for callee={:?}",
            c
        );
    }
}

// ============================================================================
// AGG14-19 — js cognitive picks up CommonJS-assigned functions
// ============================================================================

#[test]
fn agg14_19_js_cognitive_resolves_commonjs_functions() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "lib/application.js",
        "var app = exports = module.exports = {};\n\napp.init = function init() {\n  if (this.settings) {\n    return 1;\n  }\n  return 0;\n};\n\napp.use = function use(fn) {\n  for (var i = 0; i < 3; i++) {\n    if (fn) {\n      return fn;\n    }\n  }\n  return null;\n};\n\napp.render = function render(name, options, callback) {\n  var done = callback;\n  if (typeof options === 'function') {\n    done = options;\n  }\n  return done;\n};\n\nfunction logerror(err) {\n  if (err) {\n    console.error(err);\n  }\n}\n",
    );
    let report = run_json(&["cognitive", &path, "--format", "json"]);
    let functions = report
        .get("functions")
        .and_then(|v| v.as_array())
        .expect("functions array");
    // Pre-fix: only the plain `function logerror` was found.
    assert!(
        functions.len() >= 4,
        "expected the 3 CommonJS functions and logerror, got {}",
        functions.len()
    );
    let names: Vec<&str> = functions
        .iter()
        .filter_map(|f| f.get("name").and_then(|v| v.as_str()))
        .collect();
    for needle in ["init", "use", "render", "logerror"] {
        assert!(
            names.iter().any(|n| n == &needle),
            "expected cognitive to include {needle}, got names={names:?}"
        );
    }
}

// AGG14-19 non-regression — cognitive on python and rust still work.
#[test]
fn agg14_19_cognitive_python_non_regression() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "app.py",
        "def a(x):\n    if x:\n        return 1\n    return 0\n\n\ndef b(x):\n    for i in range(x):\n        if i:\n            return i\n    return 0\n\n\ndef c(x):\n    return x\n",
    );
    let report = run_json(&["cognitive", &path, "--format", "json"]);
    let functions = report
        .get("functions")
        .and_then(|v| v.as_array())
        .expect("functions array");
    assert_eq!(
        functions.len(),
        3,
        "python cognitive should still find a, b and c: {report}"
    );
}

#[test]
fn agg14_19_cognitive_rust_non_regression() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "main.rs",
        "fn a(x: i32) -> i32 {\n    if x > 0 { 1 } else { 0 }\n}\n\nfn b(x: i32) -> i32 {\n    let mut t = 0;\n    for i in 0..x {\n        if i > 1 { t += i; }\n    }\n    t\n}\n\nfn main() {\n    println!(\"{}\", a(1) + b(2));\n}\n",
    );
    let report = run_json(&["cognitive", &path, "--format", "json"]);
    let functions = report
        .get("functions")
        .and_then(|v| v.as_array())
        .expect("functions array");
    assert_eq!(
        functions.len(),
        3,
        "rust cognitive should still find a, b and main: {report}"
    );
}
