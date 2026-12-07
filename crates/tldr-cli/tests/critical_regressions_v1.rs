//! critical-regressions-v1 — regression tests for the P13.AGG13 milestone.
//!
//! TRDD-2U7D9PNS: these tests used to read upstream clones under `/tmp/repos/<repo>` and
//! silently RETURNED when a clone was missing. Each now builds a small inline fixture in
//! a temp folder with the code shape the bug needed (numeric thresholds scaled to the
//! fixture) and runs the binary cargo built; none depends on a clone.
//!
//! Bugs covered:
//!
//! - **AGG13-1** (P12 regression, HIGH): `tldr specs --from-tests` returned
//!   `total_specs: 0` for go/java/php test files even though
//!   `test_functions_scanned > 0`. Fix:
//!   * Extend the generic assertion-call walker to recognise PHP-specific
//!     call-shaped node kinds (`member_call_expression`,
//!     `function_call_expression`, `scoped_call_expression`,
//!     `nullsafe_member_call_expression`).
//!   * Add a Go-specific harvester for the
//!     `if cond { t.Errorf/Fatal/Fail(...) }` idiom (Go has no
//!     `assertEquals`-shaped helper).
//!
//! - **AGG13-2** (P12 regression, HIGH): Swift `tldr explain` reported
//!   empty callers for methods defined in `extension Heap { ... }` /
//!   nested-type extension bodies because the call-graph builder
//!   attributed the function's `dst_file` to the canonical `Heap.swift`
//!   file rather than the extension's actual source file. The strict
//!   `paths_equivalent` filter then dropped every real caller. Fix:
//!   confirm the function truly exists in the user-supplied file via AST
//!   scan; when so, accept callers from any homonym target.
//!
//! - **AGG13-7** (MED, elevated): `tldr verify` reported
//!   `sub_results.specs.error: "No test directory found"` on Maven /
//!   Gradle / MSBuild projects because `find_test_dirs` only probed
//!   top-level `tests/` and `test/`. Fix: extend discovery to cover
//!   `src/test/{java,kotlin,scala,groovy,resources}` plus `*Tests/`,
//!   `*.Tests/`, `Src/*Tests/` (MSBuild C#).
//!
//! - **AGG13-12** (LOW, partial regression): Lua `tldr explain` missed
//!   cross-module-alias callers for some functions (`m.open` had 0
//!   callers despite real `files.open(...)` call sites in
//!   `provider.lua` and `check_worker.lua`). Fix: in the references
//!   enrichment phase, when the requested function is `<receiver>.<X>`
//!   and the language is Lua/Luau, also query references for the bare
//!   name `X` and accept Call hits whose context contains
//!   `\.<X>(` (i.e. an alias-prefixed invocation).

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

fn callers_count(report: &Value) -> usize {
    report
        .get("callers")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0)
}

fn specs_total(report: &Value) -> u64 {
    report
        .get("summary")
        .and_then(|s| s.get("total_specs"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
}

fn specs_scanned(report: &Value) -> u64 {
    report
        .get("summary")
        .and_then(|s| s.get("test_functions_scanned"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
}

// =============================================================================
// AGG13-1: specs --from-tests for go/java/php
// =============================================================================

#[test]
fn agg13_1_go_specs_from_t_errorf_pattern() {
    // go-httprouter's router_test.go uses `if cond { t.Errorf/Fatal(...) }`
    // 13 times. Pre-fix: 0 specs / 13 scanned. Post-fix: ≥1 spec.
    // (The fixture has the same idiom in its 3 test functions.)
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "router_test.go",
        "package httprouter\n\nimport \"testing\"\n\nfunc TestRouterHandle(t *testing.T) {\n\tr := New()\n\tr.Handle(\"/a\", \"x\")\n\tif r.Lookup(\"/a\") != \"x\" {\n\t\tt.Errorf(\"lookup /a failed\")\n\t}\n}\n\nfunc TestRouterMissing(t *testing.T) {\n\tr := New()\n\tif r.Lookup(\"/zz\") != \"\" {\n\t\tt.Fatal(\"expected empty\")\n\t}\n}\n\nfunc TestCleanPath(t *testing.T) {\n\tif CleanPath(\"\") != \"/\" {\n\t\tt.Errorf(\"empty path must clean to /\")\n\t}\n\tif CleanPath(\"/a\") != \"/a\" {\n\t\tt.Errorf(\"plain path unchanged\")\n\t}\n}\n",
    );
    put(
        d.path(),
        "router.go",
        "package httprouter\n\ntype Router struct{ routes map[string]string }\n\nfunc New() *Router { return &Router{routes: map[string]string{}} }\n\nfunc (r *Router) Handle(path, h string) { r.routes[path] = h }\n\nfunc (r *Router) Lookup(path string) string { return r.routes[path] }\n\nfunc CleanPath(p string) string {\n\tif p == \"\" {\n\t\treturn \"/\"\n\t}\n\treturn p\n}\n",
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_scanned(&report),
        3,
        "expected the 3 test functions scanned, got {} (report: {})",
        specs_scanned(&report),
        report
    );
    assert_eq!(
        specs_total(&report),
        4,
        "expected the 4 specs of the Go `if t.Errorf` idiom, got {} (report: {})",
        specs_total(&report),
        report
    );
}

#[test]
fn agg13_1_java_specs_from_junit_assertions() {
    // PetValidatorTests.java uses classic JUnit assertTrue/assertFalse.
    // Both pre- and post-fix should yield ≥1 spec — this guards against
    // a future regression in the Java arm of the generic walker.
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "src/test/java/demo/PetValidatorTests.java",
        "package demo;\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertFalse;\nimport static org.junit.jupiter.api.Assertions.assertTrue;\n\nclass PetValidatorTests {\n    private final PetValidator validator = new PetValidator();\n\n    @Test\n    void validNameAccepted() {\n        assertTrue(validator.isValid(\"Leo\"));\n    }\n\n    @Test\n    void emptyNameRejected() {\n        assertFalse(validator.isValid(\"\"));\n        assertTrue(validator.isBlank(\" \"));\n    }\n}\n",
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_total(&report),
        3,
        "expected the 3 specs from JUnit assertTrue/assertFalse, got {}",
        specs_total(&report)
    );
}

const UNICODE_STRING_TEST_PHP: &str = "<?php\nuse PHPUnit\\Framework\\TestCase;\n\nfinal class UnicodeStringTest extends TestCase\n{\n    public function testLength(): void\n    {\n        $this->assertSame(3, strlen('abc'));\n    }\n\n    public function testUpper(): void\n    {\n        $this->assertSame('ABC', strtoupper('abc'));\n        $this->assertTrue(ctype_upper('ABC'));\n    }\n\n    public function testTrim(): void\n    {\n        $this->assertEquals('a', trim(' a '));\n    }\n}\n";
const BYTE_STRING_TEST_PHP: &str = "<?php\nuse PHPUnit\\Framework\\TestCase;\n\nfinal class ByteStringTest extends TestCase\n{\n    public function testBytes(): void\n    {\n        $this->assertSame(2, strlen('ab'));\n        $this->assertSame('b', substr('ab', 1));\n    }\n\n    public function testLower(): void\n    {\n        $this->assertSame('ab', strtolower('AB'));\n        $this->assertFalse(ctype_upper('ab'));\n    }\n}\n";

#[test]
fn agg13_1_php_specs_from_phpunit_assertions() {
    // UnicodeStringTest.php uses `$this->assertSame(...)` — a PHP
    // `member_call_expression` that the generic walker did not include
    // in its is-call match list pre-fix.
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "Tests/UnicodeStringTest.php",
        UNICODE_STRING_TEST_PHP,
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_scanned(&report),
        3,
        "expected the 3 test functions scanned, got {}",
        specs_scanned(&report)
    );
    assert_eq!(
        specs_total(&report),
        4,
        "expected 4 specs from `\\$this->assertSame(...)` and friends, got {} (report: {})",
        specs_total(&report),
        report
    );
}

#[test]
fn agg13_1_php_specs_from_phpunit_dir() {
    // Whole `Tests/` directory (10 files / 38 functions in phase-13
    // audit). Sanity check that the per-directory walker also benefits
    // from the call-kind extension.
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "Tests/UnicodeStringTest.php",
        UNICODE_STRING_TEST_PHP,
    );
    put(d.path(), "Tests/ByteStringTest.php", BYTE_STRING_TEST_PHP);
    let test_dir = d.path().join("Tests").display().to_string();
    let report = run_json(&["specs", "--from-tests", &test_dir, "--format", "json"]);
    assert_eq!(
        specs_total(&report),
        8,
        "expected the 8 specs from the whole PHP Tests/ directory (2 files), got {}",
        specs_total(&report)
    );
}

// =============================================================================
// AGG13-1: cross-language non-regression for kotlin / csharp / ruby / python
// =============================================================================
//
// These are the languages P12-B already fixed. We re-assert ≥1 spec on a
// representative test file from each so the AGG13-1 fix doesn't accidentally
// regress them.

#[test]
fn agg13_1_kotlin_specs_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "core/common/test/InstantTest.kt",
        "package demo\n\nimport kotlin.test.Test\nimport kotlin.test.assertEquals\nimport kotlin.test.assertTrue\n\nclass InstantTest {\n    @Test\n    fun plusSeconds() {\n        assertEquals(5L, addSeconds(2L, 3L))\n    }\n\n    @Test\n    fun minusSeconds() {\n        assertEquals(1L, addSeconds(4L, -3L))\n        assertTrue(addSeconds(1L, 1L) > 0L)\n    }\n}\n",
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_total(&report),
        3,
        "expected the 3 specs from kotlin tests (P12-B fix), got {}",
        specs_total(&report)
    );
}

#[test]
fn agg13_1_csharp_specs_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "Src/Newtonsoft.Json.Bson.Tests/BsonDataWriterTests.cs",
        "using NUnit.Framework;\n\nnamespace Demo.Tests\n{\n    [TestFixture]\n    public class BsonDataWriterTests\n    {\n        [Test]\n        public void WriteValue()\n        {\n            Assert.AreEqual(1, Math.Abs(-1));\n        }\n\n        [Test]\n        public void WriteNull()\n        {\n            Assert.IsTrue(string.IsNullOrEmpty(null));\n        }\n    }\n}\n",
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_total(&report),
        2,
        "expected the 2 specs from csharp tests (P12-B fix), got {}",
        specs_total(&report)
    );
}

#[test]
fn agg13_1_ruby_specs_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "test/sanitizer_test.rb",
        "require 'minitest/autorun'\n\nclass SanitizerTest < Minitest::Test\n  def test_strip\n    assert_equal \"a\", \" a \".strip\n  end\n\n  def test_upcase\n    assert_equal \"A\", \"a\".upcase\n    assert \"a\".empty? == false\n  end\nend\n",
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_total(&report),
        3,
        "expected the 3 specs from ruby tests (P12-B fix), got {}",
        specs_total(&report)
    );
}

#[test]
fn agg13_1_python_specs_unchanged() {
    let d = TempDir::new().expect("tempdir");
    let test_file = put(
        d.path(),
        "tests/test_basic.py",
        "from app import add\n\n\ndef test_add():\n    assert add(1, 2) == 3\n\n\ndef test_add_zero():\n    assert add(0, 0) == 0\n",
    );
    let report = run_json(&["specs", "--from-tests", &test_file, "--format", "json"]);
    assert_eq!(
        specs_total(&report),
        2,
        "expected the 2 specs from python tests (pre-existing), got {}",
        specs_total(&report)
    );
}

// =============================================================================
// AGG13-2: Swift explain callers/callees for extension methods
// =============================================================================

const HEAP_SWIFT: &str = "public struct Heap {\n    var items: [Int] = []\n\n    public mutating func insert(_ x: Int) {\n        items.append(x)\n        _siftUp()\n    }\n\n    public mutating func popMin() -> Int? {\n        items.isEmpty ? nil : items.removeFirst()\n    }\n}\n";
const HEAP_UNSAFE_SWIFT: &str = "extension Heap {\n    mutating func _heapify() {\n        items.sort()\n    }\n\n    public mutating func heapify() {\n        _heapify()\n    }\n\n    mutating func _siftUp() {\n        items.sort()\n    }\n}\n";

#[test]
fn agg13_2_swift_explain_extension_method_has_callers() {
    // `Heap._heapify` lives in `Heap+UnsafeHandle.swift` (an extension
    // body). The Swift call-graph builder attributes the `dst_file` to
    // `Heap.swift` (homonym-extension classifier), so the strict
    // `paths_equivalent` filter in `enrich_with_project_graph` dropped
    // the real `Heap.heapify` caller pre-fix. Post-fix: the AST
    // confirms `_heapify` is defined in `Heap+UnsafeHandle.swift` and
    // we accept callers from the homonym target.
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "Sources/HeapModule/Heap.swift", HEAP_SWIFT);
    let file = put(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        HEAP_UNSAFE_SWIFT,
    );
    let report = run_json(&["explain", &file, "Heap._heapify", "--format", "json"]);
    assert_eq!(
        callers_count(&report),
        1,
        "expected the 1 caller for Heap._heapify (Heap.heapify in same file), got {} (report: {})",
        callers_count(&report),
        report
    );
    assert_eq!(report["callers"][0]["name"].as_str(), Some("Heap.heapify"));
}

#[test]
fn agg13_2_swift_explain_heap_insert_has_callers() {
    // `Heap.insert(_:)` (the public method on the canonical `Heap`
    // type) has many cross-file callers. This is a control: it
    // worked pre-fix and must continue to work post-fix.
    let d = TempDir::new().expect("tempdir");
    let file = put(d.path(), "Sources/HeapModule/Heap.swift", HEAP_SWIFT);
    put(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        HEAP_UNSAFE_SWIFT,
    );
    for i in 1..=6 {
        put(
            d.path(),
            &format!("Sources/HeapModule/User{i}.swift"),
            &format!("func useHeap{i}() {{\n    var h = Heap()\n    h.insert({i})\n}}\n"),
        );
    }
    let report = run_json(&["explain", &file, "Heap.insert", "--format", "json"]);
    assert_eq!(
        callers_count(&report),
        6,
        "expected the 6 callers for Heap.insert (control), got {}",
        callers_count(&report)
    );
}

// =============================================================================
// AGG13-7: verify discovers Maven/Gradle test directories
// =============================================================================

#[test]
fn agg13_7_verify_finds_maven_src_test_java() {
    // spring-petclinic's tests live under `src/test/java`. Pre-fix:
    // `verify` reported `sub_results.specs.error: "No test directory
    // found"`. Post-fix: discovery includes `src/test/java`, so the
    // specs sub-result must succeed and report ≥1 item.
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/main/java/demo/PetValidator.java",
        "package demo;\n\npublic class PetValidator {\n    public boolean isValid(String name) { return name != null && !name.isEmpty(); }\n    public boolean isBlank(String name) { return name == null || name.trim().isEmpty(); }\n}\n",
    );
    put(
        d.path(),
        "src/test/java/demo/PetValidatorTests.java",
        "package demo;\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertFalse;\nimport static org.junit.jupiter.api.Assertions.assertTrue;\n\nclass PetValidatorTests {\n    private final PetValidator validator = new PetValidator();\n\n    @Test\n    void validNameAccepted() {\n        assertTrue(validator.isValid(\"Leo\"));\n    }\n\n    @Test\n    void emptyNameRejected() {\n        assertFalse(validator.isValid(\"\"));\n        assertTrue(validator.isBlank(\" \"));\n    }\n}\n",
    );
    let project = d.path().display().to_string();
    let report = run_json(&["verify", &project, "--format", "json"]);
    let specs = report
        .pointer("/sub_results/specs")
        .expect("verify report missing sub_results.specs");
    let error = specs.get("error").and_then(|v| v.as_str()).unwrap_or("");
    assert!(
        !error.contains("No test directory found"),
        "verify still reports `No test directory found` for Maven layout: {}",
        report
    );
    let items = specs
        .get("items_found")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert_eq!(
        items, 3,
        "expected the 3 spec items from `verify` on Maven project, got {} (report: {})",
        items, report
    );
}

// =============================================================================
// AGG13-12: Lua m.open cross-module-alias callers
// =============================================================================

fn lua_tree() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "script/files.lua",
        "local m = {}\nlocal files = {}\n\nfunction m.open(uri)\n    files[uri] = { text = '', version = 0 }\n    return files[uri]\nend\n\nfunction m.reset()\n    files = {}\nend\n\nreturn m\n",
    );
    put(
        d.path(),
        "script/provider/provider.lua",
        "local files = require 'files'\n\nlocal function provide(uri)\n    return files.open(uri)\nend\n\nreturn provide\n",
    );
    put(
        d.path(),
        "script/cli/check_worker.lua",
        "local files = require 'files'\n\nlocal function check(uri)\n    local f = files.open(uri)\n    files.reset()\n    return f\nend\n\nreturn check\n",
    );
    d
}

#[test]
fn agg13_12_lua_explain_m_open_has_cross_module_callers() {
    // `m.open` in `script/files.lua` is invoked as `files.open(...)`
    // from `script/cli/check_worker.lua` and `script/provider/provider.lua`.
    // Pre-fix: the Lua call-graph cross-module-alias resolver missed
    // these (works for `m.reset`, fails for `m.open`). Post-fix: the
    // references-based enrichment queries the bare name `open` and
    // accepts hits whose context contains `\.open(`, surfacing the real
    // callers.
    let d = lua_tree();
    let file = d.path().join("script/files.lua").display().to_string();
    let report = run_json(&["explain", &file, "m.open", "--format", "json"]);
    assert_eq!(
        callers_count(&report),
        2,
        "expected the 2 callers for m.open (provider.lua, check_worker.lua), got {} (report: {})",
        callers_count(&report),
        report
    );
    // Stronger assertion: the audit-named callers must be present.
    let callers = report
        .get("callers")
        .and_then(|v| v.as_array())
        .expect("callers must be an array");
    let files: Vec<String> = callers
        .iter()
        .filter_map(|c| c.get("file").and_then(|v| v.as_str()).map(String::from))
        .collect();
    assert!(
        files.iter().any(|f| f.contains("provider/provider.lua")),
        "expected provider.lua among m.open callers, got {:?}",
        files
    );
    assert!(
        files.iter().any(|f| f.contains("cli/check_worker.lua")),
        "expected check_worker.lua among m.open callers, got {:?}",
        files
    );
}

#[test]
fn agg13_12_lua_explain_m_reset_still_works() {
    // Control: `m.reset` worked pre-fix (P12.AGG12-1's lua fix). Post-fix
    // must continue to surface ≥1 caller (the previously-passing case).
    let d = lua_tree();
    let file = d.path().join("script/files.lua").display().to_string();
    let report = run_json(&["explain", &file, "m.reset", "--format", "json"]);
    assert_eq!(
        callers_count(&report),
        1,
        "expected the 1 caller for m.reset (control), got {}",
        callers_count(&report)
    );
}
