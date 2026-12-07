//! cross-cutting-and-clear-fix-bugs-v1 (P18): closes 7 of the 8 distinct
//! non-judgment-call bugs flagged by the phase-18 final-review aggregate.
//! The 8th (Bug 7 — kotlin specs functions[].name=null) was already fixed
//! at HEAD; the test for it pins the schema so a future regression cannot
//! re-introduce the empty-emitter behaviour.
//!
//!   1. **P18.X3 (lua FuncIndex `function m.foo` resolver)** —
//!      `tldr impact m.open /tmp/repos/lua-lsp` previously returned
//!      `caller_count: 0` (and `whatbreaks` 0/0/0) even though
//!      `tldr explain script/files.lua m.open` reported 18 cross-module
//!      callers via the P13.AGG13-12 references-enrichment path. Fix:
//!      mirror the same Lua bare-name retry inside
//!      `enrich_impact_with_references` so impact / whatbreaks pick up
//!      the same call sites explain already finds.
//!
//!   2. **P18.B1 (scala reaching-defs flags fn params, `this`,
//!      companion objects)** — `tldr reaching-defs IO.scala flatMap`
//!      previously flagged `f` (a function parameter), `this`, and the
//!      companion-object identifiers `IO`, `FlatMap`, `Tracing` as
//!      `severity: definite` uninitialized. Fix: (a) add Scala parameter
//!      extraction to the dfg dispatch (the previous code-path returned
//!      the type-parameters node for the field name `parameters` rather
//!      than the value-parameter list, so no params were recorded as
//!      definitions), (b) add a Scala arm to `is_keyword` so `this`
//!      isn't classified as an identifier use, and (c) suppress
//!      identifiers whose first letter is uppercase (Scala convention
//!      for types, classes, and companion objects) at the use-context
//!      gate, plus the `field_expression`'s `field` member name.
//!
//!   3. **P18.R2 (swift `impact`/`whatbreaks` fabricates test-file
//!      location for `Heap._heapify`)** —
//!      `tldr impact _heapify /tmp/repos/swift-collections` previously
//!      emitted a target row with `file: Tests/HeapTests/HeapTests.swift`
//!      for `Heap._heapify` even though the test file does not define
//!      `_heapify` at all. Fix: in
//!      `impact_analysis_with_ast_fallback`, when AST has authoritative
//!      knowledge of where the function is defined, drop call-graph-
//!      derived target rows whose file is NOT in the AST set. Swift-
//!      gated to avoid disturbing other languages.
//!
//!   4. **P18.X4 (TypeScript dir-walker fails on `src/` when single
//!      subdir + empty siblings)** —
//!      `tldr loc /tmp/repos/ts-dom-gen/src` previously returned
//!      `total_files: 0` because `src/` only contains `build/` and
//!      `build` is in the default-skip list before the JS/TS hint can
//!      be derived. Fix: (a) make `Language::from_directory` retry with
//!      `no_default_ignore` when the first pass yields zero files, so
//!      JS/TS layouts whose only sources live under `build/`/`dist/`
//!      get their dominant language correctly identified; (b) add an
//!      auto-JS/TS-preserve flag to `ProjectWalker::iter` for layouts
//!      where the unfiltered file count is JS/TS-dominant; (c) thread
//!      a JS/TS hint through `loc`'s direct `WalkBuilder` path via a
//!      new `should_skip_path_with_lang` helper.
//!
//!   5. **P18.X1 (halstead duplicate-emission for java + elixir)** —
//!      The Java AST extractor emits class methods as BOTH
//!      `module.functions` AND `module.classes[].methods`. Halstead
//!      walked both surfaces and pushed one entry each. The Elixir
//!      extractor does the same for module functions. Fix:
//!      `analyze_halstead` now dedups by `(name, file, line)` after
//!      the loops complete, plus a parallel dedup for violations.
//!
//!   6. **P18.Pattern-B (bare+qualified duplicate emission)** —
//!      Three distinct surfaces were affected: (a) swift `explain`'s
//!      callees emitted both `trickleDownMin` (from `find_callees`) and
//!      `Heap.trickleDownMin` (from `enrich_with_project_graph`) for
//!      the same call site; (b) csharp `todo` emitted both bare and
//!      `Class.method` shapes for the same complexity finding; (c)
//!      java `structure` emitted `private static final String FOO = ...`
//!      twice — once as `kind: constant`, once as `kind: field`.
//!      Fix: line-aware bare-vs-qualified dedup in
//!      `find_callees_recursive` and `enrich_with_project_graph`;
//!      `(category, file, line)` dedup in the todo emitter; and skip
//!      the field-detection path in `collect_definitions` when the
//!      same node was already emitted as a constant.
//!
//!   7. **P18.KOT-3 (kotlin specs --from-tests emitter)** — already
//!      fixed at HEAD `3bcd65e`: the canonical schema uses
//!      `function_name` (not `name`) and split spec arrays
//!      (`input_output_specs` / `exception_specs` / `property_specs`),
//!      and on `kotlin-datetime/InstantTest.kt` the first function
//!      entry is `DateTimePeriod` with at least one spec. The audit
//!      report referred to stale field names. The test pins the
//!      schema so a future regression cannot reintroduce the empty
//!      emitter.
//!
//!   8. **P18.B8 (scala importers brace-list line accuracy)** —
//!      `tldr importers cats.effect.tracing.Tracing
//!      /tmp/repos/scala-cats-effect` previously reported the
//!      brace-list import in `cats/effect/IO.scala` at line 1 (the
//!      synthetic fallback) instead of the actual line 52 because
//!      `find_import_line`'s substring check (`trimmed.contains(module)`)
//!      cannot match the literal module string against the brace-list
//!      shape (`cats.effect.tracing.{Tracing, TracingEvent}`). Fix:
//!      Scala-specific brace-list parser that splits on `,` (and
//!      handles the rename arrow `X => Y`) for both single-line and
//!      multi-line braces.
//!
//! TRDD-2U7D9PNS: these tests used to read real repositories under `/tmp/repos` and
//! silently RETURNED when the clone was missing (a run counted them as passed), and
//! they ran the `target/release/tldr` binary, which a debug test run does not build.
//! Each now builds a small inline fixture in a temp folder and runs the binary cargo
//! built for this test run. No test is `#[ignore]`d: the Go `specs` test and the Java
//! `reaching-defs` test (TRDD-1VQ21MO3) now pass on inline fixtures.

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn run_tldr(args: &[&str]) -> (i32, String) {
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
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

/// Write `content` to `<dir>/<rel>` (creating folders) and return the path as a string.
fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

// ============================================================================
// Fixtures
// ============================================================================

/// `m.open` (defined in script/files.lua) is called 3 times from 2 other modules.
fn lua_fixture() -> TempDir {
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
    d
}

const SWIFT_HEAP: &str = "struct Heap {\n    var storage: [Int] = []\n\n    mutating func _heapify(_ n: Int) {\n        if n > 0 {\n            trickleDownMin(n)\n        } else {\n            trickleDownMax(n)\n        }\n    }\n\n    mutating func trickleDownMin(_ n: Int) {\n        storage.append(n)\n    }\n\n    mutating func trickleDownMax(_ n: Int) {\n        storage.append(-n)\n    }\n}\n";

const SWIFT_HEAP_TESTS: &str = "import XCTest\n\nfinal class HeapTests: XCTestCase {\n    func trickleDownMin() {\n        XCTAssertTrue(true)\n    }\n\n    func trickleDownMax() {\n        XCTAssertTrue(true)\n    }\n}\n";

/// A petclinic-like controller: a constant used twice, four public methods.
const OWNER_CONTROLLER_JAVA: &str = "package demo;\n\nimport java.util.List;\n\npublic class OwnerController {\n    private static final String VIEWS_OWNER_CREATE_OR_UPDATE_FORM = \"owners/createOrUpdateOwnerForm\";\n\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String initCreationForm() {\n        return VIEWS_OWNER_CREATE_OR_UPDATE_FORM;\n    }\n\n    public String processCreationForm(String name) {\n        if (name == null) {\n            return VIEWS_OWNER_CREATE_OR_UPDATE_FORM;\n        }\n        this.owners.save(name);\n        return \"redirect:/owners\";\n    }\n\n    public String initFindForm() {\n        return \"owners/findOwners\";\n    }\n\n    public String processFindForm(String lastName) {\n        List<String> results = this.owners.findByLastName(lastName);\n        if (results.isEmpty()) {\n            return \"owners/findOwners\";\n        }\n        return results.get(0);\n    }\n}\n";

// ============================================================================
// Bug 1 (P18.X3): lua impact / whatbreaks must surface the cross-module callers
// of `m.open` (matching the explain count). Pre-fix: 0/0.
// ============================================================================

#[test]
fn p18_x3_lua_impact_m_open_callers_match_explain() {
    let d = lua_fixture();
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&["impact", "m.open", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr impact rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let total_callers: usize = v["targets"]
        .as_object()
        .map(|m| {
            m.values()
                .map(|t| t["callers"].as_array().map(|a| a.len()).unwrap_or(0))
                .sum()
        })
        .unwrap_or(0);
    assert!(
        total_callers >= 3,
        "expected at least 3 m.open callers via impact (matches explain), got {}",
        total_callers
    );
}

#[test]
fn p18_x3_lua_whatbreaks_m_open_direct_callers_nonzero() {
    let d = lua_fixture();
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&["whatbreaks", "m.open", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr whatbreaks rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let direct = v["summary"]["direct_caller_count"].as_u64().unwrap_or(0);
    assert!(
        direct >= 1,
        "expected direct_caller_count >= 1 for m.open via whatbreaks, got {}",
        direct
    );
}

// ============================================================================
// Bug 2 (P18.B1): scala reaching-defs on IO.scala flatMap must NOT flag function
// params, `this`, or companion-object names as definite-uninitialized.
// ============================================================================

#[test]
fn p18_b1_scala_reaching_defs_no_definite_uninit_for_params_this_objects() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "cats/effect/IO.scala",
        "package cats.effect\n\nimport cats.effect.tracing.{Tracing, TracingEvent}\nimport scala.concurrent.duration._\n\nsealed abstract class IO[+A] {\n  def flatMap[B](f: A => IO[B]): IO[B] = {\n    val tracing = Tracing.calculateTracingEvent(f)\n    IO.FlatMap(this, f, tracing)\n  }\n}\n\nobject IO {\n  final case class FlatMap[A, B](ioa: IO[A], f: A => IO[B], event: TracingEvent) extends IO[B]\n}\n",
    );
    let (rc, out) = run_tldr(&["reaching-defs", &file, "flatMap", "--format", "json"]);
    assert_eq!(rc, 0, "tldr reaching-defs rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert!(
        v["uninitialized"].is_array(),
        "reaching-defs must report the `uninitialized` array: {v}"
    );
    let definite: Vec<&str> = v["uninitialized"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|u| u["severity"].as_str() == Some("definite"))
                .filter_map(|u| u["var"].as_str())
                .collect()
        })
        .unwrap_or_default();
    for name in &["f", "this", "IO", "FlatMap", "Tracing"] {
        assert!(
            !definite.iter().any(|d| d == name),
            "scala reaching-defs flatMap must not flag `{}` as definite-uninit; got definite={:?}",
            name,
            definite
        );
    }
}

// ============================================================================
// Bug 3 (P18.R2): swift impact for `_heapify` must report only the real definition
// file (Sources/HeapModule/Heap+UnsafeHandle.swift) and never the test file.
// ============================================================================

#[test]
fn p18_r2_swift_impact_heapify_targets_real_definition_only() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        SWIFT_HEAP,
    );
    // Own test file (not the shared SWIFT_HEAP_TESTS): a test method calls `_heapify`
    // on a Heap, so a wrong "definition in the test file" location can really arise.
    write(
        d.path(),
        "Tests/HeapTests/HeapTests.swift",
        "import XCTest\n\nfinal class HeapTests: XCTestCase {\n    func testHeapify() {\n        var h = Heap()\n        h._heapify(3)\n        XCTAssertTrue(true)\n    }\n}\n",
    );
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&["impact", "_heapify", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr impact rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let files: Vec<String> = v["targets"]
        .as_object()
        .map(|m| {
            m.values()
                .filter_map(|t| t["file"].as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !files.is_empty(),
        "expected at least one target row for _heapify"
    );
    for f in &files {
        assert!(
            !f.contains("Tests/HeapTests/HeapTests.swift"),
            "swift impact must not fabricate Tests/HeapTests/HeapTests.swift as a definition file for _heapify; targets={:?}",
            files
        );
    }
    assert!(
        files.iter().any(|f| f.contains("Heap+UnsafeHandle.swift")),
        "expected the real Heap+UnsafeHandle.swift to be a target file; got {:?}",
        files
    );
}

// ============================================================================
// Bug 4 (P18.X4): a `src/` that only contains the `build/` subdir must not be
// silently empty.
// ============================================================================

#[test]
fn p18_x4_ts_loc_src_with_only_build_subdir_returns_files() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "src/build/emitter.ts",
        "export function emit(x: string): string {\n  return x;\n}\n",
    );
    let src = d.path().join("src").display().to_string();
    let (rc, out) = run_tldr(&["loc", &src, "--format", "json"]);
    assert_eq!(rc, 0, "tldr loc rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let total = v["total_files"].as_u64().unwrap_or(0);
    assert!(
        total >= 1,
        "expected at least 1 .ts file under src/ after the JS/TS preserve fix, got {}",
        total
    );
}

// ============================================================================
// Bug 5 (P18.X1): halstead emits each function exactly once per (name, file, line).
// Pre-fix: java emitted every class method twice, elixir nearly doubled.
// ============================================================================

#[test]
fn p18_x1_halstead_java_no_double_emission() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "OwnerController.java", OWNER_CONTROLLER_JAVA);
    let (rc, out) = run_tldr(&["halstead", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr halstead rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let n = v["functions"].as_array().map(|a| a.len()).unwrap_or(0);
    // Four public methods (the constructor is not counted): pre-fix this was 8.
    assert_eq!(
        n, 4,
        "expected 4 java halstead entries (was doubled pre-fix), got {n}: {v}"
    );
}

#[test]
fn p18_x1_halstead_elixir_no_double_emission() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "lib/plug/conn.ex",
        "defmodule Plug.Conn do\n  def assign(conn, key, value) do\n    %{conn | assigns: Map.put(conn.assigns, key, value)}\n  end\n\n  def put_status(conn, status), do: %{conn | status: status}\n\n  def halted?(conn), do: conn.halted\n\n  def get_req_header(conn, name) do\n    for {k, v} <- conn.req_headers, k == name, do: v\n  end\n\n  def request_url(conn) do\n    conn.scheme <> \"://\" <> conn.host\n  end\nend\n",
    );
    let (rc, out) = run_tldr(&["halstead", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr halstead rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let n = v["functions"].as_array().map(|a| a.len()).unwrap_or(0);
    // Five `def`s: pre-fix the module functions were emitted twice.
    assert_eq!(
        n, 5,
        "expected 5 elixir halstead entries (was doubled pre-fix), got {n}: {v}"
    );
}

// ============================================================================
// Bug 6 (P18.Pattern-B): bare + qualified emission collapses to one entry across
// three distinct surfaces.
// ============================================================================

#[test]
fn p18_pattern_b_swift_explain_callees_no_bare_qualified_dup() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        SWIFT_HEAP,
    );
    write(
        d.path(),
        "Tests/HeapTests/HeapTests.swift",
        SWIFT_HEAP_TESTS,
    );
    let (rc, out) = run_tldr(&["explain", &file, "_heapify", "--format", "json"]);
    assert_eq!(rc, 0, "tldr explain rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let callees = v["callees"].as_array().cloned().unwrap_or_default();
    assert!(
        callees.len() >= 2,
        "the fixture's _heapify calls two functions: {v}"
    );
    // Group by line; within a line, no two names should differ only by a qualifier
    // prefix (`x.foo` vs `foo`).
    use std::collections::HashMap;
    let mut by_line: HashMap<u64, Vec<String>> = HashMap::new();
    for c in &callees {
        let line = c["line"].as_u64().unwrap_or(0);
        let name = c["name"].as_str().unwrap_or("").to_string();
        by_line.entry(line).or_default().push(name);
    }
    for (line, names) in &by_line {
        let mut tails: Vec<&str> = names
            .iter()
            .map(|n| n.rsplit('.').next().unwrap_or(n))
            .collect();
        tails.sort();
        let len = tails.len();
        tails.dedup();
        assert!(
            tails.len() == len,
            "swift explain emitted bare+qualified duplicate at line {}: names={:?}",
            line,
            names
        );
    }
}

#[test]
fn p18_pattern_b_csharp_todo_no_bare_qualified_dup() {
    let d = TempDir::new().expect("tempdir");
    // One method with a very high cyclomatic complexity: `todo` reports it once.
    let mut src = String::from(
        "namespace Demo\n{\n    public static class DateTimeParser\n    {\n        public static int Parse(string s, int n)\n        {\n            int r = 0;\n",
    );
    for i in 1..=25 {
        src.push_str(&format!(
            "            if (n == {i} && s != null)\n            {{\n                r += {i};\n            }}\n            else if (n > {i} || s == \"x\")\n            {{\n                r -= 1;\n            }}\n"
        ));
    }
    src.push_str("            return r;\n        }\n    }\n}\n");
    let file = write(d.path(), "Utilities/DateTimeParser.cs", &src);
    let (rc, out) = run_tldr(&["todo", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr todo rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let items = v["items"].as_array().cloned().unwrap_or_default();
    assert!(
        !items.is_empty(),
        "the fixture's complex method must yield a todo item: {v}"
    );
    // Group by (category, file, line); each group must have <= 1 entry.
    use std::collections::HashMap;
    let mut grouped: HashMap<(String, String, u64), usize> = HashMap::new();
    for it in &items {
        let cat = it["category"].as_str().unwrap_or("").to_string();
        let f = it["file"].as_str().unwrap_or("").to_string();
        let l = it["line"].as_u64().unwrap_or(0);
        *grouped.entry((cat, f, l)).or_insert(0) += 1;
    }
    let dups: Vec<_> = grouped.iter().filter(|(_, &n)| n > 1).collect();
    assert!(
        dups.is_empty(),
        "csharp todo emitted (cat,file,line) duplicates (Pattern-B bare+qualified): {:?}",
        dups
    );
}

#[test]
fn p18_pattern_b_java_structure_constant_not_emitted_as_field() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "OwnerController.java", OWNER_CONTROLLER_JAVA);
    let (rc, out) = run_tldr(&["structure", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr structure rc != 0; stdout={}", out);
    let v = parse_json(&out);
    // Walk every object that has both name and kind; for any name matching the
    // canonical Java constant, ensure exactly one entry.
    fn walk(node: &serde_json::Value, hits: &mut Vec<(String, String)>) {
        match node {
            serde_json::Value::Object(map) => {
                if let (Some(name), Some(kind)) = (
                    map.get("name").and_then(|x| x.as_str()),
                    map.get("kind").and_then(|x| x.as_str()),
                ) {
                    if name == "VIEWS_OWNER_CREATE_OR_UPDATE_FORM" {
                        hits.push((name.to_string(), kind.to_string()));
                    }
                }
                for v in map.values() {
                    walk(v, hits);
                }
            }
            serde_json::Value::Array(items) => {
                for it in items {
                    walk(it, hits);
                }
            }
            _ => {}
        }
    }
    let mut hits = Vec::new();
    walk(&v, &mut hits);
    assert_eq!(
        hits.len(),
        1,
        "Java `private static final String VIEWS_...` must emit once (was kind:constant + kind:field pre-fix); got {:?}",
        hits
    );
    assert_eq!(
        hits[0].1, "constant",
        "expected kind=constant; got {:?}",
        hits
    );
}

// ============================================================================
// Bug 7 (P18.KOT-3 — already-fixed regression pin): kotlin specs --from-tests must
// populate function_name and at least one spec.
// ============================================================================

#[test]
fn p18_kot_3_kotlin_specs_per_function_emitter_populated() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "core/common/test/InstantTest.kt",
        "import kotlin.test.*\n\nclass InstantTest {\n    @Test\n    fun parsePeriod() {\n        assertEquals(DateTimePeriod(1), DateTimePeriod.parse(\"P1D\"))\n        assertFailsWith<IllegalArgumentException> { DateTimePeriod.parse(\"x\") }\n    }\n\n    @Test\n    fun addDays() {\n        assertEquals(3, add(1, 2))\n    }\n}\n",
    );
    let (rc, out) = run_tldr(&["specs", "--from-tests", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr specs rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let funcs = v["functions"].as_array().cloned().unwrap_or_default();
    assert!(
        funcs.len() >= 2,
        "expected >= 2 kotlin specs entries (add, parse), got {}",
        funcs.len()
    );
    let first = &funcs[0];
    assert!(
        first["function_name"].is_string()
            && !first["function_name"].as_str().unwrap_or("").is_empty(),
        "first kotlin specs entry must have a non-empty function_name; got {:?}",
        first
    );
    let total_specs = first["input_output_specs"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0)
        + first["exception_specs"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0)
        + first["property_specs"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
    assert!(
        total_specs >= 1,
        "first kotlin specs entry must have at least one spec; got 0"
    );
}

// ============================================================================
// Bug 8 (P18.B8): scala importers must report the actual line of a brace-list
// import, not the synthetic line-1 fallback.
// ============================================================================

#[test]
fn p18_b8_scala_importers_brace_list_line_accuracy() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "cats/effect/IO.scala",
        "package cats.effect\n\n// a comment\nimport scala.concurrent.duration._\nimport cats.effect.tracing.{Tracing, TracingEvent}\n\nsealed abstract class IO[+A]\n",
    );
    write(
        d.path(),
        "cats/effect/tracing/Tracing.scala",
        "package cats.effect.tracing\n\nobject Tracing {\n  def calculateTracingEvent(x: Any): Any = x\n}\n\nclass TracingEvent\n",
    );
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&[
        "importers",
        "cats.effect.tracing.Tracing",
        &repo,
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "tldr importers rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let importers = v["importers"].as_array().cloned().unwrap_or_default();
    let io_scala_line: u64 = importers
        .iter()
        .find(|imp| {
            imp["file"]
                .as_str()
                .map(|f| f.ends_with("cats/effect/IO.scala"))
                .unwrap_or(false)
        })
        .and_then(|imp| imp["line"].as_u64())
        .unwrap_or(0);
    assert_eq!(
        io_scala_line, 5,
        "scala brace-list import in IO.scala must be reported at its real line 5, not the line-1 fallback; got {}: {v}",
        io_scala_line
    );
}

// ============================================================================
// Non-regression assertions
// ============================================================================

// 1. Lua explain m.open still returns the cross-module callers (P13.AGG13-12 control).
#[test]
fn p18_nonreg_lua_explain_m_open_still_18_callers() {
    let d = lua_fixture();
    let file = d.path().join("script/files.lua").display().to_string();
    let (rc, out) = run_tldr(&["explain", &file, "m.open", "--format", "json"]);
    assert_eq!(rc, 0, "tldr explain rc != 0");
    let v = parse_json(&out);
    let n = v["callers"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(
        n >= 3,
        "non-regression: lua explain m.open must return >= 3 callers (P13.AGG13-12), got {}",
        n
    );
}

// 2. Java reaching-defs (P14.AGG14-12 control): no `owners` definite FP.
#[test]
fn p18_nonreg_java_reaching_defs_no_field_definite_fp() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "OwnerController.java", OWNER_CONTROLLER_JAVA);
    let (rc, out) = run_tldr(&[
        "reaching-defs",
        &file,
        "processFindForm",
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "tldr reaching-defs rc != 0");
    let v = parse_json(&out);
    let definite: Vec<&str> = v["uninitialized"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|u| u["severity"].as_str() == Some("definite"))
                .filter_map(|u| u["var"].as_str())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !definite.contains(&"owners"),
        "non-regression (P14.AGG14-12): java field `owners` must not be definite-uninit; got {:?}",
        definite
    );
}

// 3. Halstead non-regression: rust legitimate per-function emission preserved (each
//    function appears once, no over-dedup).
#[test]
fn p18_nonreg_rust_halstead_per_function_preserved() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "parse.rs",
        "fn one(a: i32) -> i32 { a + 1 }\nfn two(a: i32) -> i32 { one(a) * 2 }\nfn three(a: i32) -> i32 { two(a) + one(a) }\n",
    );
    let (rc, out) = run_tldr(&["halstead", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr halstead rc != 0");
    let v = parse_json(&out);
    let n = v["functions"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(
        n, 3,
        "non-regression: rust halstead must surface each of the 3 functions once, got {n}"
    );
}

// 4. Walker non-regression: node_modules still excluded under auto-JS/TS-preserve.
#[test]
fn p18_nonreg_walker_node_modules_excluded() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "src/index.ts", "export const x = 1;\n");
    write(
        d.path(),
        "src/node_modules/foo/index.js",
        "module.exports = 1;\n",
    );
    let src = d.path().join("src").display().to_string();
    let (rc, out) = run_tldr(&["loc", &src, "--format", "json"]);
    assert_eq!(rc, 0, "tldr loc rc != 0");
    let v = parse_json(&out);
    let n = v["total_files"].as_u64().unwrap_or(0);
    assert_eq!(
        n, 1,
        "non-regression: node_modules must remain excluded; expected 1 (just src/index.ts), got {}",
        n
    );
}

// 5. Rust loc non-regression: a crates layout still works.
#[test]
fn p18_nonreg_rust_loc_ripgrep_crates() {
    let d = TempDir::new().expect("tempdir");
    for (krate, n) in [("core", 3), ("ignore", 2), ("printer", 4)] {
        for i in 0..n {
            write(
                d.path(),
                &format!("crates/{krate}/src/m{i}.rs"),
                &format!("pub fn f{i}() -> i32 {{ {i} }}\n"),
            );
        }
    }
    let path = d.path().join("crates").display().to_string();
    let (rc, out) = run_tldr(&["loc", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr loc rc != 0");
    let v = parse_json(&out);
    let n = v["total_files"].as_u64().unwrap_or(0);
    assert_eq!(
        n, 9,
        "non-regression: rust loc on a crates layout must surface all 9 files, got {}",
        n
    );
}

// 6. Java importers non-regression (P15.AGG15-3 control).
#[test]
fn p18_nonreg_java_importers_owner() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "src/Owner.java",
        "package demo;\n\npublic class Owner { }\n",
    );
    write(
        d.path(),
        "src/Pet.java",
        "package demo;\n\nimport demo.Owner;\n\npublic class Pet { Owner owner; }\n",
    );
    let repo = d.path().display().to_string();
    let (rc, out) = run_tldr(&["importers", "Owner", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers rc != 0");
    let v = parse_json(&out);
    let total = v["total"].as_u64().unwrap_or(0);
    assert!(
        total >= 1,
        "non-regression: java importers `Owner` must return >= 1 (P15.AGG15-3), got {}",
        total
    );
}

// 7. Go specs non-regression: --from-tests still populates function_name. The inline
//    fixture is a plain `testing` file whose calls sit in the `if` initializer; before
//    exposed-bugs-v1 (TRDD-1VQ21MO3) such a file gave zero functions.
#[test]
fn p18_nonreg_go_specs_from_tests() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "tree_test.go",
        "package httprouter\n\nimport \"testing\"\n\nfunc TestTreeAddAndGet(t *testing.T) {\n\tif got := lookup(\"/hi\"); got != nil {\n\t\tt.Errorf(\"lookup(/hi) = %v, want nil\", got)\n\t}\n}\n\nfunc TestTreeParse(t *testing.T) {\n\tif _, err := parse(\"/a/:b\"); err != nil {\n\t\tt.Fatal(err)\n\t}\n}\n",
    );
    let (rc, out) = run_tldr(&["specs", "--from-tests", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr specs rc != 0");
    let v = parse_json(&out);
    let funcs = v["functions"].as_array().cloned().unwrap_or_default();
    assert!(
        !funcs.is_empty(),
        "non-regression: go specs --from-tests must surface >= 1 function"
    );
    let first = &funcs[0];
    assert!(
        first["function_name"].is_string()
            && !first["function_name"].as_str().unwrap_or("").is_empty(),
        "non-regression: go specs first function must have non-empty function_name"
    );
}
