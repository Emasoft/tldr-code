//! language-adapter-fixes-v1 — regression tests for the P13.AGG13 (round B)
//! milestone.
//!
//! Bugs covered:
//!
//! - **AGG13-3** (HIGH, P12 regression): JS `tldr resources <file> <fn>`
//!   and `tldr contracts <file> <fn>` returned
//!   `"Error: function 'fn' not found"` for CommonJS-style assignments
//!   (`app.foo = function foo() {}`) even though `tldr explain`,
//!   `tldr definition`, and the AST extractor all see the function. Fix:
//!   extend the per-command AST resolver (`find_function_recursive` in
//!   `commands/patterns/resources.rs` and `commands/contracts/contracts.rs`)
//!   to recognise the same `assignment_expression` and object-literal
//!   `pair` cases that `commands/remaining/explain.rs` already handled
//!   in P12.AGG12-7.
//!
//! - **AGG13-4** (MED): C# `tldr impact <fn>` returned `caller_count: 0`
//!   for a function whose call sites flow through field-typed receivers
//!   (`_writer.WriteToken(...)` where `_writer` is a private field). The
//!   call-graph builder did not emit those edges, but `tldr explain` and
//!   `tldr references` did find them via the references fallback. Fix:
//!   mirror `enrich_with_references` (P12.AGG12-1) inside `impact`'s CLI
//!   wrapper so it agrees with explain/references on the same function.
//!
//! - **AGG13-5** (MED): `tldr context <file>:<func>` returned
//!   `"Error: Function not found"` even though the bare-name form
//!   (`tldr context <func>` from inside the project) worked. Fix:
//!   * Parse `<file>:<func>` in the context CLI when the LHS resolves
//!     to an existing file on disk; treat the RHS as `entry` and inject
//!     the file as a `--file` filter.
//!   * Auto-derive the project root from the file's enclosing directory
//!     when no explicit project path was supplied.
//!   * Also fix `find_function_in_graph` and `scan_project_for_function`
//!     in `tldr-core` to compare canonical absolute paths so an absolute
//!     `--file` filter matches a relative call-graph file path.
//!
//! - **AGG13-10** (MED): `tldr clones <path> --lang luau` silently
//!   ignored the global `-l/--lang` flag and fell through to autodetect
//!   (which picked `cpp` for the luau-luau corpus because that's the
//!   majority extension). Fix: route `cli.lang` into `ClonesArgs::run`
//!   and merge it into `ClonesOptions.language` when no `--language`
//!   override is set.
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

/// Express-style CommonJS module: `app.init`, `app.render` assigned function expressions.
const APPLICATION_JS: &str = "var app = exports = module.exports = {};\n\napp.init = function init() {\n  if (this.settings) {\n    return 1;\n  }\n  return 0;\n};\n\napp.use = function use(fn) {\n  for (var i = 0; i < 3; i++) {\n    if (fn) {\n      return fn;\n    }\n  }\n  return null;\n};\n\napp.render = function render(name, options, callback) {\n  var done = callback;\n  if (typeof options === 'function') {\n    done = options;\n  }\n  return done;\n};\n\nfunction logerror(err) {\n  if (err) {\n    console.error(err);\n  }\n}\n";

// =============================================================================
// AGG13-3: JS resources/contracts CommonJS function-expression assignments
// =============================================================================

/// `tldr resources <file> render` MUST resolve the function and emit a non-error JSON
/// document. Pre-fix it returned `"Error: function 'render' not found"`.
#[test]
fn agg13_3_js_resources_finds_commonjs_assigned_render() {
    let d = TempDir::new().expect("tempdir");
    let path = write(d.path(), "lib/application.js", APPLICATION_JS);
    let report = run_json(&["resources", &path, "render", "--format", "json"]);
    // Fields the schema guarantees once the resolver succeeds.
    assert_eq!(report["function"], "render");
    assert_eq!(report["language"], "javascript");
    // resources MUST surface the analysis arrays even when empty — their PRESENCE
    // confirms the resolver path executed.
    assert!(
        report.get("leaks").is_some(),
        "expected leaks array, got: {report}"
    );
}

/// Same fix, sibling command. Pre-fix `tldr contracts <file> render` also returned
/// `"Error: function 'render' not found"`.
#[test]
fn agg13_3_js_contracts_finds_commonjs_assigned_render() {
    let d = TempDir::new().expect("tempdir");
    let path = write(d.path(), "lib/application.js", APPLICATION_JS);
    let report = run_json(&["contracts", &path, "render", "--format", "json"]);
    assert_eq!(report["function"], "render");
    // Pre/post/inv arrays are present (may be empty) once the resolver succeeds.
    assert!(report.get("preconditions").is_some());
    assert!(report.get("postconditions").is_some());
}

/// Coverage for a second CommonJS-assigned name (`init`), so the fix cannot be an
/// accidental specific-name match.
#[test]
fn agg13_3_js_resources_finds_commonjs_assigned_init() {
    let d = TempDir::new().expect("tempdir");
    let path = write(d.path(), "lib/application.js", APPLICATION_JS);
    let report = run_json(&["resources", &path, "init", "--format", "json"]);
    assert_eq!(report["function"], "init");
    assert_eq!(report["language"], "javascript");
}

// =============================================================================
// AGG13-4: C# impact returns caller_count > 0 for field-typed dispatch
// =============================================================================

/// `BsonBinaryWriter.WriteToken` is called through a private field-typed receiver
/// (`_writer.WriteToken(t)`) in another class; `WriteToken` calls `WriteTokenInternal`,
/// which recurses on itself.
fn csharp_bson_fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "Src/BsonBinaryWriter.cs",
        "namespace Demo\n{\n    public class BsonBinaryWriter\n    {\n        public void WriteToken(BsonToken t)\n        {\n            WriteTokenInternal(t);\n        }\n\n        private void WriteTokenInternal(BsonToken t)\n        {\n            foreach (var p in t.Children)\n            {\n                WriteTokenInternal(p);\n            }\n        }\n    }\n}\n",
    );
    write(
        d.path(),
        "Src/BsonDataWriter.cs",
        "namespace Demo\n{\n    public class BsonDataWriter\n    {\n        private readonly BsonBinaryWriter _writer;\n\n        public BsonDataWriter(BsonBinaryWriter writer)\n        {\n            _writer = writer;\n        }\n\n        public void WriteEnd(BsonToken t)\n        {\n            _writer.WriteToken(t);\n        }\n    }\n}\n",
    );
    write(
        d.path(),
        "Src/Reader.cs",
        "namespace Demo\n{\n    public class Reader\n    {\n        public int ReadElementAsync()\n        {\n            return 1;\n        }\n\n        public int ReadAsync()\n        {\n            return ReadElementAsync();\n        }\n\n        public int ReadStringAsync()\n        {\n            return ReadElementAsync() + 1;\n        }\n    }\n}\n",
    );
    d
}

fn max_caller_count(report: &Value) -> u64 {
    report["targets"]
        .as_object()
        .expect("targets object on impact report")
        .values()
        .map(|t| t["caller_count"].as_u64().unwrap_or(0))
        .max()
        .unwrap_or(0)
}

/// `tldr impact WriteToken` MUST return at least one caller (WriteEnd, through the
/// field-typed receiver). Pre-fix it returned `caller_count: 0` and `note: "Entry
/// point - no callers found"`.
#[test]
fn agg13_4_csharp_impact_writetoken_has_callers_via_references_fallback() {
    let d = csharp_bson_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["impact", "WriteToken", &repo, "--format", "json"]);
    let targets = report["targets"]
        .as_object()
        .expect("targets object on impact report");
    assert!(!targets.is_empty(), "expected at least 1 target: {report}");
    let max_callers = max_caller_count(&report);
    assert!(
        max_callers >= 1,
        "expected ≥1 caller for WriteToken, got {max_callers}: {report}"
    );
}

/// Sibling check: `WriteTokenInternal` also has callers (`WriteToken` and its own
/// recursion). Asserts the enrichment is not single-shot.
#[test]
fn agg13_4_csharp_impact_writetokeninternal_has_callers() {
    let d = csharp_bson_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["impact", "WriteTokenInternal", &repo, "--format", "json"]);
    let max_callers = max_caller_count(&report);
    assert!(
        max_callers >= 1,
        "expected ≥1 caller for WriteTokenInternal, got {max_callers}: {report}"
    );
}

/// Non-regression: a function whose call graph already produced edges MUST keep its
/// existing caller count and not double-count the references enrichment.
/// `ReadElementAsync` has two direct callers (`ReadAsync`, `ReadStringAsync`).
#[test]
fn agg13_4_csharp_impact_known_good_function_unchanged() {
    let d = csharp_bson_fixture();
    let repo = d.path().display().to_string();
    let report = run_json(&["impact", "ReadElementAsync", &repo, "--format", "json"]);
    let max_callers = max_caller_count(&report);
    // Post-fix may be ≥2 once references enrichment also picks up the same call
    // site, but MUST not be < 2.
    assert!(
        max_callers >= 2,
        "expected ≥2 callers for ReadElementAsync, got {max_callers}: {report}"
    );
}

// =============================================================================
// AGG13-5: context <file>:<func> shorthand
// =============================================================================

/// `tldr context <abs-file>:<func>` MUST resolve the function. Pre-fix it returned
/// `"Error: Function not found"` with a "did you mean: render" hint.
#[test]
fn agg13_5_context_file_func_shorthand_js() {
    let d = TempDir::new().expect("tempdir");
    let path = write(d.path(), "lib/application.js", APPLICATION_JS);
    let report = run_json(&["context", &format!("{path}:render"), "--format", "json"]);
    assert_eq!(report["entry_point"], "render");
    let funcs = report["functions"]
        .as_array()
        .expect("functions array on context report");
    assert!(
        !funcs.is_empty(),
        "expected ≥1 function in context: {report}"
    );
}

/// Multi-language coverage: same shorthand on a python file. Confirms the parsing and
/// project-root inference work for non-JS too.
#[test]
fn agg13_5_context_file_func_shorthand_python() {
    let d = TempDir::new().expect("tempdir");
    let path = write(
        d.path(),
        "py/app.py",
        "class Flask:\n    def run(self, host=None):\n        return self.serve(host)\n\n    def serve(self, host):\n        return host\n",
    );
    let report = run_json(&["context", &format!("{path}:run"), "--format", "json"]);
    assert_eq!(report["entry_point"], "run");
    let funcs = report["functions"]
        .as_array()
        .expect("functions array on context report");
    assert!(
        !funcs.is_empty(),
        "expected ≥1 function in context: {report}"
    );
}

/// Non-regression: bare-name form (legacy) must still work with an explicit project
/// path. Asserts the file:func parser only triggers when the LHS is an actual file.
#[test]
fn agg13_5_context_bare_name_still_works() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "lib/application.js", APPLICATION_JS);
    let repo = d.path().display().to_string();
    let out = tldr_cmd()
        .args(["context", "render", &repo, "--format", "json"])
        .output()
        .expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let report: Value = serde_json::from_str(&stdout)
        .map_err(|e| format!("parse JSON: {e}\n{stdout}"))
        .expect("JSON output");
    assert_eq!(report["entry_point"], "render");
}

/// Negative test: a string that LOOKS like file:func but whose LHS does not exist as a
/// file MUST NOT be re-parsed — it falls through to the legacy bare-name path so
/// genuine names like Rust `mod::fn` or C++ `Class::method` still parse. The error
/// message confirms the original token (with the colon) was treated as the function
/// name.
#[test]
fn agg13_5_context_non_file_colon_falls_through_to_bare_name() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "lib/application.js", APPLICATION_JS);
    let repo = d.path().display().to_string();
    let out = tldr_cmd()
        .args([
            "context",
            "/nonexistent/path.js:foo",
            &repo,
            "--format",
            "json",
        ])
        .output()
        .expect("spawn tldr");
    assert!(
        !out.status.success(),
        "a function that does not exist must fail, not succeed"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let combined = format!("{stdout}{stderr}");
    // The error MUST mention the original literal — confirming we did not silently
    // strip the path half.
    assert!(
        combined.contains("/nonexistent/path.js:foo"),
        "expected error to reference the literal entry, got: {combined}"
    );
}

// =============================================================================
// AGG13-10: clones honors global --lang flag
// =============================================================================

/// `count` near-identical functions in files `<prefix><n>.<ext>`, so `clones` finds a
/// clone pair in them. `body` formats one file for index `n`.
fn clone_files(dir: &Path, prefix: &str, ext: &str, count: usize, body: &dyn Fn(usize) -> String) {
    for n in 1..=count {
        write(dir, &format!("{prefix}{n}.{ext}"), &body(n));
    }
}

fn luau_body(n: usize) -> String {
    format!(
        "local function f{n}(a, b)\n  local s = 0\n  for i = 1, a do\n    s = s + i * b\n  end\n  return s\nend\nreturn f{n}\n"
    )
}

fn cpp_body(n: usize) -> String {
    format!(
        "int g{n}(int a, int b) {{\n  int s = 0;\n  for (int i = 0; i < a; i++) {{\n    s += i * b;\n  }}\n  return s;\n}}\n"
    )
}

fn rust_body(n: usize) -> String {
    format!(
        "fn h{n}(a: i32, b: i32) -> i32 {{\n    let mut s = 0;\n    for i in 0..a {{\n        s += i * b;\n    }}\n    s\n}}\n"
    )
}

/// A corpus whose majority extension is cpp, with a few luau and rust files.
fn mixed_clone_corpus() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    clone_files(d.path(), "m", "luau", 3, &luau_body);
    clone_files(d.path(), "c", "cpp", 6, &cpp_body);
    clone_files(d.path(), "r", "rs", 3, &rust_body);
    d
}

/// `tldr clones <path> --lang luau` MUST report `language: "luau"`. Pre-fix the global
/// `-l/--lang` flag was discarded by the dispatcher and the autodetect picked `cpp`
/// (the majority extension).
#[test]
fn agg13_10_clones_honors_global_lang_luau() {
    let d = mixed_clone_corpus();
    let repo = d.path().display().to_string();
    let report = run_json(&["clones", &repo, "--lang", "luau", "--format", "json"]);
    assert_eq!(
        report["language"], "luau",
        "expected language=luau, got: {}",
        report["language"]
    );
    // The fixture must tell the flag apart from autodetection.
    let auto = run_json(&["clones", &repo, "--format", "json"]);
    assert_eq!(
        auto["language"], "cpp",
        "the fixture's autodetected language must differ from luau: {auto}"
    );
}

/// Non-regression: the local `--language` flag still wins (and pre-fix it always
/// worked).
#[test]
fn agg13_10_clones_local_language_flag_still_works() {
    let d = mixed_clone_corpus();
    let repo = d.path().display().to_string();
    let report = run_json(&["clones", &repo, "--language", "luau", "--format", "json"]);
    assert_eq!(report["language"], "luau");
}

/// Non-regression: bare invocation (no language flag at all) still autodetects. For a
/// JS-only corpus this is `javascript`.
#[test]
fn agg13_10_clones_autodetect_unchanged() {
    let d = TempDir::new().expect("tempdir");
    clone_files(d.path(), "lib", "js", 3, &|n| {
        format!(
            "function f{n}(a, b) {{\n  var s = 0;\n  for (var i = 0; i < a; i++) {{\n    s += i * b;\n  }}\n  return s;\n}}\n"
        )
    });
    let repo = d.path().display().to_string();
    let report = run_json(&["clones", &repo, "--format", "json"]);
    assert_eq!(report["language"], "javascript");
}

/// Cross-language: --lang on a different language (rust) also works — confirms the fix
/// is generic, not luau-specific.
#[test]
fn agg13_10_clones_honors_global_lang_rust() {
    let d = mixed_clone_corpus();
    let repo = d.path().display().to_string();
    let report = run_json(&["clones", &repo, "--lang", "rust", "--format", "json"]);
    assert_eq!(report["language"], "rust");
}
