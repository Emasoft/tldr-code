//! non-judgment-call-bugs-v1 (P17): closes the 6 non-judgment-call bugs
//! flagged by the phase-17 final-review aggregate. The 7th P17 bug
//! (AGG17-7 ts resources name-heuristic) is judgment-call and is
//! deliberately deferred; this milestone covers the others.
//!
//!   1. **AGG17-1 (scala importers package-decl false positive)** —
//!      `tldr importers cats.effect.IO /tmp/repos/scala-cats-effect`
//!      previously returned `total = 1` with the matched line being
//!      `package cats.effect.kernel` at Resource.scala:17 (the file's
//!      *own* package declaration, conflated with an unrelated
//!      `import cats._` wildcard). Fix: in the matcher, restrict the
//!      reverse-prefix rule (`target.starts_with("{}.", import_module)`)
//!      to multi-segment `import_module`, so single-segment top-level
//!      wildcards (`import cats._` → module=`cats`) no longer match
//!      `cats.effect.IO`. In `find_import_line`, also require the
//!      reported line to start with `import` / `use` for the
//!      Scala / Kotlin / Java / Rust families so package declarations
//!      are never reported as the import statement.
//!
//!   2. **AGG17-4 (lua halstead aggregate field)** — already fixed at
//!      HEAD `c62a02b`: the halstead JSON output for both file and
//!      directory invocations carries no `aggregate` key. The audit
//!      treated the absent key as "empty `{}`"; the canonical shape
//!      is `summary{}` only. This test pins absence so a future
//!      schema-drift doesn't reintroduce an empty stub.
//!
//!   3. **AGG17-5 (scala/all clones missing summary key)** —
//!      `tldr clones` previously emitted `stats{}` only. Every other
//!      quality/metric command (smells, debt, loc, api-check, …)
//!      carries a top-level `summary{}` mirror. Fix: ClonesReport's
//!      manual `Serialize` now emits a `summary` field with
//!      `total_clones`, `files_analyzed`, `total_tokens`,
//!      `type{1,2,3}_count`, and `detection_time_ms`.
//!
//!   4. **AGG17-6 (kotlin chop boundary inconsistency)** —
//!      `tldr chop DateTimePeriod.kt parseImpl 305 440` previously
//!      reported `"line 440 is outside function 'parseImpl' (lines
//!      297-460)"` even though 440 ∈ [297,460]. Root cause: empty
//!      slices were unconditionally surfaced as "line outside function"
//!      via `line_outside_with_bounds`, but slices can be empty when
//!      the PDG has no statement node anchored to that line (brace,
//!      blank, multi-line statement). Fix: `line_outside_with_bounds`
//!      now distinguishes within-bounds (emits a clearer "no PDG node
//!      anchored" parse error) from out-of-bounds (keeps the original
//!      "line N is outside function …" message).
//!
//!   5. **AGG17-2 (typescript explain callee corruption)** —
//!      `tldr explain emitter.ts emitWebIdl` previously surfaced 54/270
//!      callees with multi-line source as `name` (e.g. chained method
//!      calls like `arr.flatMap(...).concat`). Root cause:
//!      `extract_name_from_expr`'s fallback returned the full source
//!      text for any non-identifier, non-Python-attribute node. Fix:
//!      explicitly handle TS `member_expression`, Java/C# `field_access`/
//!      `member_access_expression`, Kotlin `navigation_expression`,
//!      Go `selector_expression`, Rust `scoped_identifier`/`field_expression`,
//!      and emit only the trailing property identifier. Also added a
//!      `extract_trailing_identifier` last-resort that walks the subtree
//!      for the rightmost identifier and never emits multi-line source.
//!
//!   6. **AGG17-3 (python coupling drops cross-module edges)** —
//!      `tldr coupling flask/app.py flask/sansio/app.py` previously
//!      returned `total_calls = 0` even though `tldr calls` showed 8+
//!      cross-file edges (Flask inherits from App in sansio; calls go
//!      through `super().method()`). Root cause: the AST-based
//!      `find_cross_calls` only credits a call when the callee name is
//!      both `imports.contains_key`d AND in `defined_names` — that
//!      misses inherited / `super().*` dispatch entirely. Fix: after
//!      AST `find_cross_calls`, augment the count with project
//!      call-graph edges between the two specific files (rooted at the
//!      common ancestor for path consistency). This restores parity
//!      with `tldr calls` for inheritance-driven coupling.
//!
//! TRDD-2U7D9PNS: these tests used to read upstream clones under `/tmp/repos` and
//! silently RETURNED when a clone was missing. They now build a small inline fixture in
//! a temp folder with the code shape each bug needed (numeric thresholds scaled to the
//! fixture) and run the binary cargo built; none depends on a clone.

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn tldr_bin() -> std::path::PathBuf {
    assert_cmd::cargo::cargo_bin!("tldr").to_path_buf()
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

fn parse_json(out: &str) -> serde_json::Value {
    serde_json::from_str(out)
        .map_err(|e| format!("tldr output is not JSON: {}\nstdout: {}", e, out))
        .expect("JSON output")
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

fn dir_of(root: &Path, rel: &str) -> String {
    root.join(rel).display().to_string()
}

/// scala tree for AGG17-1: a file whose OWN package is `cats.effect.kernel` and that
/// holds the unrelated wildcard `import cats._` (the shape of cats-effect's
/// Resource.scala), plus a file importing `cats.effect.kernel.Resource.Pure`.
fn scala_tree() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "Resource.scala",
        "package cats.effect.kernel\n\nimport cats._\n\nobject Resource {\n  def pure(a: Int): Int = a\n}\n",
    );
    put(
        d.path(),
        "Pure.scala",
        "package cats.effect.std\n\nimport cats.effect.kernel.Resource.Pure\n\nobject Use {\n  def run(): Int = 1\n}\n",
    );
    d
}

/// java tree: `demo.owner.Owner` imported by `OwnerController`.
fn java_owner_tree() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "demo/owner/Owner.java",
        "package demo.owner;\n\npublic class Owner {\n    private String name;\n    public String getName() { return name; }\n}\n",
    );
    put(
        d.path(),
        "demo/owner/OwnerController.java",
        "package demo.owner;\n\nimport demo.owner.Owner;\nimport java.util.List;\n\npublic class OwnerController {\n    public String show(Owner o) { return o.getName(); }\n}\n",
    );
    d
}

// ============================================================================
// Bug 1 (AGG17-1): scala importers — package decl is NOT a match for
// an unrelated wildcard query.
// ============================================================================

#[test]
fn agg17_1_scala_importers_no_package_decl_false_positive() {
    let d = scala_tree();
    let repo = dir_of(d.path(), "");
    let (exit, out) = run_tldr(&["importers", "cats.effect.IO", &repo, "--format", "json"]);
    assert_eq!(exit, 0, "importers exit=0; out={}", out);
    let v = parse_json(&out);
    let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(u64::MAX);
    assert_eq!(
        total, 0,
        "no file in the scala fixture actually `import cats.effect.IO`: \
         expected total=0, got total={}, payload={}",
        total, out
    );
    // Control on the same tree: it IS scanned (the sibling query finds its file).
    let (exit, out) = run_tldr(&["importers", "cats.effect", &repo, "--format", "json"]);
    assert_eq!(exit, 0);
    assert_eq!(
        parse_json(&out)["total"].as_u64(),
        Some(1),
        "the same tree must still answer a real query; payload={}",
        out
    );
}

#[test]
fn agg17_1_non_regression_scala_real_subpath_query() {
    // The fix must NOT regress legitimate sub-package matches: a query
    // for `cats.effect` MUST still find files that `import
    // cats.effect.kernel.Resource.Pure` etc. via the forward-prefix
    // rule (`import_module.starts_with("{}.", target)`).
    let d = scala_tree();
    let repo = dir_of(d.path(), "");
    let (exit, out) = run_tldr(&["importers", "cats.effect", &repo, "--format", "json"]);
    assert_eq!(exit, 0);
    let v = parse_json(&out);
    let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(0);
    assert_eq!(
        total, 1,
        "scala importers cats.effect must still match sub-package imports: \
         got total={}",
        total
    );
    let line = v["importers"][0]["import_statement"].as_str().unwrap_or("");
    assert!(
        line.starts_with("import "),
        "the reported line must be an import statement, not a package declaration: {}",
        out
    );
}

#[test]
fn agg17_1_non_regression_java_bare_class_name() {
    // Verify P15-C AGG15-3 (java importers Owner) still works after the
    // matcher tightening for top-level wildcards.
    let d = java_owner_tree();
    let repo = dir_of(d.path(), "");
    let (exit, out) = run_tldr(&["importers", "Owner", &repo, "--format", "json"]);
    assert_eq!(exit, 0);
    let v = parse_json(&out);
    let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(0);
    assert_eq!(
        total, 1,
        "java importers Owner must continue to find FQN matches by last \
         segment (P15-C AGG15-3): got total={}",
        total
    );
}

#[test]
fn agg17_1_non_regression_kotlin_importers() {
    // Kotlin shares the matcher with scala/java; pin a sanity check to
    // catch any cross-language regression.
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "Instants.kt",
        "package demo\n\nimport kotlinx.datetime.Instant\nimport kotlinx.datetime.*\n\nfun now(): Instant = Instant.fromEpochSeconds(0)\n",
    );
    put(
        d.path(),
        "Plain.kt",
        "package demo\n\nimport kotlin.collections.List\n\nfun plain(l: List<Int>): Int = l.size\n",
    );
    let repo = dir_of(d.path(), "");
    let (exit, out) = run_tldr(&["importers", "kotlinx.datetime", &repo, "--format", "json"]);
    assert_eq!(exit, 0);
    let v = parse_json(&out);
    // The fixture has exactly one importing file. (The original asserted only exit 0;
    // the exact total makes an empty answer fail.)
    assert_eq!(
        v.get("total").and_then(|x| x.as_u64()),
        Some(1),
        "kotlin importers kotlinx.datetime must find the 1 importing file; payload={}",
        out
    );
    // Negative check mirroring AGG17-1: a wildcard import (`kotlinx.datetime.*`)
    // must not falsely match an arbitrary FQN query.
    let (exit, out) = run_tldr(&[
        "importers",
        "kotlinx.datetime.Nope",
        &repo,
        "--format",
        "json",
    ]);
    assert_eq!(exit, 0);
    assert_eq!(
        parse_json(&out).get("total").and_then(|x| x.as_u64()),
        Some(0),
        "kotlin importers of an unimported FQN must be 0; payload={}",
        out
    );
}

// ============================================================================
// Bug 2 (AGG17-4): lua halstead aggregate either populated or absent
// (consistent with the canonical `summary{}` schema).
// ============================================================================

#[test]
fn agg17_4_lua_halstead_aggregate_consistent() {
    let d = TempDir::new().expect("tempdir");
    let file = put(
        d.path(),
        "script/files.lua",
        "local m = {}\nlocal files = {}\n\nfunction m.open(uri)\n    files[uri] = { text = '', version = 0 }\n    return files[uri]\nend\n\nfunction m.reset()\n    files = {}\nend\n\nfunction m.count()\n    local n = 0\n    for _ in pairs(files) do\n        n = n + 1\n    end\n    return n\nend\n\nreturn m\n",
    );
    let (exit, out) = run_tldr(&["halstead", &file, "--format", "json"]);
    assert_eq!(exit, 0, "halstead exit=0; out={}", out);
    let v = parse_json(&out);
    // The audit characterised the bug as `aggregate: {}` (empty stub).
    // Acceptable post-fix shapes are: absent key, OR a populated
    // object that mirrors `summary` content. An empty `{}` is NOT
    // acceptable.
    if let Some(agg) = v.get("aggregate") {
        let obj = agg
            .as_object()
            .expect("aggregate, when present, must be an object");
        assert!(
            !obj.is_empty(),
            "aggregate must not be an empty stub when present: payload={}",
            out
        );
    }
    // summary MUST always carry the canonical fields.
    let summary = v.get("summary").and_then(|s| s.as_object()).expect(
        "halstead must always emit a top-level `summary` object; \
         payload looked like: ",
    );
    assert!(
        summary.contains_key("avg_volume"),
        "summary must contain avg_volume; got keys: {:?}",
        summary.keys().collect::<Vec<_>>()
    );
    // The 3 lua functions were really measured.
    assert_eq!(
        summary.get("total_functions").and_then(|x| x.as_u64()),
        Some(3),
        "halstead must measure the 3 lua functions; payload={}",
        out
    );
}

#[test]
fn agg17_4_non_regression_halstead_summary_other_langs() {
    // Pin the same `summary{}` shape on python/rust/java so the
    // schema-consistency property holds across the language matrix.
    let d = TempDir::new().expect("tempdir");
    let pairs: Vec<(String, &str)> = vec![
        (
            put(
                d.path(),
                "src/flask/app.py",
                "class Flask:\n    def __init__(self, name):\n        self.name = name\n\n    def run(self):\n        return self.name\n\n\ndef create_app(name):\n    return Flask(name)\n",
            ),
            "python",
        ),
        (
            put(
                d.path(),
                "crates/regex/src/lib.rs",
                "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\npub fn twice(a: i32) -> i32 {\n    add(a, a)\n}\n",
            ),
            "rust",
        ),
        (
            put(
                d.path(),
                "owner/OwnerController.java",
                "package demo;\n\npublic class OwnerController {\n    public String show(int id) { return \"owner\" + id; }\n    public String list() { return \"owners\"; }\n}\n",
            ),
            "java",
        ),
    ];
    for (path, lang) in &pairs {
        let (exit, out) = run_tldr(&["halstead", path, "--format", "json"]);
        assert_eq!(exit, 0, "halstead {} exit=0; out={}", lang, out);
        let v = parse_json(&out);
        let summary = v
            .get("summary")
            .and_then(|s| s.as_object())
            .ok_or_else(|| format!("halstead {} must emit summary; out={}", lang, out))
            .expect("halstead summary object");
        assert!(
            summary.contains_key("avg_volume"),
            "halstead {} summary must contain avg_volume",
            lang
        );
        assert!(
            summary
                .get("total_functions")
                .and_then(|x| x.as_u64())
                .unwrap_or(0)
                >= 1,
            "halstead {} must measure at least one function; out={}",
            lang,
            out
        );
        // No empty `aggregate` stub on any language.
        if let Some(agg) = v.get("aggregate") {
            assert!(
                agg.as_object().map(|o| !o.is_empty()).unwrap_or(true),
                "halstead {} must not emit an empty aggregate stub",
                lang
            );
        }
    }
}

// ============================================================================
// Bug 3 (AGG17-5): clones top-level summary key.
// ============================================================================

const PY_DUP: &str = "def total_a(items):\n    result = 0\n    for item in items:\n        if item > 0:\n            result = result + item * 2\n    return result\n\n\ndef total_b(values):\n    acc = 0\n    for value in values:\n        if value > 0:\n            acc = acc + value * 2\n    return acc\n";
const RS_DUP: &str = "pub fn total_a(items: &[i32]) -> i32 {\n    let mut result = 0;\n    for item in items {\n        if *item > 0 {\n            result = result + item * 2;\n        }\n    }\n    result\n}\n\npub fn total_b(values: &[i32]) -> i32 {\n    let mut acc = 0;\n    for value in values {\n        if *value > 0 {\n            acc = acc + value * 2;\n        }\n    }\n    acc\n}\n";
const SCALA_DUP: &str = "object Dup {\n  def totalA(items: List[Int]): Int = {\n    var result = 0\n    for (item <- items) {\n      if (item > 0) {\n        result = result + item * 2\n      }\n    }\n    result\n  }\n\n  def totalB(values: List[Int]): Int = {\n    var acc = 0\n    for (value <- values) {\n      if (value > 0) {\n        acc = acc + value * 2\n      }\n    }\n    acc\n  }\n}\n";

/// Two files with the same body: the smallest tree `clones` reports pairs for.
fn two_copies(d: &Path, rel_dir: &str, name_a: &str, name_b: &str, body_a: &str, body_b: &str) {
    put(d, &format!("{rel_dir}/{name_a}"), body_a);
    put(d, &format!("{rel_dir}/{name_b}"), body_b);
}

#[test]
fn agg17_5_scala_clones_has_summary_key() {
    let d = TempDir::new().expect("tempdir");
    two_copies(
        d.path(),
        "core",
        "Dup.scala",
        "Dup2.scala",
        SCALA_DUP,
        SCALA_DUP,
    );
    let repo = dir_of(d.path(), "core");
    let (exit, out) = run_tldr(&["clones", &repo, "--format", "json"]);
    assert_eq!(exit, 0, "clones exit=0; out={}", out);
    let v = parse_json(&out);
    let summary = v
        .get("summary")
        .and_then(|s| s.as_object())
        .ok_or_else(|| "clones must emit `summary` object on scala".to_string())
        .expect("clones summary object");
    for key in &[
        "total_clones",
        "files_analyzed",
        "type1_count",
        "type2_count",
        "type3_count",
    ] {
        assert!(
            summary.contains_key(*key),
            "scala clones.summary must contain `{}`; got keys: {:?}",
            key,
            summary.keys().collect::<Vec<_>>()
        );
    }
    assert_eq!(
        summary.get("total_clones").and_then(|x| x.as_u64()),
        Some(4),
        "the two identical scala files hold 4 clone pairs; payload={}",
        out
    );
}

#[test]
fn agg17_5_non_regression_clones_summary_multi_lang() {
    // The summary schema must be uniform across java/python/rust/c.
    let d = TempDir::new().expect("tempdir");
    let java = "public class A {\n    public int totalA(int[] items) {\n        int result = 0;\n        for (int item : items) {\n            if (item > 0) {\n                result = result + item * 2;\n            }\n        }\n        return result;\n    }\n}\n";
    let java_b = java.replace("class A", "class B");
    let c = "int total_a(int *items, int n) {\n    int result = 0;\n    for (int i = 0; i < n; i++) {\n        if (items[i] > 0) {\n            result = result + items[i] * 2;\n        }\n    }\n    return result;\n}\n";
    two_copies(d.path(), "java", "A.java", "B.java", java, &java_b);
    two_copies(d.path(), "py", "dup.py", "dup2.py", PY_DUP, PY_DUP);
    two_copies(d.path(), "rs", "dup.rs", "dup2.rs", RS_DUP, RS_DUP);
    two_copies(d.path(), "c", "a.c", "b.c", c, c);
    // (folder, language, clone pairs the fixture holds)
    let dirs: &[(&str, &str, u64)] = &[
        ("java", "java", 1),
        ("py", "python", 4),
        ("rs", "rust", 4),
        ("c", "c", 1),
    ];
    for (dir, lang, pairs) in dirs {
        let repo = dir_of(d.path(), dir);
        let (exit, out) = run_tldr(&["clones", &repo, "--format", "json"]);
        assert_eq!(exit, 0, "clones {} exit=0", lang);
        let v = parse_json(&out);
        let summary = v
            .get("summary")
            .and_then(|s| s.as_object())
            .ok_or_else(|| format!("clones {} must emit summary", lang))
            .expect("clones summary object");
        assert!(
            summary.contains_key("total_clones"),
            "clones {} summary must contain total_clones",
            lang
        );
        assert_eq!(
            summary.get("total_clones").and_then(|x| x.as_u64()),
            Some(*pairs),
            "clones {} summary.total_clones; payload={}",
            lang,
            out
        );
    }
}

// ============================================================================
// Bug 4 (AGG17-6): chop boundary report is consistent with explain.
// ============================================================================

/// A `parseImpl` kotlin function of 75 lines (3..77), many statements.
fn kotlin_period() -> String {
    let mut s = String::from(
        "package demo\n\nprivate fun parseImpl(text: String): Int {\n    var total = 0\n    var index = 0\n",
    );
    for i in 1..=14 {
        s.push_str(&format!(
            "    val part{i} = text.length + {i}\n    if (part{i} > 3) {{\n        total += part{i}\n    }}\n    index += 1\n"
        ));
    }
    s.push_str("    return total + index\n}\n");
    s
}

#[test]
fn agg17_6_kotlin_chop_within_bounds_does_not_say_outside() {
    let d = TempDir::new().expect("tempdir");
    let kt = put(
        d.path(),
        "core/common/src/DateTimePeriod.kt",
        &kotlin_period(),
    );
    // First confirm explain reports the function bounds.
    let (exit_e, out_e) = run_tldr(&["explain", &kt, "parseImpl", "--format", "json"]);
    assert_eq!(exit_e, 0);
    let v_e = parse_json(&out_e);
    let line_start = v_e.get("line").and_then(|x| x.as_u64()).unwrap_or(0);
    let line_end = v_e.get("line_end").and_then(|x| x.as_u64()).unwrap_or(0);
    assert!(line_start > 0 && line_end > line_start, "explain bounds");
    assert_eq!((line_start, line_end), (3, 77), "fixture function bounds");
    // Chop with two lines INSIDE the function bounds.
    let inner_a = (line_start + 8).to_string();
    let inner_b = (line_end - 20).to_string();
    let (exit_c, out_c) = run_tldr(&[
        "chop",
        &kt,
        "parseImpl",
        &inner_a,
        &inner_b,
        "--format",
        "json",
    ]);
    assert_eq!(exit_c, 0);
    let v_c = parse_json(&out_c);
    let explanation = v_c
        .get("explanation")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    // The post-fix invariant: when the line is INSIDE the function
    // bounds reported by explain, chop must NOT claim it is "outside
    // function". Either the chop succeeds (path found) OR the
    // explanation acknowledges the line is "within function" but no
    // PDG node is anchored there.
    let success = v_c
        .get("path_exists")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    assert!(
        success
            || explanation.contains("within function")
            || !explanation.contains("outside function"),
        "kotlin chop within bounds [{}..{}] must not report 'outside function'; \
         explanation={}",
        inner_a,
        inner_b,
        explanation
    );
    // The chop really ran on the function (an empty/failed run has no explanation).
    assert!(
        !explanation.is_empty(),
        "chop must explain its result; payload={}",
        out_c
    );
}

#[test]
fn agg17_6_chop_outside_bounds_still_reports_outside() {
    // The fix must NOT silence the legitimate "outside function"
    // diagnostic when the line truly is outside the function bounds.
    let d = TempDir::new().expect("tempdir");
    // 60 module constants push `Flask.full_dispatch_request` to line 65.
    let mut src = String::from("import os\n\n");
    for i in 1..=60 {
        src.push_str(&format!("VALUE_{i} = {i}\n"));
    }
    src.push_str("\nclass Flask:\n    def full_dispatch_request(self, request):\n        rv = self.preprocess_request(request)\n        if rv is None:\n            rv = self.dispatch_request(request)\n        return self.finalize_request(rv)\n\n    def preprocess_request(self, request):\n        return None\n\n    def dispatch_request(self, request):\n        return request\n\n    def finalize_request(self, rv):\n        return rv\n");
    let py = put(d.path(), "src/flask/app.py", &src);
    let (exit_e, out_e) = run_tldr(&[
        "explain",
        &py,
        "Flask.full_dispatch_request",
        "--format",
        "json",
    ]);
    assert_eq!(exit_e, 0);
    let v_e = parse_json(&out_e);
    let line_start = v_e.get("line").and_then(|x| x.as_u64()).unwrap_or(0);
    // The original skipped the test when the function was near the top of the file.
    assert!(
        line_start >= 50,
        "fixture function must start at line >= 50; got {}",
        line_start
    );
    let outside_a = (line_start - 50).to_string();
    let outside_b = (line_start - 10).to_string();
    let (exit_c, out_c) = run_tldr(&[
        "chop",
        &py,
        "Flask.full_dispatch_request",
        &outside_a,
        &outside_b,
        "--format",
        "json",
    ]);
    assert_eq!(exit_c, 0);
    let v_c = parse_json(&out_c);
    let explanation = v_c
        .get("explanation")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    assert!(
        explanation.contains("outside function") || explanation.contains("could not"),
        "python chop with lines {}/{} far below function start {} must still \
         emit a diagnostic mentioning outside-function; got explanation={}",
        outside_a,
        outside_b,
        line_start,
        explanation
    );
}

// ============================================================================
// Bug 5 (AGG17-2): typescript explain callees are clean identifiers,
// not multi-line source text.
// ============================================================================

#[test]
fn agg17_2_ts_explain_callees_no_newlines() {
    let d = TempDir::new().expect("tempdir");
    let ts = put(
        d.path(),
        "src/build/emitter.ts",
        "export function emitWebIdl(arr: string[][], opts: Options): string {\n    const flat = arr\n        .flatMap((x) => x.map((y) => y.trim()))\n        .concat([\"a\", \"b\"])\n        .filter((z) => z.length > 0);\n    const out = flat\n        .map((s) => s.toUpperCase())\n        .join(\n            \"\\n\"\n        );\n    printHeader(opts.name);\n    opts.writer.write(out);\n    return String(out.length) + helper(out);\n}\nfunction helper(s: string): string {\n    return s.padEnd(4);\n}\nfunction printHeader(n: string): void {\n    console.log(n);\n}\n",
    );
    let (exit, out) = run_tldr(&["explain", &ts, "emitWebIdl", "--format", "json"]);
    assert_eq!(exit, 0, "ts explain exit=0");
    let v = parse_json(&out);
    let callees = v
        .get("callees")
        .and_then(|c| c.as_array())
        .ok_or_else(|| "ts explain must emit callees array".to_string())
        .expect("callees array");
    assert_eq!(
        callees.len(),
        11,
        "ts explain emitWebIdl must produce 11 callees (the chained multi-line calls \
         flatMap/concat/filter/map/join/... plus printHeader/write/String/helper); got {}",
        callees.len()
    );
    let mut corrupted = 0usize;
    for c in callees {
        let name = c.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if name.contains('\n') || name.contains('\r') {
            corrupted += 1;
        }
        // Also reject obviously wrong shapes: full source with parens.
        if name.contains('(') && name.len() > 80 {
            corrupted += 1;
        }
    }
    assert_eq!(
        corrupted,
        0,
        "ts explain callees must contain no multi-line / source-text names; \
         found {} corrupted entries out of {}",
        corrupted,
        callees.len()
    );
}

#[test]
fn agg17_2_non_regression_js_explain_callees_clean() {
    let d = TempDir::new().expect("tempdir");
    let js = put(
        d.path(),
        "lib/application.js",
        "var app = exports = module.exports = {};\n\napp.render = function render(name, options, callback) {\n  var cache = this.cache;\n  var done = callback;\n  var opts = options;\n  var view = this.lookupView(name)\n    .resolve(opts)\n    .normalize(\n      name\n    );\n  tryRender(view, opts, done);\n  this.emit('render', name);\n};\n\nfunction tryRender(view, options, callback) {\n  try {\n    view.render(options, callback);\n  } catch (err) {\n    callback(err);\n  }\n}\n",
    );
    let (exit, out) = run_tldr(&["explain", &js, "render", "--format", "json"]);
    assert_eq!(exit, 0);
    let v = parse_json(&out);
    let callees = v
        .get("callees")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default();
    // The chained multi-line call must have been resolved to clean names.
    let names: Vec<&str> = callees.iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(
        names,
        vec!["normalize", "resolve", "lookupView", "tryRender", "emit"],
        "js explain callees of render; payload={}",
        out
    );
    let mut corrupted = 0usize;
    for c in &callees {
        let name = c.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if name.contains('\n') {
            corrupted += 1;
        }
    }
    assert_eq!(
        corrupted, 0,
        "js explain callees must contain no multi-line names"
    );
}

#[test]
fn agg17_2_non_regression_swift_explain_callees_no_corruption() {
    // P14-C swift explain callee file attribution must continue to
    // produce clean identifier names. The new extract_name_from_expr
    // fallbacks add a `navigation_expression` arm — verify swift
    // didn't regress.
    let d = TempDir::new().expect("tempdir");
    let swift = put(
        d.path(),
        "Benchmarks/Sources/benchmark-tool/main.swift",
        "import Foundation\n\nstruct Heap {\n    var items: [Int] = []\n    mutating func insert(_ x: Int) {\n        items.append(x)\n        items.sort()\n    }\n}\n\nfunc runBenchmark(count: Int) -> Int {\n    var heap = Heap()\n    for i in 0..<count {\n        heap.insert(i)\n    }\n    print(heap.items.count)\n    return heap.items.map { $0 * 2 }.reduce(0, +)\n}\n\nfunc main() {\n    let r = runBenchmark(count: 10)\n    Foundation.exit(Int32(r))\n}\n",
    );
    let (exit, out) = run_tldr(&["structure", &swift, "--format", "json"]);
    assert_eq!(exit, 0, "swift structure exit=0; out={}", out);
    let v = parse_json(&out);
    let files = v
        .get("files")
        .and_then(|f| f.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(files.len(), 1, "structure must list the fixture file");
    // swift `structure` lists its top-level functions under `definitions`
    // (kind `function`); it has no `functions` key.
    let names: Vec<String> = files[0]
        .get("definitions")
        .and_then(|f| f.as_array())
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|d| d.get("kind").and_then(|k| k.as_str()) == Some("function"))
        .filter_map(|d| d.get("name").and_then(|x| x.as_str()).map(String::from))
        .collect();
    assert_eq!(names, vec!["runBenchmark", "main"]);
    let mut seen_callees = 0usize;
    for name in names.iter().take(3) {
        let (exit_e, out_e) = run_tldr(&["explain", &swift, name, "--format", "json"]);
        assert_eq!(exit_e, 0, "swift explain {} exit=0; out={}", name, out_e);
        let v_e = parse_json(&out_e);
        let cs = v_e
            .get("callees")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        for c in &cs {
            if let Some(n) = c.get("name").and_then(|x| x.as_str()) {
                seen_callees += 1;
                assert!(
                    !n.contains('\n'),
                    "swift explain callee names must not contain newlines: {}",
                    n
                );
            }
        }
    }
    assert_eq!(
        seen_callees, 8,
        "the two swift functions have 5 + 3 callees; none checked means the test did nothing"
    );
}

// ============================================================================
// Bug 6 (AGG17-3): python coupling captures cross-module call edges.
// ============================================================================

#[test]
fn agg17_3_python_coupling_cross_module_edges() {
    let d = TempDir::new().expect("tempdir");
    let b = put(
        d.path(),
        "src/flask/sansio/app.py",
        "class App:\n    def __init__(self, name):\n        self.name = name\n\n    def make_config(self):\n        return {\"name\": self.name}\n\n    def add_url_rule(self, rule):\n        return rule\n\n    def create_jinja_environment(self):\n        return None\n",
    );
    let a = put(
        d.path(),
        "src/flask/app.py",
        "from .sansio.app import App\n\n\nclass Flask(App):\n    def __init__(self, name):\n        super().__init__(name)\n        self.rules = []\n\n    def make_config(self):\n        cfg = super().make_config()\n        cfg[\"debug\"] = True\n        return cfg\n\n    def route(self, rule):\n        self.add_url_rule(rule)\n        return rule\n\n    def setup(self):\n        env = self.create_jinja_environment()\n        return env\n",
    );
    let (exit, out) = run_tldr(&["coupling", &a, &b, "--format", "json"]);
    assert_eq!(exit, 0, "python coupling exit=0");
    let v = parse_json(&out);
    let total = v.get("total_calls").and_then(|x| x.as_u64()).unwrap_or(0);
    assert_eq!(
        total, 4,
        "python coupling app.py↔sansio/app.py must surface the 4 cross-module \
         calls (Flask inherits from App and dispatches via super()); got \
         total_calls={}",
        total
    );
    // Spot-check that at least one call's callee is an `App.*` method,
    // confirming the augmentation actually caught inheritance-driven
    // edges (not just AST-walker regression).
    let a_to_b = v
        .get("a_to_b")
        .and_then(|x| x.get("calls"))
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default();
    let app_calls = a_to_b
        .iter()
        .filter(|c| {
            c.get("callee")
                .and_then(|x| x.as_str())
                .map(|s| s.starts_with("App."))
                .unwrap_or(false)
        })
        .count();
    assert_eq!(
        app_calls, 4,
        "python coupling must surface the 4 inherited `App.*` callees; got {}",
        app_calls
    );
}

#[test]
fn agg17_3_non_regression_java_coupling_param_typed() {
    // P13-A AGG13-6 must continue to hold: OwnerController × Owner
    // (parameter-typed method receivers) returns ≥ 5 cross-calls.
    let d = TempDir::new().expect("tempdir");
    let o = put(
        d.path(),
        "src/main/java/demo/Owner.java",
        "package demo;\n\npublic class Owner {\n    private String name;\n    private String city;\n\n    public String getName() { return name; }\n    public String getCity() { return city; }\n    public void setName(String n) { this.name = n; }\n    public void setCity(String c) { this.city = c; }\n    public boolean isNew() { return name == null; }\n}\n",
    );
    let oc = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        "package demo;\n\npublic class OwnerController {\n    public String show(Owner owner) {\n        String n = owner.getName();\n        String c = owner.getCity();\n        owner.setName(n + \"!\");\n        owner.setCity(c + \"!\");\n        if (owner.isNew()) {\n            return \"new\";\n        }\n        return n + c;\n    }\n}\n",
    );
    let (exit, out) = run_tldr(&["coupling", &oc, &o, "--format", "json"]);
    assert_eq!(exit, 0);
    let v = parse_json(&out);
    let total = v.get("total_calls").and_then(|x| x.as_u64()).unwrap_or(0);
    assert_eq!(
        total, 5,
        "AGG13-6 java OwnerController×Owner must surface the 5 cross-calls \
         (parameter-typed receivers; the fixture has 5 call sites, each counted \
         once: the file walk and the call graph find the same calls, and a call \
         both find is one call, no-double-count-v1); got {}",
        total
    );
}

#[test]
fn agg17_3_non_regression_no_intra_file_double_count() {
    // The augmentation must NOT inflate counts with intra-file edges.
    // Coupling a file with itself should still yield total_calls = 0
    // (or self-coupling sentinel in the existing handler), and a
    // narrow file pair from the same dir must have a sane count.
    let d = TempDir::new().expect("tempdir");
    let a = put(
        d.path(),
        "lib/application.js",
        "var app = exports = module.exports = {};\n\napp.render = function render(name, options, callback) {\n  var cache = this.cache;\n  var done = callback;\n  var opts = options;\n  var view = this.lookupView(name)\n    .resolve(opts)\n    .normalize(\n      name\n    );\n  tryRender(view, opts, done);\n  this.emit('render', name);\n};\n\nfunction tryRender(view, options, callback) {\n  try {\n    view.render(options, callback);\n  } catch (err) {\n    callback(err);\n  }\n}\n",
    );
    let b = put(
        d.path(),
        "lib/express.js",
        "var proto = require('./application');\n\nexports = module.exports = createApplication;\n\nfunction createApplication() {\n  var app = function () {};\n  app.init = function () { return proto.render('x', {}, function () {}); };\n  return app;\n}\n",
    );
    let (exit, out) = run_tldr(&["coupling", &a, &b, "--format", "json"]);
    assert_eq!(exit, 0);
    let v = parse_json(&out);
    let total = v.get("total_calls").and_then(|x| x.as_u64()).unwrap_or(0);
    // The fixture has ONE cross-module call (createApplication -> render); the
    // intra-file edges of application.js (render -> tryRender) must not be added.
    // (The original only bounded the count: `total < 200` — "Hard upper bound: even
    // worst-case the project call graph augmentation should not surface > 200 cross
    // calls between two small express modules. The pre-fix count was ≥ 0; we just
    // sanity-check we didn't blow up.")
    assert_eq!(
        total, 1,
        "express coupling app↔express.js cross-calls must stay at the 1 real \
         cross-module call; got {}",
        total
    );
}
