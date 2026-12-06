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
//! - G: PATH given and it CONTAINS the target's nearest marker folder: PATH is
//!   the root (a marker above or at PATH still sets it; a broad PATH is not
//!   widened to).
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
/// not asserted here (see whatbreaks_importers_v1.rs for relative-import
/// resolution).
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

/// C, marker: root is the marker root (`a`). Only the root and the change-impact
/// leg are asserted here; the importer count for this layout is asserted in
/// whatbreaks_importers_v1.rs (outside_target_with_marker_finds_importer).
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

// ---------------------------------------------------------------- broad roots

/// whatbreaks-broad-root-v1 (TRDD-3PPUWCSL): fake HOME and TMPDIR folders for
/// the child process, so no test ever scans the real ones. `cwd` is a third
/// folder to run from.
#[cfg(unix)]
struct Broad {
    _top: TempDir,
    home: PathBuf,
    tmp: PathBuf,
    cwd: PathBuf,
}

#[cfg(unix)]
fn broad() -> Broad {
    let top = tempfile::tempdir().expect("tempdir");
    let mk = |name: &str| {
        let p = top.path().join(name);
        fs::create_dir_all(&p).expect("mkdir");
        p.canonicalize().expect("canonicalize")
    };
    Broad {
        home: mk("home"),
        tmp: mk("tmp"),
        cwd: mk("cwd"),
        _top: top,
    }
}

#[cfg(unix)]
impl Broad {
    fn envs(&self) -> Vec<(&str, &str)> {
        vec![("HOME", s(&self.home)), ("TMPDIR", s(&self.tmp))]
    }
}

/// Write `lib.ts` + `app.ts` (imports it) directly in `dir`.
#[cfg(unix)]
fn write_pair(dir: &Path) {
    write(
        dir.join("lib.ts"),
        "export function betaFn(): number {\n  return 1;\n}\n",
    );
    write(
        dir.join("app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
}

#[cfg(unix)]
fn assert_refused(r: &Run) {
    assert_eq!(r.code, Some(2), "stderr={:?}", r.stderr);
    assert!(r.stdout.is_empty(), "stdout={:?}", r.stdout);
}

/// 1a: no PATH, target outside the cwd, its parent folder IS the home folder
/// or the system temp folder -> exit 2, nothing on stdout, stderr asks for
/// PATH.
#[cfg(unix)]
#[test]
fn broad_parent_folder_home_or_tmp_is_refused() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        write_pair(dir);
        let target = dir.join("lib.ts");
        let r = run(
            &["whatbreaks", s(&target), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_refused(&r);
        assert!(r.stderr.contains("PATH"), "{:?}", r.stderr);
        assert!(r.stderr.contains(s(dir)), "{:?}", r.stderr);
    }
}

/// 1a: subfolders of the home and temp folders stay allowed.
#[cfg(unix)]
#[test]
fn broad_subfolder_of_home_or_tmp_is_allowed() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        let sub = dir.join("proj");
        write_pair(&sub);
        let target = sub.join("lib.ts");
        let r = run(
            &["whatbreaks", s(&target), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_eq!(r.code, Some(0), "{}", r.stderr);
        let json = json_of(&r, "subfolder");
        assert_eq!(reported_path(&json), sub, "{json}");
    }
}

/// 1a: a project marker whose folder is the home or temp folder makes that
/// folder the scan root -> refused; the message names the marker folder and
/// does not advise passing PATH alone (a PATH below the marker does not move the root).
#[cfg(unix)]
#[test]
fn broad_marker_in_home_or_tmp_is_refused() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        write(dir.join("package.json"), r#"{ "name": "broad" }"#);
        write_pair(&dir.join("src"));
        let target = dir.join("src/lib.ts");
        let r = run(
            &["whatbreaks", s(&target), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_refused(&r);
        assert!(r.stderr.contains(s(dir)), "{:?}", r.stderr);
        assert!(r.stderr.contains("marker"), "{:?}", r.stderr);
        assert!(!r.stderr.contains("Pass PATH"), "{:?}", r.stderr);
        assert!(r.stderr.contains("folder itself as PATH"), "{:?}", r.stderr);
    }
}

/// 1a: the same marker, with an explicit PATH BELOW the marker folder (the
/// marker still sets the root): refused.
#[cfg(unix)]
#[test]
fn broad_marker_above_explicit_path_is_refused() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        write(dir.join("package.json"), r#"{ "name": "broad" }"#);
        write_pair(&dir.join("src"));
        let below = dir.join("src");
        let target = below.join("lib.ts");
        let r = run(
            &["whatbreaks", s(&target), s(&below), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_refused(&r);
        assert!(r.stderr.contains(s(dir)), "{:?}", r.stderr);
    }
}

/// 1a exception: an explicit PATH that itself names the home or temp folder
/// is the user's choice and is allowed (with or without a marker there).
#[cfg(unix)]
#[test]
fn broad_explicit_path_naming_the_folder_is_allowed() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        write_pair(dir);
        let target = dir.join("lib.ts");
        let r = run(
            &["whatbreaks", s(&target), s(dir), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_eq!(r.code, Some(0), "{}", r.stderr);
        write(dir.join("package.json"), r#"{ "name": "broad" }"#);
        let r = run(
            &["whatbreaks", s(&target), s(dir), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_eq!(r.code, Some(0), "marker + PATH: {}", r.stderr);
    }
}

/// 1a: no PATH, the target is INSIDE the cwd, and the cwd is the home folder
/// (so the cwd would be scanned whole): refused too.
#[cfg(unix)]
#[test]
fn broad_cwd_is_home_without_path_is_refused() {
    let fx = broad();
    write_pair(&fx.home);
    let r = run(
        &["whatbreaks", "lib.ts", "-f", "json"],
        &fx.home,
        &fx.envs(),
    );
    assert_refused(&r);
}

/// TRDD-N0U5G9BD item 7: a function or module target run with the cwd (PATH
/// left out) being the home or system temp folder would scan it whole: refused
/// too (exit 2, nothing on stdout); an explicit PATH `.` naming that folder is
/// the user's choice and runs.
#[cfg(unix)]
#[test]
fn broad_cwd_with_function_or_module_target_is_refused() {
    let fx = broad();
    let cases: [&[&str]; 3] = [
        &["betaFn"],
        &["betaFn", "--type", "function"],
        &["lib", "--type", "module"],
    ];
    for dir in [&fx.home, &fx.tmp] {
        write_pair(dir);
        for case in cases {
            let mut args = vec!["whatbreaks"];
            args.extend_from_slice(case);
            args.extend_from_slice(&["-f", "json"]);
            let r = run(&args, dir, &fx.envs());
            assert_refused(&r);
            assert!(r.stderr.contains("PATH"), "{case:?}: {:?}", r.stderr);

            let mut with_path = vec!["whatbreaks", case[0], "."];
            with_path.extend_from_slice(&case[1..]);
            with_path.extend_from_slice(&["-f", "json"]);
            let r = run(&with_path, dir, &fx.envs());
            assert_eq!(r.code, Some(0), "{case:?} + PATH: {}", r.stderr);
        }
    }
}

/// Function and module targets from a subfolder of home or temp stay allowed.
#[cfg(unix)]
#[test]
fn broad_subfolder_cwd_with_function_target_is_allowed() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        let sub = dir.join("proj");
        write_pair(&sub);
        let r = run(&["whatbreaks", "betaFn", "-f", "json"], &sub, &fx.envs());
        assert_eq!(r.code, Some(0), "{}", r.stderr);
    }
}

// ---------------------------------------------------------------- G
//
// whatbreaks-path-root-v1 (TRDD-P0NWECVB): an explicit PATH that CONTAINS the
// target's nearest marker folder is the scanned root, so a monorepo can be
// scanned whole (`whatbreaks packages/core/src/index.ts .`).

/// `<top>/ws/packages/core` and `<top>/ws/packages/app`, each with its own
/// `package.json`; `app` imports the package `@acme/core` by name.
struct Mono {
    _top: TempDir,
    ws: PathBuf,
}

fn mono() -> Mono {
    let top = tempfile::tempdir().expect("tempdir");
    let ws = top.path().join("ws");
    // A marker at the workspace root too, as in a real monorepo: it is above some
    // of the PATHs tested, and the NEAREST marker still decides.
    write(ws.join("package.json"), r#"{ "name": "acme" }"#);
    write(
        ws.join("packages/core/package.json"),
        r#"{ "name": "@acme/core", "main": "src/index.ts" }"#,
    );
    write(
        ws.join("packages/core/src/index.ts"),
        "export const lib = 1;\n",
    );
    write(
        ws.join("packages/app/package.json"),
        r#"{ "name": "@acme/app" }"#,
    );
    write(
        ws.join("packages/app/src/main.ts"),
        "import { lib } from \"@acme/core\";\nexport const x = lib;\n",
    );
    Mono {
        ws: ws.canonicalize().expect("canonicalize"),
        _top: top,
    }
}

/// `(scanned root, importer file names)` of `whatbreaks <target> [path]`, run
/// from `cwd`.
fn root_and_importers(args: &[&str], cwd: &Path) -> (PathBuf, Vec<String>) {
    let mut full = vec!["whatbreaks"];
    full.extend_from_slice(args);
    full.extend_from_slice(&["-f", "json"]);
    let r = run(&full, cwd, &[]);
    assert_eq!(r.code, Some(0), "{args:?}: stderr={}", r.stderr);
    let json = json_of(&r, "whatbreaks");
    let mut files: Vec<String> = json["sub_results"]["importers"]["data"]["importers"]
        .as_array()
        .expect("importers array")
        .iter()
        .map(|i| {
            let f = Path::new(i["file"].as_str().expect("file field"));
            let f = if f.is_absolute() {
                f.to_path_buf()
            } else {
                cwd.join(f)
            };
            f.canonicalize()
                .expect("importer exists")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    files.sort();
    let root = Path::new(json["path"].as_str().expect("path field"));
    let root = if root.is_absolute() {
        root.to_path_buf()
    } else {
        cwd.join(root)
    };
    (root.canonicalize().expect("root exists"), files)
}

#[test]
fn g_path_containing_the_marker_folder_is_the_root() {
    let m = mono();
    let app_main = m.ws.join("packages/app/src/main.ts");
    let app_main = app_main.to_str().expect("utf8").to_string();
    let target = "packages/core/src/index.ts";
    // Every spelling of the same PATH (and of the target) gives the same answer.
    for (target, path) in [
        (target.to_string(), ".".to_string()),
        (target.to_string(), s(&m.ws).to_string()),
        (target.to_string(), "./packages/..".to_string()),
        (format!("{}/{target}", s(&m.ws)), ".".to_string()),
    ] {
        let (root, importers) = root_and_importers(&[&target, &path], &m.ws);
        assert_eq!(root, m.ws, "`{target}` with PATH `{path}`");
        assert_eq!(
            importers,
            vec![app_main.clone()],
            "`{target}` with PATH `{path}`"
        );
    }
    // A PATH between the marker folder and the project folder: `packages`.
    let (root, importers) = root_and_importers(&[target, "packages"], &m.ws);
    assert_eq!(root, m.ws.join("packages"));
    assert_eq!(importers, vec![app_main]);
}

/// A widened PATH widens the importer search only: the change-impact call graph of a
/// whole workspace can take minutes, so that step stays in the file's own project.
#[test]
fn g_change_impact_stays_in_the_files_own_project() {
    let m = mono();
    let r = run(
        &[
            "whatbreaks",
            "packages/core/src/index.ts",
            ".",
            "-f",
            "json",
        ],
        &m.ws,
        &[],
    );
    let json = json_of(&r, "widened");
    let impact = &json["sub_results"]["change-impact"];
    assert_eq!(impact["success"], true, "{json}");
    assert_eq!(
        impact["data"]["root"].as_str().map(PathBuf::from),
        Some(m.ws.join("packages/core")),
        "{json}"
    );
    assert_eq!(
        impact["data"]["changed_files"].as_array().map(Vec::len),
        Some(1),
        "{json}"
    );
    let r = run(
        &[
            "whatbreaks",
            "packages/core/src/index.ts",
            ".",
            "-f",
            "text",
        ],
        &m.ws,
        &[],
    );
    let line = format!(
        "(tests searched only in {})",
        m.ws.join("packages/core").display()
    );
    assert!(r.stdout.contains(&line), "{}", r.stdout);
    // Not widened: no `root`, as before.
    let r = run(
        &["whatbreaks", "packages/core/src/index.ts", "-f", "json"],
        &m.ws,
        &[],
    );
    let json = json_of(&r, "PATH omitted");
    assert!(
        json["sub_results"]["change-impact"]["data"]
            .get("root")
            .is_none(),
        "{json}"
    );
}

#[test]
fn g_path_omitted_still_scans_the_nearest_marker_folder() {
    let m = mono();
    let (root, importers) = root_and_importers(&["packages/core/src/index.ts"], &m.ws);
    assert_eq!(root, m.ws.join("packages/core"));
    assert!(importers.is_empty(), "{importers:?}");
}

#[test]
fn g_marker_above_or_at_path_still_sets_the_root() {
    let m = mono();
    // PATH below the marker folder: the marker folder is the root (as before).
    let (root, importers) =
        root_and_importers(&["packages/core/src/index.ts", "packages/core/src"], &m.ws);
    assert_eq!(root, m.ws.join("packages/core"));
    assert!(importers.is_empty(), "{importers:?}");
    // PATH naming the marker folder.
    let (root, _) = root_and_importers(&["packages/core/src/index.ts", "packages/core"], &m.ws);
    assert_eq!(root, m.ws.join("packages/core"));
}

/// PATH naming the home folder with a project (marker) inside it: the broad
/// folder is NOT made the root; the marker folder stays, as before.
#[cfg(unix)]
#[test]
fn g_broad_path_containing_a_marker_folder_keeps_the_marker_root() {
    let fx = broad();
    for dir in [&fx.home, &fx.tmp] {
        let proj = dir.join("proj");
        write(proj.join("package.json"), r#"{ "name": "p" }"#);
        write_pair(&proj.join("src"));
        let target = proj.join("src/lib.ts");
        let r = run(
            &["whatbreaks", s(&target), s(dir), "-f", "json"],
            &fx.cwd,
            &fx.envs(),
        );
        assert_eq!(r.code, Some(0), "{}", r.stderr);
        let json = json_of(&r, "broad PATH");
        assert_eq!(reported_path(&json), proj, "{json}");
    }
}
