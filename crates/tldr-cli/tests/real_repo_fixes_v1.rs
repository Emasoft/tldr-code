//! real-repo-fixes-v1 — regression tests for five Phase-9 audit bugs
//! (P9.BUG-R1..R8) that the canonical-fixture matrix at
//! `language_command_matrix.rs` missed because synthetic fixtures don't
//! exercise real codebase patterns: macro-prefixed cpp classes, namespace
//! wrapping, qualified-name call graphs, and overload / duplicate-name
//! function detection.
//!
//! TRDD-2U7D9PNS: these tests used to read upstream samples under `/tmp/repos/<name>` and exited
//! early with `return` when a sample was missing, so a run counted them as passed. Each now
//! builds a small inline fixture in a temp folder with the code shape the bug needed
//! (numeric thresholds scaled to the fixture) and runs the binary cargo built.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn run_tldr_json_strict(args: &[&str]) -> Value {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    cmd.args(args).arg("--format").arg("json");
    let output = cmd.output().expect("failed to execute tldr");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "tldr {:?} failed: stdout={} stderr={}",
        args,
        stdout,
        stderr,
    );
    serde_json::from_str(&stdout)
        .map_err(|e| format!("non-JSON output for {:?}: {} — stdout={}", args, e, stdout))
        .expect("JSON output")
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// tinyxml2.h shape: a macro-prefixed export attribute (`TINYXML2_LIB`), namespace
/// wrapping, one base class and five derived classes.
const TINYXML2_H: &str = "#pragma once\n#define TINYXML2_LIB\nnamespace tinyxml2 {\nclass TINYXML2_LIB XMLNode {\npublic:\n    const char* Value() const;\n};\nclass TINYXML2_LIB XMLText : public XMLNode {\npublic:\n    bool CData() const;\n};\nclass TINYXML2_LIB XMLComment : public XMLNode {\npublic:\n    int Kind() const;\n};\nclass TINYXML2_LIB XMLDeclaration : public XMLNode {\npublic:\n    int Decl() const;\n};\nclass TINYXML2_LIB XMLUnknown : public XMLNode {\npublic:\n    int Unk() const;\n};\nclass TINYXML2_LIB XMLElement : public XMLNode {\npublic:\n    const char* Name() const;\n};\n}\n";

/// tinyxml2.cpp shape: a `static inline` free function next to namespaced methods.
const TINYXML2_CPP: &str = "#include \"tinyxml2.h\"\n#include <cstdio>\n\nstatic inline int TIXML_SNPRINTF(char* buffer, size_t size, const char* format, int value)\n{\n    return snprintf(buffer, size, format, value);\n}\n\nnamespace tinyxml2 {\nconst char* XMLNode::Value() const { return \"v\"; }\n}\n";

// =============================================================================
// R1: `tldr contracts` cannot locate `static inline` cpp functions
// =============================================================================

#[test]
fn test_r1_contracts_static_inline_cpp() {
    let d = TempDir::new().expect("tempdir");
    let f = put(d.path(), "tinyxml2.cpp", TINYXML2_CPP);
    let v = run_tldr_json_strict(&["contracts", &f, "TIXML_SNPRINTF"]);
    // Schema sanity — contracts report shape.
    assert!(v.get("function").is_some(), "missing `function` field");
    assert_eq!(
        v["function"].as_str(),
        Some("TIXML_SNPRINTF"),
        "contracts must resolve the `static inline` function; got {}",
        v
    );
    assert!(
        v.get("preconditions").is_some(),
        "missing `preconditions` field"
    );
    assert!(
        v.get("postconditions").is_some(),
        "missing `postconditions` field"
    );
    // The parameters of the function are seen (an unresolved function has none).
    assert_eq!(
        v["preconditions"].as_array().map(|a| a.len()).unwrap_or(0),
        4,
        "the 4 typed parameters of the function carry preconditions; got {}",
        v
    );
}

// =============================================================================
// R2/R5/R6/R7: `tldr interface` returns 0 classes for cpp/csharp/kotlin/swift
// =============================================================================

fn assert_interface_classes(file: &str, expected: usize) {
    let v = run_tldr_json_strict(&["interface", file]);
    let classes = v
        .get("classes")
        .and_then(|c| c.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(
        classes,
        expected,
        "expected {} classes for {}, got {} (output: {})",
        expected,
        file,
        classes,
        serde_json::to_string(&v).unwrap_or_default()
    );
}

#[test]
fn test_r2_interface_cpp_classes_populated() {
    let d = TempDir::new().expect("tempdir");
    let f = put(d.path(), "tinyxml2.h", TINYXML2_H);
    // the sibling .cpp is what makes `.h` resolve to cpp (sibling-aware widening)
    put(d.path(), "tinyxml2.cpp", TINYXML2_CPP);
    assert_interface_classes(&f, 6);
}

#[test]
fn test_r5_interface_csharp_classes_populated() {
    let d = TempDir::new().expect("tempdir");
    let f = put(
        d.path(),
        "Src/Newtonsoft.Json.Bson.Tests/BsonDataWriterTests.cs",
        "using NUnit.Framework;\n\nnamespace Demo.Tests\n{\n    [TestFixture]\n    public class BsonDataWriterTests\n    {\n        [Test]\n        public void WriteValue()\n        {\n            Assert.AreEqual(1, 1);\n        }\n    }\n}\n",
    );
    assert_interface_classes(&f, 1);
}

#[test]
fn test_r6_interface_kotlin_classes_populated() {
    let d = TempDir::new().expect("tempdir");
    let f = put(
        d.path(),
        "core/common/src/UtcOffset.kt",
        "package demo\n\nclass UtcOffset(val totalSeconds: Int) {\n    fun format(): String = \"+\" + totalSeconds\n}\n",
    );
    assert_interface_classes(&f, 1);
}

#[test]
fn test_r7_interface_swift_classes_populated() {
    let d = TempDir::new().expect("tempdir");
    let f = put(
        d.path(),
        "Sources/InternalCollectionsUtilities/Span+Extras.swift",
        "struct Span {\n    var count: Int\n    func advance(_ n: Int) -> Span { Span(count: count + n) }\n}\n\nextension Span {\n    func isEmpty() -> Bool { count == 0 }\n}\n",
    );
    // the struct and its extension
    assert_interface_classes(&f, 2);
}

// =============================================================================
// R3: `tldr context` returns 0 functions for ocaml / elixir
// =============================================================================

fn assert_context_returns_entry(project: &str, entry: &str, expected: usize) {
    let v = run_tldr_json_strict(&["context", entry, "--project", project]);
    let n = v
        .get("functions")
        .and_then(|f| f.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(
        n,
        expected,
        "expected {} function(s) for `tldr context {} --project {}`, got {}; output={}",
        expected,
        entry,
        project,
        n,
        serde_json::to_string(&v).unwrap_or_default()
    );
}

#[test]
fn test_r3_context_ocaml_returns_entry_function() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/json.ml",
        "let to_json x = \"{\" ^ string_of_int x ^ \"}\"\n\nlet render x = to_json x\n",
    );
    // `to_json` is a leaf: the entry function is the one function.
    assert_context_returns_entry(&d.path().display().to_string(), "to_json", 1);
}

#[test]
fn test_r3_context_elixir_returns_entry_function() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "lib/plug.ex",
        "defmodule Plug do\n  def init(opts) do\n    normalize(opts)\n  end\n\n  defp normalize(opts), do: opts\nend\n",
    );
    // `init` and its callee `normalize`
    assert_context_returns_entry(&d.path().display().to_string(), "init", 2);
}

// =============================================================================
// R4: `tldr inheritance` returns 0 edges for C++ tinyxml2
// =============================================================================

#[test]
fn test_r4_inheritance_cpp_finds_edges() {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "tinyxml2.h", TINYXML2_H);
    put(d.path(), "tinyxml2.cpp", TINYXML2_CPP);
    let f = d.path().display().to_string();
    let v = run_tldr_json_strict(&["inheritance", &f]);
    let edges = v
        .get("edges")
        .and_then(|e| e.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(
        edges, 5,
        "expected the 5 inheritance edges (XMLText/XMLComment/XMLDeclaration/XMLUnknown/XMLElement -> XMLNode) for the cpp fixture, got {}",
        edges
    );
}

// =============================================================================
// R8: `tldr diff <file> <file>` (self-diff) reports false positives
// =============================================================================

/// Self-diff of `file` must be identical with 0 changes. `other` is the same file
/// with one extra function appended: diffing against it must NOT be identical
/// (a diff that cannot see a function never fails the self-diff check).
fn assert_self_diff_identical(file: &str, other: &str) {
    let v = run_tldr_json_strict(&["diff", file, file]);
    let identical = v
        .get("identical")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let total = v
        .get("summary")
        .and_then(|s| s.get("total_changes"))
        .and_then(|n| n.as_u64())
        .unwrap_or(u64::MAX);
    assert!(
        identical && total == 0,
        "self-diff on {} should be identical/0 changes, got identical={} total={}",
        file,
        identical,
        total,
    );
    let w = run_tldr_json_strict(&["diff", file, other]);
    assert_eq!(
        w["identical"].as_bool(),
        Some(false),
        "diff of {} against a copy with one added function must not be identical: {}",
        file,
        w
    );
    assert_eq!(
        w["summary"]["total_changes"].as_u64(),
        Some(1),
        "the added function is one change: {}",
        w
    );
}

/// Write `<rel>` and `<rel>` with `extra` appended (as `<rel>.other.<ext>`-style sibling).
fn self_diff_case(rel: &str, other_rel: &str, content: &str, extra: &str) {
    let d = TempDir::new().expect("tempdir");
    let f = put(d.path(), rel, content);
    let o = put(d.path(), other_rel, &format!("{content}{extra}"));
    assert_self_diff_identical(&f, &o);
}

#[test]
fn test_r8_self_diff_python_identical() {
    self_diff_case(
        "src/flask/cli.py",
        "src/flask/cli_other.py",
        "import sys\n\n\ndef find_best_app(module):\n    for attr in (\"app\", \"application\"):\n        app = getattr(module, attr, None)\n        if app is not None:\n            return app\n    return None\n\n\ndef main():\n    return find_best_app(sys.modules.get(\"x\"))\n",
        "\ndef extra():\n    return 1\n",
    );
}

#[test]
fn test_r8_self_diff_cpp_identical() {
    self_diff_case(
        "tinyxml2.cpp",
        "tinyxml2_other.cpp",
        TINYXML2_CPP,
        "\nint extra() { return 1; }\n",
    );
}

#[test]
fn test_r8_self_diff_swift_identical() {
    self_diff_case(
        "Sources/Span+Extras.swift",
        "Sources/Other.swift",
        "struct Span {\n    var count: Int\n    func advance(_ n: Int) -> Span { Span(count: count + n) }\n}\n\nextension Span {\n    func isEmpty() -> Bool { count == 0 }\n}\n",
        "\nfunc extra() -> Int { 1 }\n",
    );
}

#[test]
fn test_r8_self_diff_kotlin_identical() {
    self_diff_case(
        "core/common/src/UtcOffset.kt",
        "core/common/src/Other.kt",
        "package demo\n\nclass UtcOffset(val totalSeconds: Int) {\n    fun format(): String = \"+\" + totalSeconds\n}\n",
        "\nfun extra(): Int = 1\n",
    );
}

#[test]
fn test_r8_self_diff_elixir_identical() {
    self_diff_case(
        "test/plug_test.exs",
        "test/other.exs",
        "defmodule PlugTest do\n  use ExUnit.Case\n\n  test \"init returns opts\" do\n    assert Plug.init([]) == []\n  end\nend\n",
        "\ndefmodule Extra do\n  def extra, do: 1\nend\n",
    );
}
