//! whatbreaks-root-v1 (issue #22, TRDD-RPSNUOAB) — `tldr whatbreaks <file>`
//! run from a folder other than the one that holds the file.
//!
//! Pre-fix, a file target outside the current directory was analysed against
//! the CURRENT directory: "Path traversal detected", 0 importers, exit 0.
//!
//! Contract pinned here (PATH is the optional second argument):
//! - B: PATH not given, target inside the current directory: unchanged.
//! - C: PATH not given, target outside the current directory: root is the
//!   target's project-marker root, else its parent folder; one stderr note
//!   names the root (silent under `--quiet` and `TLDR_QUIET`).
//! - D: PATH given (even `.`), target outside it: exit 2, nothing on stdout.
//! - E: PATH given, target inside it: unchanged.
//! - F: `--type function|module` and names that are not existing files:
//!   unchanged.
//!
//! No daemon is started; every command takes the direct-compute path.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    // `main` sets TLDR_QUIET for json; make sure an ambient value never hides
    // the text-format note.
    cmd.env_remove("TLDR_QUIET");
    cmd
}

fn write(p: impl AsRef<Path>, body: &str) {
    let p = p.as_ref();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir -p");
    }
    fs::write(p, body).expect("write fixture");
}

/// `<top>/a` holds `src/lib.ts` (exports betaFn) and `src/app.ts` (imports it
/// from "./lib"); `<top>/b` is an empty folder to run from. `marker` adds a
/// `package.json` at `<top>/a`.
struct Fixture {
    _top: TempDir,
    a: PathBuf,
    b: PathBuf,
}

fn fixture(marker: bool) -> Fixture {
    let top = tempfile::tempdir().expect("tempdir");
    let a = top.path().join("a");
    let b = top.path().join("b");
    write(
        a.join("src/lib.ts"),
        "export function betaFn(): number {\n  return 1;\n}\n",
    );
    write(
        a.join("src/app.ts"),
        "import { betaFn } from \"./lib\";\n\nexport function run(): number {\n  return betaFn();\n}\n",
    );
    if marker {
        write(a.join("package.json"), r#"{ "name": "fixture" }"#);
    }
    fs::create_dir_all(&b).expect("mkdir b");
    // Canonicalise so paths compare equal on macOS (/var vs /private/var).
    Fixture {
        a: a.canonicalize().unwrap(),
        b: b.canonicalize().unwrap(),
        _top: top,
    }
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str], cwd: &Path, envs: &[(&str, &str)]) -> Run {
    let mut cmd = tldr_cmd();
    cmd.args(args).current_dir(cwd);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run the tldr binary");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

fn json_of(r: &Run, what: &str) -> Value {
    let parsed = serde_json::from_str(&r.stdout);
    assert!(parsed.is_ok(), "{what}: stdout is not JSON: {:?}", r.stdout);
    parsed.expect("checked just above")
}

fn reported_path(json: &Value) -> PathBuf {
    Path::new(json["path"].as_str().expect("path field"))
        .canonicalize()
        .expect("reported path exists")
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// The analysis really ran against a root that holds the target: no
/// "Path traversal" warning anywhere, and change-impact saw the target at
/// `changed` (its path relative to the analysis root). The importer count is
/// not asserted: relative TypeScript imports against a dotted module name are
/// a separate importers limitation, not this fix.
fn assert_scoped(r: &Run, json: &Value, changed: &str) {
    assert!(
        !r.stdout.contains("Path traversal") && !r.stderr.contains("Path traversal"),
        "stdout={:?} stderr={:?}",
        r.stdout,
        r.stderr
    );
    assert_eq!(
        json["sub_results"]["change-impact"]["data"]["changed_files"][0], changed,
        "{json}"
    );
}

// ---------------------------------------------------------------- C

/// C, no marker: absolute target outside the cwd, PATH not given -> the
/// target's parent folder is the root and the importer is found.
#[test]
fn c_outside_target_no_marker_uses_parent_folder() {
    let fx = fixture(false);
    let target = fx.a.join("src/lib.ts");
    let r = run(&["whatbreaks", s(&target), "-f", "json"], &fx.b, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    let json = json_of(&r, "C no marker");
    assert_eq!(reported_path(&json), fx.a.join("src"), "{json}");
    assert_scoped(&r, &json, "lib.ts");
    // The reproducer's symptom: the importer in the same folder is found.
    assert_eq!(json["summary"]["importer_count"], 1, "{json}");
}

/// C, marker: root is the marker root (`a`), importer found.
#[test]
fn c_outside_target_with_marker_uses_marker_root() {
    let fx = fixture(true);
    let target = fx.a.join("src/lib.ts");
    let r = run(&["whatbreaks", s(&target), "-f", "json"], &fx.b, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    let json = json_of(&r, "C marker");
    assert_eq!(reported_path(&json), fx.a, "{json}");
    assert_scoped(&r, &json, "src/lib.ts");
}

/// C, relative target spelled from the cwd (`../a/src/lib.ts`).
#[test]
fn c_relative_outside_target_resolves_against_cwd() {
    let fx = fixture(true);
    let r = run(&["whatbreaks", "../a/src/lib.ts", "-f", "json"], &fx.b, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    let json = json_of(&r, "C relative");
    assert_eq!(reported_path(&json), fx.a, "{json}");
    assert_scoped(&r, &json, "src/lib.ts");
}

/// C prints exactly one stderr note naming the root; `--quiet` and
/// `TLDR_QUIET` silence it.
#[test]
fn c_note_names_root_and_is_suppressible() {
    let fx = fixture(true);
    let target = fx.a.join("src/lib.ts");
    let t = s(&target);

    let r = run(&["whatbreaks", t, "-f", "text"], &fx.b, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    let notes: Vec<&str> = r
        .stderr
        .lines()
        .filter(|l| l.contains(s(&fx.a)) && l.starts_with("note:"))
        .collect();
    assert_eq!(notes.len(), 1, "one note naming the root: {:?}", r.stderr);
    assert!(
        r.stdout.contains(&format!("Project root: {}", s(&fx.a))),
        "text report names the root: {:?}",
        r.stdout
    );

    let r = run(&["whatbreaks", t, "-f", "text", "-q"], &fx.b, &[]);
    assert_eq!(r.code, Some(0));
    assert!(!r.stderr.contains("note:"), "--quiet: {:?}", r.stderr);
    // The report names the root even when the note is silent.
    assert!(
        r.stdout.contains(&format!("Project root: {}", s(&fx.a))),
        "text report names the root: {:?}",
        r.stdout
    );

    let r = run(
        &["whatbreaks", t, "-f", "text"],
        &fx.b,
        &[("TLDR_QUIET", "1")],
    );
    assert_eq!(r.code, Some(0));
    assert!(!r.stderr.contains("note:"), "TLDR_QUIET: {:?}", r.stderr);
}

// ---------------------------------------------------------------- B

/// B: PATH not given, target inside the cwd -> unchanged, no note.
#[test]
fn b_inside_cwd_without_path_unchanged() {
    let fx = fixture(true);
    let r = run(&["whatbreaks", "src/lib.ts", "-f", "text"], &fx.a, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(!r.stderr.contains("note:"), "{:?}", r.stderr);

    let r = run(&["whatbreaks", "src/lib.ts", "-f", "json"], &fx.a, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    let json = json_of(&r, "B");
    assert_eq!(reported_path(&json), fx.a, "{json}");
    assert_scoped(&r, &json, "src/lib.ts");
}

// ---------------------------------------------------------------- D

/// D: explicit PATH, target outside it -> exit 2, empty stdout, message names
/// target and PATH; for every format and with or without a marker root.
#[test]
fn d_explicit_path_outside_target_is_exit_2() {
    for marker in [false, true] {
        let fx = fixture(marker);
        let target = fx.a.join("src/lib.ts");
        for format in ["json", "compact", "text"] {
            let r = run(
                &["whatbreaks", s(&target), s(&fx.b), "-f", format],
                &fx.b,
                &[],
            );
            assert_eq!(r.code, Some(2), "marker={marker} {format}: {}", r.stderr);
            assert!(
                r.stdout.is_empty(),
                "marker={marker} {format}: {:?}",
                r.stdout
            );
            assert!(r.stderr.contains(s(&target)), "{:?}", r.stderr);
            assert!(r.stderr.contains(s(&fx.b)), "{:?}", r.stderr);
        }
    }
}

/// D: an explicit `.` is not the same as "not given".
#[test]
fn d_explicit_dot_outside_target_is_exit_2() {
    let fx = fixture(true);
    let target = fx.a.join("src/lib.ts");
    let r = run(&["whatbreaks", s(&target), ".", "-f", "json"], &fx.b, &[]);
    assert_eq!(r.code, Some(2), "{}", r.stderr);
    assert!(r.stdout.is_empty(), "{:?}", r.stdout);
}

/// D: a relative target that exists only against the cwd (not PATH) is still
/// resolved, found outside PATH, and refused.
#[test]
fn d_relative_target_falls_back_to_cwd_then_exit_2() {
    let fx = fixture(true);
    let r = run(
        &["whatbreaks", "src/lib.ts", s(&fx.b), "-f", "json"],
        &fx.a,
        &[],
    );
    assert_eq!(r.code, Some(2), "{}", r.stderr);
    assert!(r.stdout.is_empty(), "{:?}", r.stdout);
}

// ---------------------------------------------------------------- E

/// E: explicit PATH, target inside it -> unchanged (walks PATH or its marker
/// root as before); both an absolute and a PATH-relative target.
#[test]
fn e_explicit_path_inside_target_unchanged() {
    let fx = fixture(false);
    let target = fx.a.join("src/lib.ts");
    for t in [s(&target), "src/lib.ts"] {
        let r = run(&["whatbreaks", t, s(&fx.a), "-f", "json"], &fx.b, &[]);
        assert_eq!(r.code, Some(0), "{t}: {}", r.stderr);
        let json = json_of(&r, "E");
        assert_eq!(reported_path(&json), fx.a, "{t}: {json}");
        assert_scoped(&r, &json, "src/lib.ts");
    }
}

/// E / canonical comparison: a PATH spelled through a symlink equals the real
/// folder, so the target is inside it.
#[cfg(unix)]
#[test]
fn e_symlinked_path_is_equal_to_real_path() {
    let fx = fixture(false);
    let link = fx.b.join("link-to-a");
    std::os::unix::fs::symlink(&fx.a, &link).expect("symlink");
    let target = fx.a.join("src/lib.ts");
    let r = run(
        &["whatbreaks", s(&target), s(&link), "-f", "json"],
        &fx.b,
        &[],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    let json = json_of(&r, "E symlink");
    assert_scoped(&r, &json, "src/lib.ts");
}

// ---------------------------------------------------------------- F

/// F: function / module targets and non-existent names are untouched: no
/// exit 2 and no note, whatever the cwd.
#[test]
fn f_function_module_and_missing_names_unchanged() {
    let fx = fixture(true);

    let r = run(
        &["whatbreaks", "betaFn", "--type", "function", "-f", "text"],
        &fx.a,
        &[],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(!r.stderr.contains("note:"), "{:?}", r.stderr);

    let r = run(
        &["whatbreaks", "lib", "--type", "module", "-f", "text"],
        &fx.a,
        &[],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(!r.stderr.contains("note:"), "{:?}", r.stderr);

    // Forced type, even though the name is an existing file outside PATH.
    let target = fx.a.join("src/lib.ts");
    let r = run(
        &[
            "whatbreaks",
            s(&target),
            s(&fx.b),
            "--type",
            "module",
            "-f",
            "json",
        ],
        &fx.b,
        &[],
    );
    assert_ne!(r.code, Some(2), "{}", r.stderr);

    // Not an existing file, explicit PATH: never the exit-2 rule.
    let missing = fx.a.join("src/nope.ts");
    let r = run(
        &["whatbreaks", s(&missing), s(&fx.b), "-f", "json"],
        &fx.b,
        &[],
    );
    assert_ne!(r.code, Some(2), "{}", r.stderr);
}

/// The JSON report carries the analyzed root as `path` (the stderr note is
/// silent under `-f json`), for a root chosen for the user in case C.
#[test]
fn c_json_report_names_the_chosen_root() {
    let fx = fixture(true);
    let target = fx.a.join("src/lib.ts");
    let r = run(&["whatbreaks", s(&target), "-f", "json"], &fx.b, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(r.stderr.is_empty(), "json run is silent: {:?}", r.stderr);
    let json = json_of(&r, "C json root");
    assert_eq!(reported_path(&json), fx.a, "{json}");
}

/// B / E for a FILE symlink that sits inside the cwd / PATH but points
/// outside it: still "inside" (its spelled location counts), so no re-root
/// and no exit 2.
#[cfg(unix)]
#[test]
fn b_and_e_file_symlink_inside_is_inside() {
    let fx = fixture(false);
    write(fx.b.join("outside.ts"), "export const x = 1;\n");
    let link = fx.a.join("linked.ts");
    std::os::unix::fs::symlink(fx.b.join("outside.ts"), &link).expect("symlink");

    // B: no PATH, relative target inside the cwd: no note, exit 0.
    let r = run(&["whatbreaks", "linked.ts", "-f", "text"], &fx.a, &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(!r.stderr.contains("note:"), "{:?}", r.stderr);

    // E: explicit PATH, absolute target spelled inside it: not exit 2.
    let r = run(
        &["whatbreaks", s(&link), s(&fx.a), "-f", "json"],
        &fx.b,
        &[],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
}
