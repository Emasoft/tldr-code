//! `vuln` and `secure` never report a clean scan for a language the taint
//! engine does not analyze (TRDD-W10DSBTZ, taint-language-scope-v1).
//!
//! Before the fix:
//! - `vuln x.toml --lang json` and `secure x.toml --lang json` exited 0 with no
//!   findings (vuln also said `files_scanned: 1`), while the same file without
//!   `--lang` exited 2;
//! - a folder holding only JSON exited 0 with no hint that nothing was scanned;
//! - `secure FILE` without `--lang` told the user to pass `--lang json`, the
//!   advice `vuln` dropped in commit 141d0373.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn tldr_cmd() -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    // Text output must not carry ANSI escapes, or substring checks miss.
    cmd.env("NO_COLOR", "1");
    cmd
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create_dir_all");
    }
    fs::write(path, contents).expect("write");
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str], target: &Path, extra: &[&str]) -> Run {
    let output = tldr_cmd()
        .args(args)
        .arg(target)
        .args(extra)
        .output()
        .expect("run tldr");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn json_of(run: &Run) -> Value {
    serde_json::from_str(&run.stdout).expect("stdout is JSON")
}

fn warnings_of(report: &Value) -> Vec<String> {
    report["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn has_nothing_scanned_warning(report: &Value) -> bool {
    warnings_of(report)
        .iter()
        .any(|w| w.contains("nothing was scanned"))
}

const PY_VULN: &str = "import os\n\ndef f(x):\n    os.system(input())\n";

/// A folder with only JSON: no file of a language the taint engine covers.
fn json_only_dir() -> tempfile::TempDir {
    let dir = tempdir().expect("tempdir");
    write_file(&dir.path().join("a.json"), "{\"a\": 1}\n");
    dir
}

/// A folder with JSON plus one Python file that has a real finding.
fn mixed_dir() -> tempfile::TempDir {
    let dir = tempdir().expect("tempdir");
    write_file(&dir.path().join("a.json"), "{\"a\": 1}\n");
    write_file(&dir.path().join("b.py"), PY_VULN);
    dir
}

// -----------------------------------------------------------------------------
// A single file of an uncovered language: exit 2, with or without --lang.
// -----------------------------------------------------------------------------

#[test]
fn single_file_with_uncovered_lang_exits_2() {
    let dir = tempdir().expect("tempdir");
    let json = dir.path().join("x.json");
    write_file(&json, "{\"a\": 1}\n");
    let toml = dir.path().join("x.toml");
    write_file(&toml, "[a]\nb = 1\n");

    for cmd in ["vuln", "secure"] {
        for (file, lang, shown) in [(&json, "json", "json"), (&toml, "json", "json")] {
            let r = run(&[cmd], file, &["--lang", lang]);
            assert_eq!(
                r.code, 2,
                "{cmd} {file:?} --lang {lang} must exit 2, got {}\nstdout:\n{}\nstderr:\n{}",
                r.code, r.stdout, r.stderr
            );
            assert!(
                r.stderr.contains(&format!("does not cover {shown} files")),
                "{cmd}: stderr must name the uncovered language {shown}; got:\n{}",
                r.stderr
            );
        }
    }
}

/// The engine picks the language from the file extension, so `--lang python`
/// on a TOML file used to scan nothing and report clean.
#[test]
fn single_file_with_covered_lang_but_uncovered_extension_exits_2() {
    let dir = tempdir().expect("tempdir");
    let toml = dir.path().join("x.toml");
    write_file(&toml, "[a]\nb = 1\n");

    for cmd in ["vuln", "secure"] {
        let r = run(&[cmd], &toml, &["--lang", "python"]);
        assert_eq!(
            r.code, 2,
            "{cmd} x.toml --lang python must exit 2, got {}\nstdout:\n{}\nstderr:\n{}",
            r.code, r.stdout, r.stderr
        );
        assert!(
            r.stderr.contains("does not cover toml files"),
            "{cmd}: stderr must name toml; got:\n{}",
            r.stderr
        );
    }
}

/// `secure` without `--lang` reuses the wording of `vuln`: it never suggests
/// the uncovered language and does not carry the stale list of four languages.
#[test]
fn secure_autodetect_error_uses_the_vuln_wording() {
    let dir = tempdir().expect("tempdir");
    let json = dir.path().join("x.json");
    write_file(&json, "{\"a\": 1}\n");

    let vuln = run(&["vuln"], &json, &[]);
    let secure = run(&["secure"], &json, &[]);
    assert_eq!(vuln.code, 2, "vuln: {}", vuln.stderr);
    assert_eq!(secure.code, 2, "secure: {}", secure.stderr);
    assert!(
        secure.stderr.contains("does not cover json files"),
        "secure stderr must say the engine does not cover json; got:\n{}",
        secure.stderr
    );
    assert!(
        !secure.stderr.contains("--lang json"),
        "secure must not suggest --lang json; got:\n{}",
        secure.stderr
    );
    assert!(
        !secure.stderr.contains("Autodetect-by-extension")
            && !secure.stderr.contains("not yet supported by autodetect"),
        "secure must not carry the stale wording; got:\n{}",
        secure.stderr
    );
    assert!(
        secure.stderr.contains("--lang python"),
        "secure must point at a usable --lang; got:\n{}",
        secure.stderr
    );
}

// -----------------------------------------------------------------------------
// A folder with no file of a covered language: exit code unchanged (0), but the
// report says nothing was scanned.
// -----------------------------------------------------------------------------

#[test]
fn vuln_folder_without_covered_files_says_nothing_was_scanned() {
    let dir = json_only_dir();
    for extra in [&[][..], &["--lang", "json"][..]] {
        let r = run(&["vuln"], dir.path(), extra);
        assert_eq!(r.code, 0, "exit code is kept; got {}\n{}", r.code, r.stderr);
        let report = json_of(&r);
        assert_eq!(report["files_scanned"], 0, "extra {extra:?}: {report}");
        assert!(
            has_nothing_scanned_warning(&report),
            "extra {extra:?}: warnings must say nothing was scanned; got:\n{report}"
        );
    }
}

#[test]
fn secure_folder_without_covered_files_says_nothing_was_scanned() {
    let dir = json_only_dir();
    for extra in [&[][..], &["--lang", "json"][..]] {
        let r = run(&["secure"], dir.path(), extra);
        assert_eq!(r.code, 0, "exit code is kept; got {}\n{}", r.code, r.stderr);
        let report = json_of(&r);
        assert!(
            has_nothing_scanned_warning(&report),
            "extra {extra:?}: warnings must say nothing was scanned; got:\n{report}"
        );
    }
}

#[test]
fn text_output_does_not_read_as_a_clean_scan() {
    let dir = json_only_dir();

    let v = run(&["vuln"], dir.path(), &["--format", "text"]);
    assert_eq!(v.code, 0, "{}", v.stderr);
    assert!(
        v.stdout.contains("nothing was scanned"),
        "vuln text must say nothing was scanned; got:\n{}",
        v.stdout
    );
    assert!(
        !v.stdout.contains("No vulnerabilities found."),
        "vuln text must not claim a clean scan; got:\n{}",
        v.stdout
    );

    let s = run(&["secure"], dir.path(), &["--format", "text"]);
    assert_eq!(s.code, 0, "{}", s.stderr);
    assert!(
        s.stdout.contains("nothing was scanned"),
        "secure text must say nothing was scanned; got:\n{}",
        s.stdout
    );
    assert!(
        !s.stdout.contains("No security issues found."),
        "secure text must not claim a clean scan; got:\n{}",
        s.stdout
    );
}

/// Regression guard, not a bug reproduction: a mixed folder keeps scanning its
/// covered files and does not warn. It passes on the old code by design.
#[test]
fn mixed_folder_still_scans_covered_files_without_warning() {
    let mixed = mixed_dir();

    let v = run(&["vuln"], mixed.path(), &[]);
    assert_eq!(v.code, 0, "{}", v.stderr);
    let vr = json_of(&v);
    assert_eq!(vr["files_scanned"], 1, "{vr}");
    assert!(
        vr["findings"].as_array().is_some_and(|f| !f.is_empty()),
        "the Python finding must survive; got:\n{vr}"
    );
    assert!(!has_nothing_scanned_warning(&vr), "{vr}");

    let s = run(&["secure"], mixed.path(), &[]);
    assert_eq!(s.code, 0, "{}", s.stderr);
    let sr = json_of(&s);
    assert!(
        sr["summary"]["taint_count"]
            .as_u64()
            .is_some_and(|n| n >= 1),
        "the Python taint finding must survive; got:\n{sr}"
    );
    assert!(!has_nothing_scanned_warning(&sr), "{sr}");
}

/// The same JSON file with no Python beside it is the new warning case; this
/// is what fails on the old code.
#[test]
fn json_only_folder_warns_while_mixed_folder_does_not() {
    let mixed = mixed_dir();
    let only = json_only_dir();

    let vm = json_of(&run(&["vuln"], mixed.path(), &[]));
    assert!(!has_nothing_scanned_warning(&vm), "{vm}");
    let vo = json_of(&run(&["vuln"], only.path(), &[]));
    assert!(has_nothing_scanned_warning(&vo), "{vo}");
}

// -----------------------------------------------------------------------------
// TRDD-0C8BNHQV gap 1: a single file with no recognised extension.
// -----------------------------------------------------------------------------

/// An `.xyz` file (an unknown extension is never sniffed) and an extensionless
/// file that sniffs to text (a Makefile) cannot be analyzed: exit 2, never
/// clean. An extensionless script whose shebang names a covered language is
/// scanned instead (see the shebang tests).
#[test]
fn single_file_without_recognised_extension_exits_2() {
    let dir = tempdir().expect("tempdir");
    let cases = [
        ("Makefile", "all:\n\techo hi\n", "does not cover text files"),
        (
            "notes.xyz",
            "#!/usr/bin/env python3\nprint(1)\n",
            "no recognised source extension",
        ),
    ];
    for (name, body, needle) in cases {
        let file = dir.path().join(name);
        write_file(&file, body);
        for cmd in ["vuln", "secure"] {
            for extra in [&[][..], &["--lang", "python"][..]] {
                let r = run(&[cmd], &file, extra);
                assert_eq!(
                    r.code, 2,
                    "{cmd} {name} {extra:?} must exit 2, got {}\nstdout:\n{}\nstderr:\n{}",
                    r.code, r.stdout, r.stderr
                );
                assert!(
                    r.stderr.contains(needle),
                    "{cmd} {name}: stderr must contain {needle:?}; got:\n{}",
                    r.stderr
                );
            }
        }
    }
}

// -----------------------------------------------------------------------------
// TRDD-78RN8MQH: shebang scripts are scanned, SARIF carries the warning.
// -----------------------------------------------------------------------------

fn shebang_python() -> String {
    format!("#!/usr/bin/env python3\n{PY_VULN}")
}

/// An extensionless script whose shebang names a covered language is
/// analyzed by `vuln` and `secure`, as a single file and inside a folder.
#[test]
fn shebang_script_is_scanned() {
    let dir = tempdir().expect("tempdir");
    let script = dir.path().join("runme");
    write_file(&script, &shebang_python());

    for target in [script.as_path(), dir.path()] {
        let v = run(&["vuln"], target, &[]);
        assert_eq!(v.code, 0, "{target:?} vuln: {}", v.stderr);
        let vr = json_of(&v);
        assert_eq!(vr["files_scanned"], 1, "{target:?} vuln: {vr}");
        assert!(
            vr["findings"].as_array().is_some_and(|f| !f.is_empty()),
            "{target:?} vuln: the script must be analyzed: {vr}"
        );

        let s = run(&["secure"], target, &[]);
        assert_eq!(s.code, 0, "{target:?} secure: {}", s.stderr);
        let sr = json_of(&s);
        assert!(
            sr["summary"]["taint_count"]
                .as_u64()
                .is_some_and(|n| n >= 1),
            "{target:?} secure: the script must be analyzed: {sr}"
        );
    }
}

/// A shebang for a language taint analysis does not cover is refused.
#[test]
fn uncovered_shebang_script_exits_2() {
    let dir = tempdir().expect("tempdir");
    let script = dir.path().join("runme");
    write_file(&script, "#!/bin/bash\necho hi\n");
    for cmd in ["vuln", "secure"] {
        let r = run(&[cmd], &script, &[]);
        assert_eq!(r.code, 2, "{cmd}: {}{}", r.stdout, r.stderr);
        assert!(
            r.stderr.contains("does not cover bash files"),
            "{cmd}: {}",
            r.stderr
        );
    }
}

/// A folder walk takes a shebang script of ANY covered language when no
/// `--lang` narrows it, the same rule as a single file: a node script alone in
/// a folder is scanned, not dropped.
#[test]
fn folder_with_only_a_node_shebang_script_scans_it() {
    let dir = tempdir().expect("tempdir");
    write_file(
        &dir.path().join("runme"),
        "#!/usr/bin/env node\nconst cp = require(\"child_process\");\nfunction f(req) { cp.exec(req.query.cmd); }\n",
    );
    let v = run(&["vuln"], dir.path(), &[]);
    assert_eq!(v.code, 0, "{}", v.stderr);
    let vr = json_of(&v);
    assert_eq!(vr["files_scanned"], 1, "{vr}");
    assert!(!has_nothing_scanned_warning(&vr), "{vr}");

    let s = run(&["secure"], dir.path(), &[]);
    assert_eq!(s.code, 0, "{}", s.stderr);
    assert!(!has_nothing_scanned_warning(&json_of(&s)), "{}", s.stdout);
}

fn mixed_language_dir() -> tempfile::TempDir {
    let dir = tempdir().expect("tempdir");
    // Python is the majority (autodetected); one Rust and two Go files are
    // covered languages the scan leaves out.
    write_file(&dir.path().join("a.py"), PY_VULN);
    write_file(&dir.path().join("b.py"), PY_VULN);
    write_file(&dir.path().join("c.py"), PY_VULN);
    write_file(&dir.path().join("lib.rs"), "pub fn f() {}\n");
    write_file(&dir.path().join("x.go"), "package main\nfunc main() {}\n");
    write_file(&dir.path().join("y.go"), "package main\nfunc f() {}\n");
    dir
}

/// With no `--lang`, only the detected language is scanned; the report names the
/// covered languages it left out, with file counts (the scan is not widened).
#[test]
fn mixed_language_folder_names_the_languages_it_left_out() {
    let dir = mixed_language_dir();

    let v = run(&["vuln"], dir.path(), &[]);
    assert_eq!(v.code, 0, "{}", v.stderr);
    let vr = json_of(&v);
    assert_eq!(vr["files_scanned"], 3, "the scan must not be widened: {vr}");
    let warnings = warnings_of(&vr);
    for expected in ["1 rust file", "2 go file", "python", "--lang"] {
        assert!(
            warnings.iter().any(|w| w.contains(expected)),
            "a warning must contain {expected:?}: {vr}"
        );
    }
    assert!(!has_nothing_scanned_warning(&vr), "{vr}");

    let s = run(&["secure"], dir.path(), &[]);
    assert_eq!(s.code, 0, "{}", s.stderr);
    let sr = json_of(&s);
    let warnings = warnings_of(&sr);
    for expected in ["1 rust file", "2 go file", "python"] {
        assert!(
            warnings.iter().any(|w| w.contains(expected)),
            "secure: a warning must contain {expected:?}: {sr}"
        );
    }
}

/// An explicit `--lang` is the user's choice: nothing is "left out". A folder of
/// one language has nothing to name either.
#[test]
fn no_left_out_warning_with_explicit_lang_or_a_single_language() {
    let dir = mixed_language_dir();
    for cmd in ["vuln", "secure"] {
        let r = run(&[cmd], dir.path(), &["--lang", "python"]);
        assert_eq!(r.code, 0, "{cmd}: {}", r.stderr);
        assert!(
            !warnings_of(&json_of(&r))
                .iter()
                .any(|w| w.contains("Not scanned")),
            "{cmd} --lang python: {}",
            r.stdout
        );
    }
    let only = tempdir().expect("tempdir");
    write_file(&only.path().join("a.py"), PY_VULN);
    for cmd in ["vuln", "secure"] {
        let r = run(&[cmd], only.path(), &[]);
        assert!(
            !warnings_of(&json_of(&r))
                .iter()
                .any(|w| w.contains("Not scanned")),
            "{cmd} single language: {}",
            r.stdout
        );
    }
}

/// Puts a directory mode back on drop, so a failed assertion cannot leave an
/// unreadable folder behind for the tempdir cleanup.
#[cfg(unix)]
struct RestoreMode(std::path::PathBuf);

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// A subfolder the walk cannot open used to vanish from the `vuln` and `secure`
/// folder walks (`ProjectWalker` dropped the error): the scan read as complete.
/// It is now counted in `files_skipped` and named in `warnings`
/// (TRDD-9LWUVMOU).
#[cfg(unix)]
#[test]
fn an_unreadable_subfolder_is_reported_by_vuln_and_secure() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().expect("tempdir");
    write_file(&dir.path().join("good.py"), PY_VULN);
    let sub = dir.path().join("locked");
    write_file(&sub.join("hidden.py"), PY_VULN);
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).expect("chmod");
    let _restore = RestoreMode(sub.clone());
    // Running as root (or on a filesystem that ignores modes) can still read it.
    if fs::read_dir(&sub).is_ok() {
        return;
    }
    for cmd in ["vuln", "secure"] {
        let r = run(&[cmd], dir.path(), &[]);
        assert_eq!(r.code, 0, "{cmd}: {}", r.stderr);
        let report = json_of(&r);
        assert_eq!(report["files_skipped"], 1, "{cmd}: {report}");
        assert!(
            warnings_of(&report).iter().any(|w| w.contains("locked")),
            "{cmd}: the unreadable folder must be named: {report}"
        );
        assert!(!has_nothing_scanned_warning(&report), "{cmd}: {report}");
    }
}

/// SARIF of a scan that analyzed nothing carries the warning as an invocation
/// toolExecutionNotification (SARIF 2.1.0); a normal scan has no invocations.
#[test]
fn sarif_of_a_zero_file_scan_carries_a_notification() {
    let only = json_only_dir();
    let r = run(&["vuln"], only.path(), &["--format", "sarif"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let sarif = json_of(&r);
    assert_eq!(sarif["version"], "2.1.0", "{sarif}");
    let invocation = &sarif["runs"][0]["invocations"][0];
    assert_eq!(invocation["executionSuccessful"], true, "{sarif}");
    let notification = &invocation["toolExecutionNotifications"][0];
    assert_eq!(notification["level"], "warning", "{sarif}");
    assert!(
        notification["message"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("nothing was scanned")),
        "{sarif}"
    );

    let mixed = mixed_dir();
    let m = json_of(&run(&["vuln"], mixed.path(), &["--format", "sarif"]));
    assert!(
        m["runs"][0].get("invocations").is_none(),
        "a normal scan adds nothing: {m}"
    );
}

// -----------------------------------------------------------------------------
// TRDD-0C8BNHQV gap 2: every candidate file skipped (binary, unreadable).
// -----------------------------------------------------------------------------

/// Not valid UTF-8 and not a UTF-16 BOM: skipped by both commands.
const BINARY_PY: &[u8] = b"\x80\x81\x82\x83 not text";

fn assert_skipped_only_reads_as_nothing_scanned(target: &Path, label: &str) {
    let v = run(&["vuln"], target, &[]);
    assert_eq!(v.code, 0, "{label} vuln: {}", v.stderr);
    let vr = json_of(&v);
    assert_eq!(vr["files_scanned"], 0, "{label} vuln: {vr}");
    assert_eq!(vr["files_skipped"], 1, "{label} vuln: {vr}");
    assert!(has_nothing_scanned_warning(&vr), "{label} vuln: {vr}");

    let s = run(&["secure"], target, &[]);
    assert_eq!(s.code, 0, "{label} secure: {}", s.stderr);
    assert!(
        has_nothing_scanned_warning(&json_of(&s)),
        "{label} secure: {}",
        s.stdout
    );

    let vt = run(&["vuln"], target, &["--format", "text"]);
    assert!(
        vt.stdout.contains("Nothing was scanned.")
            && !vt.stdout.contains("No vulnerabilities found."),
        "{label} vuln text: {}",
        vt.stdout
    );
    let st = run(&["secure"], target, &["--format", "text"]);
    assert!(
        st.stdout.contains("Nothing was scanned.")
            && !st.stdout.contains("No security issues found."),
        "{label} secure text: {}",
        st.stdout
    );
}

#[test]
fn binary_only_folder_and_file_read_as_nothing_scanned() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("bad.py"), BINARY_PY).expect("write");
    assert_skipped_only_reads_as_nothing_scanned(dir.path(), "folder");
    assert_skipped_only_reads_as_nothing_scanned(&dir.path().join("bad.py"), "file");
}

#[cfg(unix)]
#[test]
fn unreadable_only_folder_and_file_read_as_nothing_scanned() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().expect("tempdir");
    let file = dir.path().join("locked.py");
    fs::write(&file, PY_VULN).expect("write");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("chmod");
    // Running as root (or on a filesystem that ignores modes) can still read it.
    if fs::read(&file).is_ok() {
        return;
    }
    let outcome = std::panic::catch_unwind(|| {
        assert_skipped_only_reads_as_nothing_scanned(dir.path(), "folder");
        assert_skipped_only_reads_as_nothing_scanned(&dir.path().join("locked.py"), "file");
    });
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("restore chmod");
    assert!(outcome.is_ok(), "unreadable-file scan read as clean");
}

/// A skipped file beside an analyzed one must not trigger the warning.
#[test]
fn skipped_file_beside_an_analyzed_one_does_not_warn() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("bad.py"), BINARY_PY).expect("write");
    write_file(&dir.path().join("good.py"), PY_VULN);
    let vr = json_of(&run(&["vuln"], dir.path(), &[]));
    assert_eq!(vr["files_scanned"], 1, "{vr}");
    assert!(!has_nothing_scanned_warning(&vr), "{vr}");
    let sr = json_of(&run(&["secure"], dir.path(), &[]));
    assert!(!has_nothing_scanned_warning(&sr), "{sr}");
}
