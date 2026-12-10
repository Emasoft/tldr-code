//! TRDD-Q7VXK3M2 - the commands must report skipped files as a count plus
//! `warnings`, and a run where every file failed must say so (exit 0).
//!
//! Decision 2026-12-06: the run stays exit 0 because an Err would change the
//! exit code of a standalone command on a folder whose only file is
//! unparseable while the same file among others exits 0; one skipped-files
//! warning channel covers both cases. Assertions are on keys and messages
//! PRESENT; the clean cases (keys absent) are asserted separately.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

/// UTF-16 LE BOM followed by text: refused by every analysis.
const WIDE: &[u8] = b"\xff\xfed\x00e\x00f\x00 \x00f\x00(\x00)\x00:\x00";
const GOOD: &[u8] = b"class A:\n    def m(self):\n        return 1\n\ndef f():\n    return 1\n";

fn fixture(files: &[(&str, &[u8])]) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for (name, bytes) in files {
        fs::write(dir.path().join(name), bytes).expect("write fixture file");
    }
    dir
}

fn run(args: &[&str], dir: &Path, format: &str) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .arg(dir)
        .args(["-f", format])
        .output()
        .expect("tldr failed to run");
    assert!(
        output.status.success(),
        "{args:?} must stay exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn json_of(args: &[&str], dir: &Path) -> Value {
    let output = run(args, dir, "json");
    serde_json::from_slice(&output.stdout).expect("stdout should be valid JSON")
}

fn warnings_of(v: &Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|w| w.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn has(warnings: &[String], needle: &str) -> bool {
    warnings.iter().any(|w| w.contains(needle))
}

#[test]
fn cohesion_cli_failures_among_markdown_say_nothing_was_analyzed() {
    let dir = fixture(&[
        ("a.py", WIDE),
        ("b.py", WIDE),
        ("r.md", b"# title\n"),
        ("notes.txt", b"notes\n"),
    ]);
    let v = json_of(&["cohesion"], dir.path());
    assert_eq!(v["files_skipped"], 2, "{v}");
    let w = warnings_of(&v);
    assert!(
        has(&w, "cohesion: nothing was analyzed: 2 of 2 files failed"),
        "{w:?}"
    );
}

#[test]
fn cohesion_cli_all_files_failed_text_names_count_and_message() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE)]);
    let out = run(&["cohesion"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("nothing was analyzed: 2 of 2 files failed"),
        "{text}"
    );
}

#[test]
fn cohesion_cli_clean_run_has_no_skip_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["cohesion"], dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("files_skipped"), "{v}");
    assert!(!obj.contains_key("warnings"), "{v}");
}

#[test]
fn dead_all_files_failed_says_nothing_was_analyzed() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("c.py", WIDE)]);
    let v = json_of(&["dead"], dir.path());
    assert_eq!(v["files_skipped"], 3, "{v}");
    let w = warnings_of(&v);
    assert!(
        has(&w, "dead: nothing was analyzed: 3 of 3 files failed"),
        "{w:?}"
    );
    let out = run(&["dead"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("nothing was analyzed: 3 of 3 files failed"),
        "{text}"
    );
}

#[test]
fn dead_partial_failure_does_not_claim_nothing_analyzed() {
    let dir = fixture(&[("good.py", GOOD), ("a.py", WIDE)]);
    let v = json_of(&["dead"], dir.path());
    assert_eq!(v["files_skipped"], 1, "{v}");
    let w = warnings_of(&v);
    assert!(has(&w, "a.py"), "the skipped file must be named: {w:?}");
    assert!(!has(&w, "nothing was analyzed"), "{w:?}");
}

#[test]
fn todo_all_files_failed_counts_files_and_names_every_analysis() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("c.py", WIDE)]);
    let v = json_of(&["todo", "-l", "python"], dir.path());
    // 3 files, not the number of warning lines the three analyses produce.
    assert_eq!(v["files_skipped"], 3, "{v}");
    let w = warnings_of(&v);
    for analysis in ["dead", "complexity", "cohesion"] {
        assert!(
            has(
                &w,
                &format!("{analysis}: nothing was analyzed: 3 of 3 files failed")
            ),
            "{analysis} missing in {w:?}"
        );
    }
    let out = run(&["todo", "-l", "python"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Files skipped: 3 "), "{text}");
}

#[test]
fn todo_clean_run_has_no_skip_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["todo", "-l", "python"], dir.path());
    let obj = v.as_object().expect("object");
    assert!(!obj.contains_key("files_skipped"), "{v}");
    assert!(!obj.contains_key("warnings"), "{v}");
}

/// Invalid UTF-8: complexity and smells read it lossily, cohesion cannot.
const BAD_UTF8: &[u8] = b"class A:\n    def m(self):\n        return \"\x80\x81\"\n";

#[test]
fn cohesion_cli_failing_sources_next_to_pure_c_header_say_nothing_was_analyzed() {
    // TRDD-MYB7R6UC: a header with no class stays C, no extractor: skipped on
    // purpose, so it must not count as an attempt that succeeded.
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE), ("x.h", b"int f(void);\n")]);
    let v = json_of(&["cohesion"], dir.path());
    assert_eq!(v["files_skipped"], 2, "{v}");
    let w = warnings_of(&v);
    assert!(
        has(&w, "cohesion: nothing was analyzed: 2 of 2 files failed"),
        "{w:?}"
    );
}

#[test]
fn health_json_and_text_name_files_the_dead_analysis_skipped() {
    let dir = fixture(&[("good.py", GOOD), ("a.py", WIDE)]);
    let v = json_of(&["health", "-l", "python"], dir.path());
    let dead = &v["details"]["dead"]["details"];
    assert_eq!(dead["files_skipped"], 1, "{v}");
    let w = warnings_of(dead);
    assert!(has(&w, "skipped ") && has(&w, "a.py"), "{w:?}");
    let out = run(&["health", "-l", "python"], dir.path(), "text");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Skipped:") && text.contains("dead 1"),
        "{text}"
    );
}

#[test]
fn health_all_files_failed_says_nothing_was_analyzed_for_dead() {
    let dir = fixture(&[("a.py", WIDE), ("b.py", WIDE)]);
    let v = json_of(&["health", "-l", "python"], dir.path());
    let error = v["details"]["dead"]["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("nothing was analyzed: 2 of 2 files failed"),
        "{v}"
    );
    // TRDD-U7HXF1C9: the failed dead analysis names its files, as the
    // complexity and cohesion entries do.
    let dead = &v["details"]["dead"]["details"];
    assert_eq!(dead["files_skipped"], 2, "{v}");
    let w = warnings_of(dead);
    assert!(has(&w, "a.py") && has(&w, "b.py"), "{w:?}");
}

#[test]
fn health_clean_run_has_no_skipped_line_or_keys() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["health", "-l", "python"], dir.path());
    assert!(
        v["details"]["dead"]["details"]
            .get("files_skipped")
            .is_none(),
        "{v}"
    );
    let out = run(&["health", "-l", "python"], dir.path(), "text");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("Skipped:"));
}

#[cfg(unix)]
#[test]
fn health_names_a_symlink_that_resolves_outside_the_project() {
    // `extract_file` rejects a file resolving outside the scanned folder
    // (path traversal); `health` names it in `details.dead`. (`smells --deep`
    // and `tldr dead` stay silent for it: known, see the report.)
    let outside = fixture(&[("out.py", GOOD)]);
    let dir = fixture(&[("good.py", GOOD)]);
    std::os::unix::fs::symlink(outside.path().join("out.py"), dir.path().join("link.py"))
        .expect("symlink");
    let v = json_of(&["health", "-l", "python"], dir.path());
    let dead = &v["details"]["dead"]["details"];
    assert_eq!(dead["files_skipped"], 1, "{v}");
    let w = warnings_of(dead);
    assert!(has(&w, "link.py") && has(&w, "Path traversal"), "{w:?}");
}

/// `good.py` plus `link.py`, a symlink to a file in ANOTHER folder (so it
/// resolves outside the scanned one). Both folders are returned: dropping the
/// outside one would delete the link target.
#[cfg(unix)]
fn symlink_out_fixture() -> (TempDir, TempDir) {
    let outside = fixture(&[("out.py", b"def outside_fn():\n    return 1\n")]);
    let dir = fixture(&[("good.py", GOOD)]);
    std::os::unix::fs::symlink(outside.path().join("out.py"), dir.path().join("link.py"))
        .expect("symlink");
    (outside, dir)
}

#[cfg(unix)]
#[test]
fn dead_default_path_analyses_a_symlink_that_resolves_outside_the_project() {
    // TRDD-KYHQ5IIX, pins today's behaviour: the default `tldr dead` has never
    // dropped such a file, it analyses it, so it reports no skip. The
    // `--call-graph` path, `health` and `smells --deep` refuse it. Whether the
    // default should refuse it too is open (TRDD-GLZM153O).
    let (_outside, dir) = symlink_out_fixture();
    let v = json_of(&["dead"], dir.path());
    assert_eq!(v["files_skipped"], 0, "{v}");
    assert!(warnings_of(&v).is_empty(), "{v}");
    // good.py (class A with m, and f) plus outside_fn behind the link.
    assert_eq!(v["functions_analyzed"], 3, "{v}");
}

#[cfg(unix)]
#[test]
fn dead_call_graph_path_keeps_refusing_and_naming_the_symlink() {
    // Control: the refusal itself is unchanged on the call-graph path.
    let (_outside, dir) = symlink_out_fixture();
    let v = json_of(&["dead", "--call-graph"], dir.path());
    assert_eq!(v["files_skipped"], 1, "{v}");
    let w = warnings_of(&v);
    assert!(has(&w, "link.py") && has(&w, "Path traversal"), "{w:?}");
}

#[test]
fn dead_call_graph_path_keeps_the_directive_tag_of_a_file_with_a_stray_invalid_byte() {
    // The call-graph path read the source strictly for the framework-directive
    // tag, so one invalid byte silently dropped the tag of the whole file and
    // its server action looked dead.
    let dir = fixture(&[(
        "action.js",
        b"\"use server\";\nexport async function action() { return \"\x80\x81\"; }\n",
    )]);
    let v = json_of(&["dead", "--call-graph", "-l", "javascript"], dir.path());
    let listed = |key: &str| {
        v[key]
            .as_array()
            .is_some_and(|a| a.iter().any(|f| f["name"] == "action"))
    };
    assert!(
        !listed("dead_functions") && !listed("possibly_dead"),
        "a \"use server\" action is an entry point: {v}"
    );
}

#[cfg(unix)]
#[test]
fn smells_deep_names_a_symlink_the_dead_pass_could_not_analyze() {
    let (_outside, dir) = symlink_out_fixture();
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    assert!(
        w.iter().any(|x| x.starts_with("dead: skipped ")
            && x.contains("link.py")
            && x.contains("Path traversal")),
        "{w:?}"
    );
}

#[test]
fn smells_names_files_the_cohesion_pass_skipped() {
    // Cohesion cannot read BAD_UTF8, the smells scan itself can: before the
    // fix the report carried no warning at all.
    let dir = fixture(&[("good.py", GOOD), ("a.py", BAD_UTF8)]);
    // `--deep` is what runs the low-cohesion and cognitive-complexity passes.
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    assert!(
        w.iter()
            .any(|x| x.starts_with("cohesion: skipped ") && x.contains("a.py")),
        "{w:?}"
    );
}

#[test]
fn smells_clean_run_has_no_cohesion_warning() {
    let dir = fixture(&[("good.py", GOOD)]);
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    assert!(
        !w.iter().any(|x| x.starts_with("cohesion: ")
            || x.starts_with("complexity: ")
            || x.starts_with("dead: ")),
        "{w:?}"
    );
}

#[test]
fn smells_deep_lists_an_unreadable_file_once_per_pass_with_its_own_reason() {
    // The base scan and the cohesion, complexity and dead-code passes each skip
    // a UTF-16 file for their own reason; the report keeps one entry per pass
    // (as `todo` does) instead of merging reasons. TRDD-KYHQ5IIX: the dead-code
    // pass now reports too, so a broken file shows up four times, once each.
    let dir = fixture(&[("good.py", GOOD), ("m.py", WIDE)]);
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    let w = warnings_of(&v);
    // Exactly one entry per prefix, each naming the file.
    for prefix in [
        "Skipped ",
        "cohesion: skipped ",
        "complexity: skipped ",
        "dead: skipped ",
    ] {
        let hits: Vec<&String> = w.iter().filter(|x| x.starts_with(prefix)).collect();
        assert_eq!(hits.len(), 1, "prefix {prefix:?} in {w:?}");
        assert!(hits[0].contains("m.py"), "{hits:?}");
    }
}

/// A mixed folder: one python file, one javascript file with a real
/// low-cohesion class and a deeply nested function, and a UTF-16 javascript
/// file no analysis can read.
fn mixed_language_fixture() -> TempDir {
    let split: &[u8] = b"class Split {\n  constructor() { this.a = 1; this.b = 2; }\n  getA() { return this.a; }\n  setA(v) { this.a = v; }\n  getB() { return this.b; }\n  setB(v) { this.b = v; }\n}\nfunction deep(x) {\n  if (x) { for (let i = 0; i < 3; i++) { if (i) { while (x) { if (x > 1) { if (x > 2) { x--; } else { x++; } } } } } }\n  if (x) { for (let j = 0; j < 3; j++) { if (j) { while (x) { if (x > 1) { if (x > 2) { x--; } else { x++; } } } } } }\n  return x;\n}\nmodule.exports = { Split, deep };\n";
    let wide_js: &[u8] = b"\xff\xfec\x00l\x00a\x00s\x00s\x00";
    fixture(&[("g.py", GOOD), ("other.js", split), ("z.js", wide_js)])
}

fn smell_files(v: &Value, smell_type: &str) -> Vec<String> {
    v["smells"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|s| s["smell_type"] == smell_type)
                .filter_map(|s| s["file"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn any_smell_in(v: &Value, suffix: &str) -> bool {
    v["smells"].as_array().is_some_and(|a| {
        a.iter()
            .any(|s| s["file"].as_str().is_some_and(|f| f.ends_with(suffix)))
    })
}

#[test]
fn smells_deep_language_filter_reaches_every_deep_pass() {
    // TRDD-FTUZ01GV: `-l` is a filter ("Programming language to filter by"),
    // so the deep passes (cohesion, clones, cognitive complexity, ...) must
    // not report the javascript files under `-l python`, findings or warnings.
    let dir = mixed_language_fixture();
    let v = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    assert!(
        !any_smell_in(&v, ".js"),
        "javascript findings under -l python: {v}"
    );
    let w = warnings_of(&v);
    assert!(!w.iter().any(|x| x.contains("z.js")), "{w:?}");
    // The scan did happen: the python file still gets its base finding.
    assert!(any_smell_in(&v, "g.py"), "{v}");
}

#[test]
fn smells_deep_language_filter_keeps_the_requested_language() {
    let dir = mixed_language_fixture();
    let v = json_of(&["smells", "--deep", "-l", "javascript"], dir.path());
    assert!(
        smell_files(&v, "low_cohesion")
            .iter()
            .any(|f| f.ends_with("other.js")),
        "{v}"
    );
    assert!(
        smell_files(&v, "high_cognitive_complexity")
            .iter()
            .any(|f| f.ends_with("other.js")),
        "{v}"
    );
    let w = warnings_of(&v);
    assert!(
        w.iter()
            .any(|x| x.starts_with("cohesion: skipped ") && x.contains("z.js")),
        "{w:?}"
    );
    assert!(
        w.iter()
            .any(|x| x.starts_with("complexity: skipped ") && x.contains("z.js")),
        "{w:?}"
    );
    // The python file is outside the filter.
    assert!(!any_smell_in(&v, "g.py"), "{v}");
}

#[test]
fn smells_deep_without_language_still_scans_every_language() {
    // No `-l`: unchanged. The deep passes keep covering all languages.
    let dir = mixed_language_fixture();
    let v = json_of(&["smells", "--deep"], dir.path());
    assert!(
        smell_files(&v, "low_cohesion")
            .iter()
            .any(|f| f.ends_with("other.js")),
        "{v}"
    );
    let w = warnings_of(&v);
    assert!(
        w.iter()
            .any(|x| x.starts_with("cohesion: skipped ") && x.contains("z.js")),
        "{w:?}"
    );
}

/// Javascript files that exercise the dead-code, inheritance and call-graph
/// passes: an unreferenced function, a subclass, a delegating class and two
/// files that call each other.
fn deep_pass_fixture() -> TempDir {
    fixture(&[
        ("g.py", GOOD),
        (
            "other.js",
            b"class Base {\n  run() { return 1; }\n  helper() { return 2; }\n  extra() { return 3; }\n  more() { return 4; }\n}\nclass Child extends Base {\n  own() { return 5; }\n}\nclass Proxy {\n  constructor(t) { this.t = t; }\n  a() { return this.t.a(); }\n  b() { return this.t.b(); }\n  c() { return this.t.c(); }\n  d() { return this.t.d(); }\n}\nfunction unusedHelper() { return 42; }\nmodule.exports = { Base, Child, Proxy };\n",
        ),
        (
            "ca.js",
            b"const cb = require(\"./cb\");\nfunction a1() { return cb.b1() + cb.b2() + cb.b3(); }\nfunction a2() { return cb.b1() + cb.b2(); }\nfunction a3() { return cb.b3() + cb.b1(); }\nmodule.exports = { a1, a2, a3 };\n",
        ),
        (
            "cb.js",
            b"const ca = require(\"./ca\");\nfunction b1() { return ca.a1() + ca.a2(); }\nfunction b2() { return ca.a2() + ca.a3(); }\nfunction b3() { return ca.a3() + ca.a1(); }\nmodule.exports = { b1, b2, b3 };\n",
        ),
    ])
}

fn js_smell_types(v: &Value) -> std::collections::BTreeSet<String> {
    v["smells"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|s| s["file"].as_str().is_some_and(|f| f.ends_with(".js")))
                .filter_map(|s| s["smell_type"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn smells_deep_language_filter_reaches_call_graph_and_inheritance_passes() {
    // TRDD-FTUZ01GV: tight coupling and refused bequest run on the shared
    // call graph and the inheritance report. Under `-l python` none of the
    // javascript files may produce a finding; under `-l javascript` both
    // passes do run (the control that the fixture triggers them).
    let dir = deep_pass_fixture();
    let js = js_smell_types(&json_of(
        &["smells", "--deep", "-l", "javascript"],
        dir.path(),
    ));
    assert!(js.contains("tight_coupling"), "{js:?}");
    assert!(js.contains("refused_bequest"), "{js:?}");
    let py = js_smell_types(&json_of(&["smells", "--deep", "-l", "python"], dir.path()));
    assert!(py.is_empty(), "javascript findings under -l python: {py:?}");
}

#[test]
fn smells_deep_language_filter_reaches_the_middle_man_pass() {
    // TRDD-7ZUNHAHA: a python class whose methods only delegate is reported
    // under `-l python` (control) and not under `-l javascript`. The class name
    // avoids the detector's excluded words (proxy, wrapper, adapter, ...).
    let dir = fixture(&[
        (
            "k.js",
            b"function k() { return 1; }\nmodule.exports = { k };\n",
        ),
        (
            "fwd.py",
            b"class OrderForwarder:\n    def a(self, t):\n        return t.a()\n\n    def b(self, t):\n        return t.b()\n\n    def c(self, t):\n        return t.c()\n\n    def d(self, t):\n        return t.d()\n",
        ),
    ]);
    let py = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    assert!(
        smell_files(&py, "middle_man")
            .iter()
            .any(|f| f.ends_with("fwd.py")),
        "{py}"
    );
    let js = json_of(&["smells", "--deep", "-l", "javascript"], dir.path());
    assert!(smell_files(&js, "middle_man").is_empty(), "{js}");
}

#[test]
fn smells_deep_language_filter_reaches_the_dead_code_pass() {
    // The dead-code pass: an unreferenced private python function must not be
    // reported under `-l javascript`, and is under `-l python` (control).
    let dir = fixture(&[
        (
            "k.js",
            b"function k() { return 1; }\nmodule.exports = { k };\n",
        ),
        ("u.py", b"def _unused():\n    return 1\n"),
    ]);
    let dead_in_py = |v: &Value| {
        smell_files(v, "dead_code")
            .iter()
            .any(|f| f.ends_with("u.py"))
    };
    let py = json_of(&["smells", "--deep", "-l", "python"], dir.path());
    assert!(dead_in_py(&py), "{py}");
    let js = json_of(&["smells", "--deep", "-l", "javascript"], dir.path());
    assert!(
        !dead_in_py(&js),
        "dead_code finding in a python file under -l javascript: {js}"
    );
}

#[test]
fn smells_deep_single_file_ignores_a_mismatched_language_like_the_base_scan() {
    // A single file is scanned as the language it is; `-l` does not turn the
    // deep passes into "analyze this javascript file as python".
    let dir = deep_pass_fixture();
    let file = dir.path().join("other.js");
    let args = ["smells", "--deep", "-l", "python"];
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .arg(&file)
        .args(["-f", "json", "-q"])
        .output()
        .expect("tldr failed to run");
    assert!(output.status.success());
    let v: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert!(js_smell_types(&v).contains("refused_bequest"), "{v}");
}

#[test]
fn smells_deep_single_python_file_with_javascript_filter_still_finds_dead_code() {
    // Control for the single-file guard: the dead-code pass of a python file
    // still reports `_unused` under `-l javascript`. It passes with and without
    // the guard (no observable difference was found for dead code); the
    // refused_bequest test above is the one that fails without it.
    let dir = fixture(&[("u.py", b"def _unused():\n    return 1\n")]);
    let file = dir.path().join("u.py");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(["smells", "--deep", "-l", "javascript"])
        .arg(&file)
        .args(["-f", "json", "-q"])
        .output()
        .expect("tldr failed to run");
    assert!(output.status.success());
    let v: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert!(
        smell_files(&v, "dead_code")
            .iter()
            .any(|f| f.ends_with("u.py")),
        "{v}"
    );
}
