//! explain-callers-cross-lang-v1 (P15.AGG15-1): regression where
//! `tldr explain <relative-file> <fn>` returned `callers=[]` when invoked
//! from inside a project root, even though `tldr impact` (using an
//! explicit path argument) returned the correct caller list. The root
//! cause lived in `explain_project_root`: with a relative input like
//! `lib/application.js`, `Path::parent` walks `["lib", ""]`, and the
//! empty-path component's `join("package.json")` falsely "exists"
//! because it resolves against CWD. `explain_project_root` then
//! returned the empty path, `build_project_call_graph` could not
//! discover any source files, and the cross-file caller enrichment
//! short-circuited to nothing.
//!
//! The relative-path tests run with `current_dir(<fixture>)` and pass a *relative*
//! file path to `tldr explain` to exercise the exact invocation pattern that
//! regressed. Non-regression tests cover the P13/P14 fixes that share the
//! explain/impact path.
//!
//! TRDD-2U7D9PNS: these tests used to read real repositories under `/tmp/repos` and
//! silently RETURNED when the clone was missing (a run counted them as passed), and
//! they ran the `target/release/tldr` binary, which a debug test run does not build.
//! Each now builds a small inline fixture in a temp folder and runs the binary cargo
//! built for this test run.

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn tldr_bin() -> std::path::PathBuf {
    assert_cmd::cargo::cargo_bin!("tldr").to_path_buf()
}

/// Write `content` to `<dir>/<rel>` (creating folders) and return the path as a string.
fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// Run tldr with explicit working directory so we can pass relative file paths from
/// inside the target repo (the exact invocation pattern that AGG15-1 regressed).
fn run_tldr_in(cwd: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(tldr_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to run tldr binary");
    let exit = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (exit, stdout)
}

fn run_tldr(args: &[&str]) -> (i32, String) {
    let out = Command::new(tldr_bin())
        .args(args)
        .output()
        .expect("failed to run tldr binary");
    let exit = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (exit, stdout)
}

/// Parse stdout as JSON; a parse failure is a test failure, not `null`.
fn parse_json(out: &str) -> serde_json::Value {
    serde_json::from_str(out)
        .map_err(|e| format!("not JSON ({e}): {out}"))
        .expect("JSON output")
}

// ============================================================================
// AGG15-1 JS: explain render via relative path
// ============================================================================

#[test]
fn js_explain_render_relative_path_callers_present() {
    let d = TempDir::new().expect("tempdir");
    // `package.json` in the working folder is what made the empty-path component
    // "exist" and the project root resolve to the empty path.
    write(d.path(), "package.json", "{\"name\":\"x\"}\n");
    write(
        d.path(),
        "lib/application.js",
        "var app = exports = module.exports = {};\n\napp.render = function render(name, options, callback) {\n  var done = callback;\n  if (typeof options === 'function') {\n    done = options;\n  }\n  return done;\n};\n",
    );
    write(
        d.path(),
        "lib/response.js",
        "var app = require('./application');\n\nvar res = module.exports = {};\n\nres.render = function render(view, options, callback) {\n  return app.render(view, options, callback);\n};\n\nres.send = function send(body) {\n  return res.render(body);\n};\n",
    );
    let (rc, out) = run_tldr_in(
        d.path(),
        &[
            "explain",
            "lib/application.js",
            "render",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callers = v["callers"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(
        callers >= 1,
        "js explain render: callers ({}) should be >= 1; AGG15-1 regression — \
         relative-path explain returned 0 callers because explain_project_root \
         resolved to empty path",
        callers
    );
}

// ============================================================================
// AGG15-1 Ruby: explain sanitize via relative path
// ============================================================================

#[test]
fn ruby_explain_sanitize_relative_path_callers_present() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "lib/rails/html/sanitizer.rb",
        "module Rails\n  module Html\n    class Sanitizer\n      def sanitize(html, options = {})\n        html.to_s\n      end\n    end\n  end\nend\n",
    );
    write(
        d.path(),
        "lib/rails/html/helper.rb",
        "require_relative 'sanitizer'\n\nmodule Rails\n  module Html\n    class Helper\n      def clean(text)\n        Sanitizer.new.sanitize(text)\n      end\n    end\n  end\nend\n",
    );
    let (rc, out) = run_tldr_in(
        d.path(),
        &[
            "explain",
            "lib/rails/html/sanitizer.rb",
            "sanitize",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callers = v["callers"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(
        callers >= 1,
        "ruby explain sanitize: callers ({}) should be >= 1; AGG15-1 regression",
        callers
    );
}

// ============================================================================
// AGG15-1 Swift: explain Heap._heapify via relative path
// AGG14-14 non-regression: callees must still attribute to the canonical
// definition file `Sources/HeapModule/Heap+UnsafeHandle.swift`.
// ============================================================================

#[test]
fn swift_explain_heapify_relative_path_callers_and_callee_files() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        "struct Heap {\n    var storage: [Int] = []\n\n    mutating func _heapify(_ n: Int) {\n        if n > 0 {\n            trickleDownMin(n)\n        } else {\n            trickleDownMax(n)\n        }\n    }\n\n    mutating func trickleDownMin(_ n: Int) {\n        storage.append(n)\n    }\n\n    mutating func trickleDownMax(_ n: Int) {\n        storage.append(-n)\n    }\n}\n",
    );
    write(
        d.path(),
        "Sources/HeapModule/Heap.swift",
        "extension Heap {\n    init(_ items: [Int]) {\n        self.init()\n        self._heapify(items.count)\n    }\n}\n",
    );
    write(
        d.path(),
        "Tests/HeapTests/HeapTests.swift",
        "import XCTest\n\nfinal class HeapTests: XCTestCase {\n    func trickleDownMin() {\n        XCTAssertTrue(true)\n    }\n\n    func trickleDownMax() {\n        XCTAssertTrue(true)\n    }\n}\n",
    );
    let (rc, out) = run_tldr_in(
        d.path(),
        &[
            "explain",
            "Sources/HeapModule/Heap+UnsafeHandle.swift",
            "Heap._heapify",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callers = v["callers"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(
        callers >= 1,
        "swift explain Heap._heapify: callers ({}) should be >= 1; AGG15-1 regression",
        callers
    );
    // P14-B AGG14-14 non-regression: at least one callee must attribute to the
    // canonical Heap+UnsafeHandle.swift definition file (not Tests/HeapTests/...).
    let callees = v["callees"].as_array().cloned().unwrap_or_default();
    let canonical_match = callees.iter().any(|c| {
        c["file"]
            .as_str()
            .map(|s| s.ends_with("Heap+UnsafeHandle.swift"))
            .unwrap_or(false)
    });
    assert!(
        canonical_match,
        "swift Heap._heapify: at least one callee must attribute to \
         Heap+UnsafeHandle.swift (P14-B AGG14-14 non-regression). Callees: {:?}",
        callees
    );
}

// ============================================================================
// Non-regression: csharp impact WriteToken caller_count == 2 (P14-B AGG14-4)
// ============================================================================

#[test]
fn csharp_impact_write_token_callers_two() {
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
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&["impact", "WriteToken", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr impact rc != 0; stdout={}", out);
    let v = parse_json(&out);
    // `tldr impact` emits `targets` as an object keyed by `<file>:<func>`,
    // not as an array. Sum caller_count across each target value.
    let total: u64 = v["targets"]
        .as_object()
        .map(|targets| {
            targets
                .values()
                .map(|t| t["caller_count"].as_u64().unwrap_or(0))
                .sum()
        })
        .unwrap_or(0);
    assert!(
        total >= 2,
        "csharp impact WriteToken: total caller_count ({}) should be >= 2 \
         (P14-B AGG14-4 non-regression)",
        total
    );
}

// ============================================================================
// Non-regression: java impact dedup (P14-B AGG14-1) — caller_count==1, single target
// ============================================================================

/// A java repository interface with one caller, `OwnerController.processFindForm`.
fn java_fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "src/OwnerRepository.java",
        "package demo;\n\npublic interface OwnerRepository {\n    java.util.List<String> findByLastName(String lastName, int page);\n}\n",
    );
    // The controller defines `findPaginatedForOwnersLastName` and calls it from
    // `processFindForm` (the shape of the original petclinic controller).
    write(
        d.path(),
        "src/OwnerController.java",
        "package demo;\n\nimport java.util.List;\n\npublic class OwnerController {\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String processFindForm(String lastName) {\n        List<String> results = findPaginatedForOwnersLastName(1, lastName);\n        return results.isEmpty() ? \"none\" : results.get(0);\n    }\n\n    private List<String> findPaginatedForOwnersLastName(int page, String lastName) {\n        return this.owners.findByLastName(lastName, page);\n    }\n}\n",
    );
    d
}

#[test]
fn java_impact_dedup_holds() {
    let d = java_fixture();
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&[
        "impact",
        "findPaginatedForOwnersLastName",
        &repo,
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "tldr impact rc != 0; stdout={}", out);
    let v = parse_json(&out);
    // `tldr impact` emits `targets` as an object keyed by `<file>:<func>`.
    let targets_map = v["targets"].as_object().cloned().unwrap_or_default();
    let targets = targets_map.len();
    let total: u64 = targets_map
        .values()
        .map(|t| t["caller_count"].as_u64().unwrap_or(0))
        .sum();
    assert!(
        targets >= 1,
        "java impact dedup: at least one target expected, got {}",
        targets
    );
    // One distinct caller (processFindForm): the call graph and the references
    // fallback name it differently and must be deduplicated to one.
    assert_eq!(
        total, 1,
        "java impact findPaginatedForOwnersLastName: caller_count ({}) should be exactly 1 \
         (P14-B AGG14-1 dedup non-regression)",
        total
    );
    // P14-B dedup: only one target entry (no fan-out per discovered file).
    assert_eq!(
        targets, 1,
        "java impact dedup regression: expected exactly 1 target, got {}",
        targets
    );
}

// ============================================================================
// Non-regression: java explain callers + caller.line>0 (P14-C AGG14-16)
// ============================================================================

#[test]
fn java_explain_caller_line_populated() {
    let d = java_fixture();
    let path = d
        .path()
        .join("src/OwnerController.java")
        .display()
        .to_string();
    let (rc, out) = run_tldr(&[
        "explain",
        &path,
        "findPaginatedForOwnersLastName",
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callers = v["callers"].as_array().cloned().unwrap_or_default();
    assert!(
        !callers.is_empty(),
        "java explain findPaginatedForOwnersLastName: callers should be non-empty"
    );
    let any_line_gt_zero = callers.iter().any(|c| c["line"].as_u64().unwrap_or(0) > 0);
    assert!(
        any_line_gt_zero,
        "java explain: at least one caller must have line > 0 \
         (P14-C AGG14-16 non-regression). Callers: {:?}",
        callers
    );
}

// ============================================================================
// Non-regression: lua m.open cross-module callers (P13-A AGG13-12)
// ============================================================================

#[test]
fn lua_explain_m_open_cross_module_callers() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "script/files.lua",
        "local m = {}\n\nfunction m.reset()\n  return 1\nend\n\nfunction m.open()\n  m.reset()\nend\n\nreturn m\n",
    );
    write(
        d.path(),
        "script/lclient.lua",
        "local files = require \"files\"\nlocal function a()\n  files.open()\nend\nlocal function b()\n  files.open()\nend\nreturn a\n",
    );
    write(
        d.path(),
        "script/workspace/scope.lua",
        "local files = require \"files\"\nlocal function c()\n  files.open()\nend\nreturn c\n",
    );
    let (rc, out) = run_tldr_in(
        d.path(),
        &["explain", "script/files.lua", "m.open", "--format", "json"],
    );
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callers = v["callers"].as_array().cloned().unwrap_or_default();
    // Three cross-module call sites in two other modules (a, b in lclient.lua and
    // c in workspace/scope.lua).
    assert!(
        callers.len() >= 3,
        "lua explain m.open: cross-module callers ({}) should be >= 3 \
         (P13-A AGG13-12 + P14-B AGG14-13 non-regression): {:?}",
        callers.len(),
        callers
    );
    assert!(
        callers.iter().all(|c| c["file"]
            .as_str()
            .is_some_and(|f| !f.ends_with("script/files.lua"))),
        "the callers are in other modules: {:?}",
        callers
    );
}

// ============================================================================
// Non-regression: python explain dedup (P12-A) — finalize_request returns
// deduped callers (no duplicate name+file pairs).
// ============================================================================

#[test]
fn python_explain_no_duplicate_callers() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "src/flask/app.py",
        "class Flask:\n    def finalize_request(self, rv, from_error_handler=False):\n        return rv\n\n    def full_dispatch_request(self):\n        rv = self.dispatch()\n        return self.finalize_request(rv)\n\n    def handle_user_exception(self, e):\n        return self.finalize_request(e, from_error_handler=True)\n\n    def dispatch(self):\n        return 1\n",
    );
    let (rc, out) = run_tldr_in(
        d.path(),
        &[
            "explain",
            "src/flask/app.py",
            "finalize_request",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callers = v["callers"].as_array().cloned().unwrap_or_default();
    let total = callers.len();
    let mut keys: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    for c in &callers {
        let name = c["name"].as_str().unwrap_or("").to_string();
        let file = c["file"].as_str().unwrap_or("").to_string();
        keys.insert((name, file));
    }
    assert!(
        total >= 2,
        "python explain finalize_request: callers ({}) should be >= 2",
        total
    );
    assert_eq!(
        total,
        keys.len(),
        "python explain dedup regression: {} callers but {} unique (name,file) keys \
         (P12-A AGG12-1 non-regression)",
        total,
        keys.len()
    );
}
