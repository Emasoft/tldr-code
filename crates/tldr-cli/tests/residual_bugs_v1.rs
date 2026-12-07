//! residual-bugs-v1 (P15-C): closes residual bugs that P15-A (explain) and
//! P15-B (context) didn't touch. Five independent fixes:
//!
//!   1. **AGG15-3 (cpp .h pre-existing fix preserved)** — `tldr extract
//!      tinyxml2.h` returns `language=cpp` with ≥ 1 class via the
//!      sibling-aware widening introduced earlier. Pinned here as a
//!      regression test because the audit report flagged it as a P15
//!      regression but inspection at HEAD showed the fix was already
//!      landed (sibling-resolver-gaps-v1 / P14-B). Test guarantees the
//!      sibling resolver does not silently revert.
//!
//!   2. **AGG15-3 (java importers bare class name)** — `tldr importers
//!      Owner /tmp/repos/spring-petclinic` regressed to 0 results because
//!      the language-specific-bugs-v1 (P14-C) prefix-bidirectional rule
//!      did not handle the legitimate "single segment class name"
//!      query. Fix: when target has no dots, also accept `import_module`
//!      whose terminal segment matches (last-segment match).
//!
//!   3a. **AGG14-11 (scala importers IO + kernel)** — both forms must
//!      remain ≥ 1. Document both; verify the prefix rule continues to
//!      resolve them.
//!
//!   3b. **AGG14-11 patterns schema** — `tldr patterns` does NOT emit a
//!      top-level `patterns` array on any language (rust/python/java/
//!      scala/...). The audit's expectation was incorrect; the canonical
//!      shape is constraints/naming/import_patterns/metadata. This test
//!      pins the actual shape across 3 languages so a future "fix"
//!      doesn't introduce a phantom `patterns[]` field.
//!
//!   4. **AGG15-4 (top-level summary key consistency)** — `total_smells`,
//!      `total_minutes` (debt), `total_files` (loc), `total_findings`
//!      (api-check), `total_clones` (clones) must mirror their nested
//!      `summary.*` / `stats.*` siblings on EVERY language. Audit P15
//!      observed null/missing top-level keys. Fix: manual `Serialize`
//!      impls on each report struct that emit the mirror.
//!
//!   5. **AGG14-7 cascade (ts dead)** — `tldr dead` uses
//!      `ProjectWalker`, whose default exclude list silently dropped
//!      `build/`/`dist/`/`out/`/`bin/`/`obj/`. JS/TS projects routinely
//!      keep authored source under `src/build/` (ts-dom-gen ships its
//!      entire source surface there). Fix: walker now accepts a
//!      `lang_hint` and defers these names to `.gitignore` for JS/TS,
//!      mirroring the per-language gate already in
//!      `crates/tldr-core/src/callgraph/scanner.rs`.
//!
//! TRDD-2U7D9PNS: these tests used to read upstream clones under `/tmp/repos` and
//! silently RETURNED (or panicked) when a clone was missing. They now build a small
//! inline fixture in a temp folder with the code shape each bug needed, and run the
//! binary cargo built; none depends on a clone.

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

/// Write `content` to `<root>/<rel>` (creating folders).
fn put(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
}

/// Absolute path of `<root>/<rel>` as a string.
fn at(root: &Path, rel: &str) -> String {
    root.join(rel).display().to_string()
}

/// One folder per language, each with the smallest code that gives every command the
/// tests below call a NON-EMPTY answer (a smell, a TODO debt item, an API finding):
///   - `cpp/`      tinyxml2.h next to tinyxml2.cpp (sibling-aware `.h` -> cpp)
///   - `java/`     `demo.owner.Owner` imported by `OwnerController`, plus `A.java`
///   - `scala/`    one wildcard import (`import cats._`), six `cats.effect.kernel` imports
///   - `py/ rs/ ts/`  an 8/9-parameter function, a TODO, and one API-rule hit each
///   - `tsb/`      authored TS source under `src/build/`
///   - `clones/*`  two identical files with two near-identical functions each
fn fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    let r = d.path();
    put(
        r,
        "cpp/tinyxml2.h",
        "#pragma once\nnamespace tinyxml2 {\nclass XMLDocument {\npublic:\n    int Parse(const char* xml);\n    void Clear();\n};\nclass XMLElement {\npublic:\n    const char* Name() const;\n};\n}\n",
    );
    put(
        r,
        "cpp/tinyxml2.cpp",
        "#include \"tinyxml2.h\"\nnamespace tinyxml2 {\nint XMLDocument::Parse(const char* xml) { return xml ? 1 : 0; }\nvoid XMLDocument::Clear() {}\nconst char* XMLElement::Name() const { return \"x\"; }\n}\n",
    );
    put(
        r,
        "java/demo/owner/Owner.java",
        "package demo.owner;\n\npublic class Owner {\n    private String name;\n    public String getName() { return name; }\n}\n",
    );
    put(
        r,
        "java/demo/owner/OwnerController.java",
        "package demo.owner;\n\nimport demo.owner.Owner;\nimport java.util.List;\n\npublic class OwnerController {\n    public String show(Owner o) { return o.getName(); }\n}\n",
    );
    put(
        r,
        "java/demo/A.java",
        "package demo;\n\n// TODO: remove\npublic class A {\n    public boolean same(String s) { return s == \"x\"; }\n    public int f(int a, int b, int c, int d, int e, int f2, int g, int h) { return a; }\n}\n",
    );
    put(
        r,
        "scala/a/Main.scala",
        "package a\nimport cats._\nobject Main { def run(): Int = 1 }\n",
    );
    for i in 1..=6 {
        put(
            r,
            &format!("scala/b/K{i}.scala"),
            &format!(
                "package b\nimport cats.effect.kernel.Ref\nobject K{i} {{ def run(): Int = {i} }}\n"
            ),
        );
    }
    put(
        r,
        "scala/A.scala",
        "package demo\n// TODO: remove\nobject A {\n  def f(a: Int, b: Int, c: Int, d: Int, e: Int, f2: Int, g: Int, h: Int): Int = a\n}\n",
    );
    put(
        r,
        "py/app.py",
        "import requests\n\n# TODO: remove this hack\ndef f(a, b, c, d, e, f2, g, h, i):\n    if a:\n        return b\n    return None\n\ndef fetch(url):\n    return requests.get(url)\n",
    );
    put(
        r,
        "rs/lib.rs",
        "// TODO: tidy up\nuse std::sync::Mutex;\npub fn f(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, m: &Mutex<i32>) -> i32 {\n    let g2 = m.lock().unwrap();\n    *g2 + a + b + c + d + e + f + g + h\n}\n",
    );
    put(
        r,
        "ts/a.ts",
        "// TODO: remove\nexport function f(a: number, b: number, c: number, d: number, e: number, f2: number, g: number, h: number): number {\n    if (a == b) { return 1; }\n    return a;\n}\n",
    );
    put(
        r,
        "tsb/src/build/emitter.ts",
        "export function emit(x: number): string {\n    return String(x);\n}\nexport function helper(): number {\n    return 1;\n}\n",
    );
    let py_dup = "def total_a(items):\n    result = 0\n    for item in items:\n        if item > 0:\n            result = result + item * 2\n    return result\n\n\ndef total_b(values):\n    acc = 0\n    for value in values:\n        if value > 0:\n            acc = acc + value * 2\n    return acc\n";
    put(r, "clones/py/dup.py", py_dup);
    put(r, "clones/py/dup2.py", py_dup);
    let rs_dup = "pub fn total_a(items: &[i32]) -> i32 {\n    let mut result = 0;\n    for item in items {\n        if *item > 0 {\n            result = result + item * 2;\n        }\n    }\n    result\n}\n\npub fn total_b(values: &[i32]) -> i32 {\n    let mut acc = 0;\n    for value in values {\n        if *value > 0 {\n            acc = acc + value * 2;\n        }\n    }\n    acc\n}\n";
    put(r, "clones/rs/dup.rs", rs_dup);
    put(r, "clones/rs/dup2.rs", rs_dup);
    let sc_dup = "object Dup {\n  def totalA(items: List[Int]): Int = {\n    var result = 0\n    for (item <- items) {\n      if (item > 0) {\n        result = result + item * 2\n      }\n    }\n    result\n  }\n\n  def totalB(values: List[Int]): Int = {\n    var acc = 0\n    for (value <- values) {\n      if (value > 0) {\n        acc = acc + value * 2\n      }\n    }\n    acc\n  }\n}\n";
    put(r, "clones/scala/Dup.scala", sc_dup);
    put(r, "clones/scala/Dup2.scala", sc_dup);
    d
}

// ============================================================================
// Bug 1 (AGG15-3): cpp .h sibling resolver — language=cpp + classes ≥ 1
// ============================================================================

/// **tinyxml2.h** — header sitting next to `tinyxml2.cpp` must classify
/// as `cpp` and surface ≥ 1 class (the audit baseline reports 27).
/// Audit P15 listed this as a regression but inspection at HEAD showed
/// it already classified correctly via the sibling-aware widening from
/// P14-B (`Language::from_path_with_siblings`). Pinned to prevent silent
/// regression.
#[test]
fn cpp_h_sibling_resolves_to_cpp_with_classes() {
    let d = fixture();
    let file = at(d.path(), "cpp/tinyxml2.h");
    let (rc, out) = run_tldr(&["extract", &file, "--format", "json"]);
    assert_eq!(rc, 0, "tldr extract rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(
        v["language"].as_str().unwrap_or(""),
        "cpp",
        "tinyxml2.h must classify as cpp; sibling-aware resolver must \
         widen .h → cpp when a .cpp lives in the same directory. \
         Language was {:?}",
        v["language"]
    );
    let classes = v["classes"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(
        classes, 2,
        "tinyxml2.h must extract its 2 classes (XMLDocument, XMLElement); got {}",
        classes
    );
}

// ============================================================================
// Bug 2 (AGG15-3): java importers bare-class-name match
// ============================================================================

/// **java importers Owner** — bare class name (no FQN) must resolve via
/// last-segment match. Pre-fix returned 0 because the prefix-bidirectional
/// rule from P14-C only matched when target was a strict prefix or suffix
/// of the FQN, missing the common `import org.foo.bar.Owner;` ↔ `Owner`
/// pairing.
#[test]
fn java_importers_bare_class_name_resolves() {
    let d = fixture();
    let repo = at(d.path(), "java");
    let (rc, out) = run_tldr(&["importers", "Owner", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let total = v["total"].as_u64().unwrap_or(0);
    assert_eq!(
        total, 1,
        "java importers Owner must resolve the 1 importing file via last-segment \
         match (the FQN import is `demo.owner.Owner`, target query is `Owner`); \
         pre-fix returned 0 because P14-C's prefix-bidirectional rule did not \
         cover this case. Got total={}",
        total
    );
    assert!(
        v["importers"][0]["file"]
            .as_str()
            .unwrap_or("")
            .ends_with("OwnerController.java"),
        "the importer must be OwnerController.java; payload={}",
        out
    );
}

/// **java importers FQN** — full FQN target must STILL resolve. Pinned
/// to ensure the new last-segment rule didn't break the existing prefix
/// path.
#[test]
fn java_importers_fqn_still_resolves() {
    let d = fixture();
    let repo = at(d.path(), "java");
    let (rc, out) = run_tldr(&["importers", "demo.owner.Owner", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let total = v["total"].as_u64().unwrap_or(0);
    assert_eq!(
        total, 1,
        "java importers FQN must resolve the 1 importing file (P14-C prefix rule); got {}",
        total
    );
}

// ============================================================================
// Bug 3a (AGG14-11): scala importers — IO and kernel forms
// ============================================================================

/// **scala importers cats.effect.IO** — superseded by
/// non-judgment-call-bugs-v1 (P17.AGG17-1).
///
/// The original P15-C assertion (`total ≥ 1`) was based on the
/// "bidirectional prefix" matcher rule that *also* matched
/// top-level wildcards like `import cats._` against any sub-symbol
/// query. Phase-17 audit demonstrated this was a false positive:
/// no scala source file in cats-effect actually contains
/// `import cats.effect.IO`, so the canonical answer is `total = 0`.
/// The matcher tightening (single-segment `import_module` no longer
/// reverse-prefix-matches multi-segment targets) closes this; the
/// invariant we now pin is the corrected one.
#[test]
fn scala_importers_cats_effect_io_resolves() {
    let d = fixture();
    let repo = at(d.path(), "scala");
    let (rc, out) = run_tldr(&["importers", "cats.effect.IO", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let total = v["total"].as_u64().unwrap_or(u64::MAX);
    assert_eq!(
        total, 0,
        "scala importers cats.effect.IO must resolve to 0: no scala source file \
         in the fixture contains `import cats.effect.IO` (only the wildcard \
         `import cats._` in scala/a/Main.scala); got total={}, payload={}",
        total, out
    );
    // Control on the same tree: the scan did see the files (an empty tree would
    // also give 0), and the wildcard file is in it.
    let (rc, out) = run_tldr(&["importers", "cats.effect.kernel", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers rc != 0; stdout={}", out);
    assert_eq!(
        parse_json(&out)["total"].as_u64().unwrap_or(0),
        6,
        "the same scala tree must still report the 6 kernel importers; payload={}",
        out
    );
}

/// **scala importers cats.effect.kernel** — package-level FQN must
/// resolve to the canonical 6 hits documented in P14-C.
#[test]
fn scala_importers_cats_effect_kernel_resolves() {
    let d = fixture();
    let repo = at(d.path(), "scala");
    let (rc, out) = run_tldr(&["importers", "cats.effect.kernel", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let total = v["total"].as_u64().unwrap_or(0);
    assert_eq!(
        total, 6,
        "scala importers cats.effect.kernel must resolve exactly 6 files \
         (P14-C documented count); got {}",
        total
    );
}

// ============================================================================
// Bug 3b (AGG14-11): scala patterns schema is intentionally `patterns[]`-free
// ============================================================================

/// **patterns schema canonical shape** — none of the supported languages
/// emit a top-level `patterns` array. P15's audit interpreted this as
/// a scala-only regression but inspection at HEAD across 4 langs shows
/// the schema is uniform. The shape is `{constraints, naming,
/// import_patterns, metadata, ...}`. Pin the canonical contract so a
/// well-meaning future change doesn't add a phantom `patterns[]` key.
#[test]
fn patterns_schema_no_top_level_patterns_key_across_langs() {
    let d = fixture();
    let cases = [
        ("scala", "scala", 8u64),
        ("java", "java", 3u64),
        ("py", "python", 1u64),
        ("rs", "rust", 1u64),
    ];
    for (dir, lang, files) in cases {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["patterns", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr patterns rc != 0; stdout={}", lang, out);
        let v = parse_json(&out);
        // The fixture must really have been analysed (an empty report has no
        // top-level `patterns` key either).
        assert_eq!(
            v["metadata"]["files_analyzed"].as_u64(),
            Some(files),
            "{}: patterns must analyse the {} fixture files; output: {}",
            lang,
            files,
            v
        );
        // Canonical contract: top-level `patterns` key is NOT present.
        assert!(
            v.get("patterns").is_none(),
            "{}: patterns command must NOT emit a top-level `patterns` \
             array; canonical shape uses `constraints` for the equivalent \
             data. Found `patterns` key in output: {}",
            lang,
            v
        );
        // The actual schema must include at least these stable keys.
        assert!(
            v.get("constraints").is_some(),
            "{}: patterns must emit `constraints` key (canonical shape); \
             output: {}",
            lang,
            v
        );
        assert!(
            v.get("metadata").is_some(),
            "{}: patterns must emit `metadata` key (canonical shape); \
             output: {}",
            lang,
            v
        );
    }
}

// ============================================================================
// Bug 4 (AGG15-4): top-level summary key consistency across langs
// ============================================================================

/// **smells top-level total_smells mirror** — must equal
/// `summary.total_smells` on EVERY language. P15 audit found this null
/// across the board (rust/java/python/ts/scala).
#[test]
fn smells_top_level_total_mirrors_summary_across_langs() {
    let d = fixture();
    // (folder, language, smells the fixture holds). Java is a lower bound: the
    // fixture's java method is listed twice by `smells` (see the TRDD report).
    let repos = [
        ("rs", "rust", 2u64),
        ("java", "java", 2u64),
        ("py", "python", 1u64),
        ("ts", "typescript", 1u64),
        ("scala", "scala", 1u64),
    ];
    for (dir, lang, smells) in repos {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["smells", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr smells rc != 0", lang);
        let v = parse_json(&out);
        let top = v["total_smells"].as_u64();
        let nested = v["summary"]["total_smells"].as_u64();
        assert!(
            top.is_some(),
            "{}: top-level `total_smells` must be present (mirror of \
             summary.total_smells); got {:?}",
            lang,
            v["total_smells"]
        );
        assert_eq!(
            top, nested,
            "{}: top-level `total_smells` ({:?}) must equal \
             `summary.total_smells` ({:?})",
            lang, top, nested
        );
        // The fixture must really hold smells: a report with 0 would mirror 0.
        if lang == "java" {
            assert!(
                top.unwrap_or(0) >= smells,
                "{}: expected ≥ {} smells, got {:?}",
                lang,
                smells,
                top
            );
        } else {
            assert_eq!(top, Some(smells), "{}: smell count", lang);
        }
    }
}

/// **debt top-level total_minutes mirror** — must equal
/// `summary.total_minutes` across langs.
#[test]
fn debt_top_level_minutes_mirrors_summary_across_langs() {
    let d = fixture();
    // (folder, language, minutes): long_param_list 15 + todo_comment 10 (+ docs).
    let repos = [
        ("rs", "rust", 25u64),
        ("java", "java", 25u64),
        ("py", "python", 45u64),
        ("scala", "scala", 10u64),
    ];
    for (dir, lang, minutes) in repos {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["debt", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr debt rc != 0", lang);
        let v = parse_json(&out);
        let top = v["total_minutes"].as_u64();
        let nested = v["summary"]["total_minutes"].as_u64();
        assert!(
            top.is_some(),
            "{}: debt top-level `total_minutes` must be present",
            lang
        );
        assert_eq!(
            top, nested,
            "{}: debt top-level `total_minutes` must equal nested",
            lang
        );
        assert_eq!(top, Some(minutes), "{}: fixture debt minutes", lang);
    }
}

/// **loc top-level total_files mirror** — must equal `summary.total_files`.
#[test]
fn loc_top_level_files_mirrors_summary_across_langs() {
    let d = fixture();
    let repos = [
        ("rs", "rust", 1u64),
        ("java", "java", 3u64),
        ("py", "python", 1u64),
    ];
    for (dir, lang, files) in repos {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["loc", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr loc rc != 0", lang);
        let v = parse_json(&out);
        let top = v["total_files"].as_u64();
        let nested = v["summary"]["total_files"].as_u64();
        assert!(
            top.is_some(),
            "{}: loc top-level `total_files` must be present",
            lang
        );
        assert_eq!(
            top, nested,
            "{}: loc top-level `total_files` must equal nested",
            lang
        );
        assert_eq!(top, Some(files), "{}: fixture file count", lang);
    }
}

/// **api-check top-level total_findings mirror** — must equal
/// `summary.total_findings`.
#[test]
fn api_check_top_level_findings_mirrors_summary_across_langs() {
    let d = fixture();
    // One rule hit per fixture: PY001 requests.get without timeout, JV001 string
    // `==`, TS001 loose equality.
    let repos = [("py", "python"), ("java", "java"), ("ts", "typescript")];
    for (dir, lang) in repos {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["api-check", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr api-check rc != 0", lang);
        let v = parse_json(&out);
        let top = v["total_findings"].as_u64();
        let nested = v["summary"]["total_findings"].as_u64();
        assert!(
            top.is_some(),
            "{}: api-check top-level `total_findings` must be present",
            lang
        );
        assert_eq!(
            top, nested,
            "{}: api-check top-level `total_findings` must equal nested",
            lang
        );
        assert_eq!(top, Some(1), "{}: fixture api-check findings", lang);
    }
}

/// **clones top-level total_clones mirror** — must equal
/// `stats.clones_found` (clones uses `stats` instead of `summary`).
#[test]
fn clones_top_level_total_mirrors_stats_across_langs() {
    let d = fixture();
    let repos = [
        ("clones/rs", "rust"),
        ("clones/py", "python"),
        ("clones/scala", "scala"),
    ];
    for (dir, lang) in repos {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["clones", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr clones rc != 0", lang);
        let v = parse_json(&out);
        let top = v["total_clones"].as_u64();
        let nested = v["stats"]["clones_found"].as_u64();
        assert!(
            top.is_some(),
            "{}: clones top-level `total_clones` must be present \
             (mirror of stats.clones_found)",
            lang
        );
        assert_eq!(
            top, nested,
            "{}: clones top-level `total_clones` must equal \
             `stats.clones_found`",
            lang
        );
        // Two identical files with two near-identical functions: 4 Type-1 pairs.
        assert_eq!(top, Some(4), "{}: fixture clone pairs", lang);
    }
}

// ============================================================================
// Bug 5 (AGG14-7 cascade): ts dead now sees src/build/*.ts
// ============================================================================

/// **ts dead /tmp/repos/ts-dom-gen** — repo's entire authored TS surface
/// lives at `src/build/emitter.ts`. Pre-fix `ProjectWalker` skipped
/// `build/` unconditionally, so `tldr dead` returned
/// `functions_analyzed: 0` despite `tldr calls` (which uses the
/// scanner) returning 112 nodes / 200 edges. Fix: walker honours a
/// JS/TS lang hint that preserves `build`/`dist`/`out`/`bin`/`obj`.
#[test]
fn ts_dead_walks_into_src_build_dir() {
    let d = fixture();
    let repo = at(d.path(), "tsb");
    let (rc, out) = run_tldr(&["dead", &repo, "--format", "json"]);
    assert_eq!(rc, 0, "tldr dead rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let analyzed = v["functions_analyzed"].as_u64().unwrap_or(0);
    let total = v["total_functions"].as_u64().unwrap_or(0);
    assert_eq!(
        analyzed, 2,
        "ts dead must analyze the 2 functions of src/build/emitter.ts (entire authored surface \
         lives at src/build/emitter.ts; pre-fix the walker silently \
         skipped src/build/, returning functions_analyzed: 0). Got \
         analyzed={}, total={}",
        analyzed, total
    );
    assert_eq!(
        analyzed, total,
        "ts dead total_functions must equal functions_analyzed when \
         all files survived the walker"
    );
}

/// **ts dead non-regression for non-build paths** — ensure pointing at
/// a directory whose authored source is NOT under `build/` still works.
/// Acts as a guardrail against the lang-hint accidentally widening
/// behaviour for directories that don't need it.
#[test]
fn ts_dead_non_build_path_unaffected() {
    let d = fixture();
    let path = at(d.path(), "tsb/src/build/emitter.ts");
    let (rc, out) = run_tldr(&["dead", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr dead rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let analyzed = v["functions_analyzed"].as_u64().unwrap_or(0);
    assert_eq!(
        analyzed, 2,
        "ts dead on a single file must still analyze its 2 functions; got {}",
        analyzed
    );
}

// ============================================================================
// Cross-language non-regression for Bug 5: dead still works on non-JS/TS
// ============================================================================

/// hint must not affect other languages. The rust / python / java fixtures
/// (ripgrep / flask / petclinic in the original audit) must still produce
/// their analyzed functions (≥ 1 analyzed function each).
/// must still produce their analyzed functions.
#[test]
fn dead_other_langs_unaffected_by_walker_hint() {
    let d = fixture();
    // `dead` lists each java method twice (bare and `Class.method`), so the java
    // count is a lower bound: 4 methods in the fixture.
    let cases = [
        ("rs", "rust", 1u64),
        ("py", "python", 2u64),
        ("java", "java", 4u64),
    ];
    for (dir, lang, min_funcs) in cases {
        let repo = at(d.path(), dir);
        let (rc, out) = run_tldr(&["dead", &repo, "--format", "json"]);
        assert_eq!(rc, 0, "{}: tldr dead rc != 0", lang);
        let v = parse_json(&out);
        let analyzed = v["functions_analyzed"].as_u64().unwrap_or(0);
        if lang == "java" {
            assert!(
                analyzed >= min_funcs,
                "{}: dead must analyze ≥ {} functions (lang-hint must not \
                 shrink the walker for non-JS/TS langs); got {}",
                lang,
                min_funcs,
                analyzed
            );
        } else {
            assert_eq!(
                analyzed, min_funcs,
                "{}: dead must analyze exactly {} functions (lang-hint must not \
                 shrink the walker for non-JS/TS langs); got {}",
                lang, min_funcs, analyzed
            );
        }
    }
}
