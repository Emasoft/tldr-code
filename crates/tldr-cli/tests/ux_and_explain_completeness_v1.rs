//! ux-and-explain-completeness-v1 — regression tests for the P12.AGG12 UX
//! milestone. TRDD-2U7D9PNS: these tests used to read real repos under `/tmp/repos` and
//! returned silently (counted as passed) when the clone was missing. Each now builds a
//! small inline fixture in a temp folder with the code shape the bug needed (numeric
//! thresholds scaled to the fixture) and runs the binary cargo built.
//!
//! Bugs covered:
//!
//! - **AGG12-1**: `tldr explain` callers were empty / phantom-duplicated /
//!   rejected dotted names across multiple languages. Fix:
//!   * Delegate function lookup to the canonical `function_finder`, which
//!     handles Lua dotted-name (`m.reset`), JS arrow / object-pair, etc.
//!   * Path-aware caller dedup so relative-vs-absolute path mismatches
//!     don't surface phantom duplicates.
//!   * Enrich callers via `find_references` for languages whose project
//!     call graph misses cross-file edges (notably C#).
//!
//! - **AGG12-13**: `tldr search` returned 0 results for queries whose
//!   tokens are all BM25 stopwords (`fn new`, `function`, `def `).
//!   Fix: literal-substring fallback when tokenization yields zero
//!   tokens.
//!
//! - **AGG12-15**: `tldr slice` returned a silent empty result for
//!   out-of-range criterion lines. Fix: emit a `LineOutsideFunction`
//!   diagnostic mirroring `tldr chop`.
//!
//! - **AGG12-16**: `tldr vuln` autodetect rejected 14 of 18 supported
//!   languages with "not yet supported by autodetect". Fix: extend
//!   `is_natively_analyzed` to cover every language the taint engine
//!   already routes.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

fn explain_json(file: &str, function: &str) -> Value {
    let out = tldr_cmd()
        .args(["explain", file, function, "--format", "json"])
        .output()
        .expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| {
            format!(
                "parse explain JSON for {}::{}: {}\nstdout: {}\nstderr: {}",
                file,
                function,
                e,
                stdout,
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .expect("explain JSON")
}

fn callers_count(report: &Value) -> usize {
    report
        .get("callers")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0)
}

/// Caller names of an explain report, in report order.
fn caller_names(report: &Value) -> Vec<String> {
    report
        .get("callers")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|c| c.get("name").and_then(|n| n.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

// =============================================================================
// AGG12-1: explain caller completeness across languages
// =============================================================================

#[test]
fn test_explain_typescript_callers_populated() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "src/build.ts",
        "export function emitFlavor(name: string): string {\n    return \"flavor:\" + name;\n}\n\nexport function emitAll(names: string[]): string[] {\n    return names.map((n) => emitFlavor(n));\n}\n\nexport function emitOne(name: string): string {\n    return emitFlavor(name);\n}\n",
    );
    put(
        d.path(),
        "src/index.ts",
        "import { emitFlavor } from \"./build\";\n\nexport function run(): string {\n    return emitFlavor(\"dom\");\n}\n",
    );
    let report = explain_json(&file, "emitFlavor");
    let count = callers_count(&report);
    assert_eq!(
        count, 3,
        "explain TS emitFlavor should report its 3 callers (emitOne, emitAll, \
         run; was {}). `tldr references emitFlavor` finds the call sites; \
         explain must mirror the call-graph view.",
        count
    );
}

#[test]
fn test_explain_java_callers_populated() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        "package demo;\n\nimport java.util.List;\n\npublic class OwnerController {\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String processFindForm(String lastName, int page) {\n        List<String> results = findPaginatedForOwnersLastName(page, lastName);\n        return results.isEmpty() ? \"none\" : \"list\";\n    }\n\n    private List<String> findPaginatedForOwnersLastName(int page, String lastName) {\n        return this.owners.findByLastNameStartingWith(lastName, page);\n    }\n}\n",
    );
    let report = explain_json(&file, "findPaginatedForOwnersLastName");
    let count = callers_count(&report);
    assert_eq!(
        count, 1,
        "explain Java findPaginatedForOwnersLastName should report its 1 caller (was {})",
        count
    );
    assert_eq!(
        caller_names(&report),
        vec!["OwnerController.processFindForm"]
    );
}

#[test]
fn test_explain_csharp_callers_populated() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "Src/Newtonsoft.Json.Bson/BsonBinaryWriter.cs",
        "namespace Demo\n{\n    public class BsonBinaryWriter\n    {\n        public void WriteToken(string token)\n        {\n        }\n\n        public void WriteEnd()\n        {\n            WriteToken(\"end\");\n        }\n    }\n}\n",
    );
    put(
        d.path(),
        "Src/Newtonsoft.Json.Bson/BsonDataWriter.cs",
        "namespace Demo\n{\n    public class BsonDataWriter\n    {\n        private readonly BsonBinaryWriter _writer;\n\n        public BsonDataWriter(BsonBinaryWriter writer)\n        {\n            _writer = writer;\n        }\n\n        public void Flush()\n        {\n            _writer.WriteToken(\"flush\");\n        }\n    }\n}\n",
    );
    let report = explain_json(&file, "WriteToken");
    let count = callers_count(&report);
    assert_eq!(
        count, 2,
        "explain C# WriteToken should report its 2 callers (was {}). \
         The references command finds calls in BsonBinaryWriter.cs \
         and BsonDataWriter.cs; explain must surface them too. The C# \
         project call graph misses these edges, so the \
         `enrich_with_references` path is the route that fixes them.",
        count
    );
    assert!(
        caller_names(&report)
            .iter()
            .any(|n| n == "BsonDataWriter.Flush"),
        "the cross-file field-typed caller must be listed: {}",
        report
    );
}

#[test]
fn test_explain_python_no_phantom_line_zero_callers() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "src/flask/cli.py",
        "import sys\n\n\ndef find_best_app(module):\n    for attr in (\"app\", \"application\"):\n        app = getattr(module, attr, None)\n        if app is not None:\n            return app\n    return None\n\n\ndef locate_app(name):\n    module = sys.modules.get(name)\n    return find_best_app(module)\n\n\ndef load_app(name):\n    app = locate_app(name)\n    if app is None:\n        app = find_best_app(sys.modules.get(name))\n    return app\n",
    );
    let report = explain_json(&file, "find_best_app");
    let callers = report
        .get("callers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        callers.len(),
        2,
        "explain Python find_best_app should have its 2 callers (locate_app, load_app), got {}",
        callers.len()
    );
    // No phantom line=0 entries — these came from project-graph rows
    // colliding with per-file walker rows due to relative-vs-absolute
    // path mismatch.
    let line_zero_count = callers
        .iter()
        .filter(|c| c.get("line").and_then(|v| v.as_u64()) == Some(0))
        .count();
    assert_eq!(
        line_zero_count, 0,
        "no caller entry should have line=0 — these are phantom \
         duplicates of an entry that already has the real line number. \
         Got: {:#?}",
        callers
    );
    // No duplicate (name, normalized-path) pairs.
    use std::collections::HashSet;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for c in &callers {
        let name = c
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        // Normalize: strip everything before the `flask/` folder so abs
        // and rel paths to the same file are treated as equivalent for
        // dedup.
        let mut path = c
            .get("file")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(idx) = path.find("flask/") {
            path = path[idx..].to_string();
        }
        assert!(
            seen.insert((name.clone(), path.clone())),
            "duplicate caller entry (name={}, normalized_path={}) — dedup \
             should treat absolute and relative paths to the same file \
             as equivalent.",
            name,
            path
        );
    }
}

#[test]
fn test_explain_lua_dotted_name_resolves() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "script/files.lua",
        "local m = {}\nlocal files = {}\n\nfunction m.open(uri)\n    files[uri] = { text = '', version = 0 }\n    return files[uri]\nend\n\nfunction m.reset()\n    files = {}\nend\n\nfunction m.count()\n    local n = 0\n    for _ in pairs(files) do\n        n = n + 1\n    end\n    return n\nend\n\nreturn m\n",
    );
    // Pre-fix: `tldr explain ... m.reset` exited with `Error: symbol
    // 'm.reset' not found`. Fix delegates to the canonical
    // function_finder which understands Lua's dot-indexed
    // `function m.reset()` syntax.
    let out = tldr_cmd()
        .args(["explain", &file, "m.reset", "--format", "json"])
        .output()
        .expect("spawn tldr");
    assert!(
        out.status.success(),
        "explain m.reset should succeed, got status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("explain JSON");
    let function = report
        .get("function")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert_eq!(
        function, "m.reset",
        "report should preserve the qualified name 'm.reset' as the function field"
    );
}

#[test]
fn test_explain_rust_callers_unchanged() {
    // Regression guard: rust callers have always worked, ensure the
    // milestone changes don't break that.
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "crates/ignore/src/walk.rs",
        "use std::path::Path;\n\npub fn check_symlink_loop(path: &Path) -> bool {\n    path.to_str().map(|s| s.contains(\"loop\")).unwrap_or(false)\n}\n\npub fn walk_entry(path: &Path) -> bool {\n    check_symlink_loop(path)\n}\n\npub fn walk_all(paths: &[&Path]) -> usize {\n    paths.iter().filter(|p| check_symlink_loop(p)).count()\n}\n",
    );
    let report = explain_json(&file, "check_symlink_loop");
    let count = callers_count(&report);
    // Pre-existing baseline: at least 1 caller present (both callers here).
    assert_eq!(
        count, 2,
        "explain rust check_symlink_loop should report its 2 callers (was {})",
        count
    );
}

#[test]
fn test_explain_go_callers_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "path.go",
        "package httprouter\n\nfunc CleanPath(p string) string {\n\tif p == \"\" {\n\t\treturn \"/\"\n\t}\n\treturn p\n}\n",
    );
    put(
        d.path(),
        "router.go",
        "package httprouter\n\nfunc Handle(p string) string {\n\treturn CleanPath(p)\n}\n",
    );
    let report = explain_json(&file, "CleanPath");
    let count = callers_count(&report);
    assert_eq!(
        count, 1,
        "explain Go CleanPath should report its 1 caller (was {})",
        count
    );
}

// =============================================================================
// AGG12-13: BM25 short-token literal fallback
// =============================================================================

#[test]
fn test_search_short_tokens_return_results() {
    let d = TempDir::new().expect("tempdir");
    for (name, ty) in [("a", "A"), ("b", "B"), ("lib", "Walker")] {
        put(
            d.path(),
            &format!("crates/ignore/src/{name}.rs"),
            &format!("pub struct {ty};\nimpl {ty} {{\n    pub fn new() -> {ty} {{ {ty} }}\n}}\n"),
        );
    }
    let repo = d.path().display().to_string();
    // Pre-fix: BM25 tokenizer dropped both `fn` and `new` as stopwords,
    // leaving zero query tokens, returning zero results.
    let out = tldr_cmd()
        .args(["search", "fn new", &repo, "--format", "json"])
        .output()
        .expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let report: Value = serde_json::from_str(&stdout).expect("search JSON");
    let total = report
        .get("total_results")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert_eq!(
        total, 3,
        "`tldr search 'fn new'` should return the 3 `fn new` functions via \
         the literal-fallback path (was {}). The literal substring `fn new` \
         appears in each of the 3 fixture files.",
        total
    );
    // Mode prefix should reflect the fallback so consumers can see it.
    let mode = report
        .get("search_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert!(
        mode.contains("literal-fallback") || mode.contains("regex"),
        "search_mode should reflect literal fallback when query tokens \
         are all stopwords, got '{}'",
        mode
    );
}

// =============================================================================
// AGG12-15: slice OOR diagnostic
// =============================================================================

#[test]
fn test_slice_out_of_range_diagnostic() {
    let d = TempDir::new().expect("tempdir");
    // 20 filler lines put `sdsnew` at lines 23-27.
    let mut src = String::new();
    for i in 1..=20 {
        src.push_str(&format!("/* filler line {i} */\n"));
    }
    src.push_str("typedef char *sds;\n\nsds sdsnew(const char *init) {\n    size_t initlen = (init == 0) ? 0 : strlen(init);\n    sds s = sdsnewlen(init, initlen);\n    return s;\n}\n\nsds sdsempty(void) {\n    return sdsnew(\"\");\n}\n");
    let file = put(d.path(), "sds.c", &src);
    // sdsnew lives at lines 23-27. Line 10 is OUTSIDE — slice should
    // emit a diagnostic, not silently return lines=[].
    let out = tldr_cmd()
        .args(["slice", &file, "sdsnew", "10", "--format", "json"])
        .output()
        .expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let report: Value = serde_json::from_str(&stdout).expect("slice JSON");
    let lines = report
        .get("lines")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(lines, 0, "slice should be empty for OOR criterion line");
    let explanation = report
        .get("explanation")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert!(
        explanation.contains("outside function") && explanation.contains("sdsnew"),
        "slice should emit a 'line N is outside function ...' diagnostic \
         when the criterion line falls outside the resolved bounds. Got: '{}'",
        explanation
    );
    // Control on the same file: a line INSIDE sdsnew gives a real slice, so the
    // function was resolved and the empty answer above is the diagnostic's doing.
    let out = tldr_cmd()
        .args(["slice", &file, "sdsnew", "25", "--format", "json"])
        .output()
        .expect("spawn tldr");
    let inside: Value = serde_json::from_slice(&out.stdout).expect("slice JSON");
    assert_eq!(
        inside["lines"].as_array().map(|a| a.len()),
        Some(3),
        "slice of line 25 inside sdsnew must hold 3 lines; got {}",
        inside
    );
}

// =============================================================================
// AGG12-16: vuln autodetect covers all 18 langs
// =============================================================================

/// `tldr vuln <repo> --format json` with no `--lang`: must succeed, never say the
/// language is "not yet supported by autodetect", and scan `files` files.
fn assert_vuln_autodetect(repo: &str, lang: &str, files: u64) {
    let out = tldr_cmd()
        .args(["vuln", repo, "--format", "json"])
        .output()
        .expect("spawn tldr");
    assert!(
        out.status.success(),
        "vuln --format json should succeed on a {} tree without --lang. \
         status={:?}\nstderr={}",
        lang,
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("not yet supported by autodetect"),
        "autodetect should accept {}; got error: {}",
        lang,
        stderr
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("vuln JSON");
    assert_eq!(
        report["files_scanned"].as_u64(),
        Some(files),
        "vuln must have scanned the {} fixture file(s); got {}",
        lang,
        report
    );
}

#[test]
fn test_vuln_autodetect_covers_ruby() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "lib/sanitizer.rb",
        "require 'cgi'\n\nclass Sanitizer\n  def sanitize(html)\n    CGI.escapeHTML(html)\n  end\n\n  def run(params)\n    eval(params[:code])\n  end\nend\n",
    );
    assert_vuln_autodetect(&d.path().display().to_string(), "ruby", 1);
}

#[test]
fn test_vuln_autodetect_covers_csharp() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "Src/BsonBinaryWriter.cs",
        "namespace Demo\n{\n    public class BsonBinaryWriter\n    {\n        public void WriteToken(string token)\n        {\n        }\n    }\n}\n",
    );
    put(
        d.path(),
        "Src/BsonDataWriter.cs",
        "namespace Demo\n{\n    public class BsonDataWriter\n    {\n        private readonly BsonBinaryWriter _writer;\n\n        public void Flush()\n        {\n            _writer.WriteToken(\"flush\");\n        }\n    }\n}\n",
    );
    assert_vuln_autodetect(&d.path().display().to_string(), "csharp", 2);
}

#[test]
fn test_vuln_autodetect_covers_kotlin() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/Datetime.kt",
        "package demo\n\nclass Parser {\n    fun parse(text: String): Int {\n        return Runtime.getRuntime().exec(text).exitValue()\n    }\n}\n",
    );
    assert_vuln_autodetect(&d.path().display().to_string(), "kotlin", 1);
}
