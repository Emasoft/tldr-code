//! TRDD-JC5WUKRQ - a command that walks a folder must say so when a folder
//! inside the tree cannot be opened (chmod 000): `files_skipped` counts it,
//! `warnings` names it (JSON), and the text output names it too. Before the
//! fix these commands exited 0 with an answer that looked complete.
//!
//! The unreadable folder `locked/` holds the same kind of file as the readable
//! `good/`, so a command that skips it in silence returns a plausible answer.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

/// An unreadable folder 12 levels down: `secure` walks at most 10 levels, so only
/// the other analyses see it.
const DEEP_LOCKED: &str = "a/b/c/d/e/f/g/h/i/j/k/l/deeplocked";

const MOD_PY: &str = "import os\nclass Widget:\n    def __init__(self):\n        self.size = 1\n    def grow(self):\n        self.size += 1\n        return self.size\ndef helper_foo(x):\n    if x > 1:\n        return x + 1\n    return x\ndef unused_thing(y):\n    return os.path.join(\"a\", str(y))\nif __name__ == \"__main__\":\n    Widget().grow()\n    helper_foo(3)\n";
const TEST_MOD_PY: &str =
    "from mod import helper_foo\ndef test_helper_foo():\n    assert helper_foo(2) == 3\n";
const HIDDEN_PY: &str = "import json\nclass Hidden:\n    def go(self):\n        return helper_foo(1)\ndef hidden_func(a):\n    return json.dumps(a)\n";
const TEST_HIDDEN_PY: &str =
    "from hidden import hidden_func\ndef test_hidden_func():\n    assert hidden_func(1) == \"1\"\n";

/// A project with a readable `good/` and an unreadable `locked/`. The guard
/// restores the permissions on drop, also when an assertion failed, so the
/// temp folder can always be deleted.
struct LockedProject {
    dir: TempDir,
    locked: PathBuf,
}

impl LockedProject {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let good = dir.path().join("good");
        let locked = dir.path().join("locked");
        fs::create_dir(&good).expect("mkdir good");
        fs::create_dir(&locked).expect("mkdir locked");
        fs::write(good.join("mod.py"), MOD_PY).expect("write");
        fs::write(good.join("test_mod.py"), TEST_MOD_PY).expect("write");
        fs::write(locked.join("hidden.py"), HIDDEN_PY).expect("write");
        fs::write(locked.join("test_hidden.py"), TEST_HIDDEN_PY).expect("write");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        // Built before the assert so the guard restores the mode if it fails.
        let project = LockedProject { dir, locked };
        assert!(
            fs::read_dir(&project.locked).is_err(),
            "the fixture folder must really be unreadable (running as root?)"
        );
        project
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for LockedProject {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.locked, fs::Permissions::from_mode(0o755));
        // `locked2`, when a test adds it (see `a_folder_whose_name_prefixes_another_is_not_hidden`).
        let _ = fs::set_permissions(
            self.dir.path().join("locked2"),
            fs::Permissions::from_mode(0o755),
        );
        // `DEEP_LOCKED`, when a test adds it (see `secure_keeps_a_folder_only_another_walk_sees`).
        let _ = fs::set_permissions(
            self.dir.path().join(DEEP_LOCKED),
            fs::Permissions::from_mode(0o755),
        );
    }
}

/// Run `tldr <args> -f <format>`, `{DIR}` standing for the project folder.
fn run(project: &LockedProject, args: &[&str], format: &str) -> (String, String) {
    let dir = project.path().to_string_lossy().into_owned();
    let args: Vec<String> = args.iter().map(|a| a.replace("{DIR}", &dir)).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(&args)
        .args(["-f", format])
        .output()
        .expect("tldr failed to run");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "{args:?} -f {format} must exit 0, stdout: {stdout} stderr: {stderr}"
    );
    (stdout, stderr)
}

/// The report names the folder that could not be opened and why.
fn names_the_folder(text: &str) -> bool {
    text.contains("locked")
        && (text.contains("could not be read") || text.contains("ermission denied"))
}

fn check(args: &[&str]) {
    check_with(args, true);
}

/// `loc` already carries its own `warnings` and has no `files_skipped` field:
/// it passes `count_required = false`.
fn check_with(args: &[&str], count_required: bool) {
    let project = LockedProject::new();
    let (stdout, stderr) = run(&project, args, "json");
    let value: Value = serde_json::from_str(&stdout).expect("stdout should be valid JSON");
    let warnings: Vec<String> = value["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|w| w.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        warnings.iter().any(|w| names_the_folder(w)),
        "{args:?}: `warnings` must name the unreadable folder, got {warnings:?}; stderr: {stderr}"
    );
    assert!(
        !count_required || value["files_skipped"].as_u64().unwrap_or(0) >= 1,
        "{args:?}: `files_skipped` must count it: {stdout}"
    );
    let (text_out, text_err) = run(&project, args, "text");
    assert!(
        names_the_folder(&text_out),
        "{args:?}: the text output (stdout) must name the unreadable folder, stdout: {text_out} stderr: {text_err}"
    );
}

macro_rules! silent_walk_test {
    ($name:ident, [$($arg:expr),+ $(,)?]) => {
        #[test]
        fn $name() {
            check(&[$($arg),+]);
        }
    };
}

silent_walk_test!(
    structure_reports_an_unreadable_folder,
    ["structure", "{DIR}"]
);
silent_walk_test!(tree_reports_an_unreadable_folder, ["tree", "{DIR}"]);
silent_walk_test!(
    search_bm25_no_callgraph_reports_an_unreadable_folder,
    ["search", "helper", "{DIR}", "--no-callgraph"]
);
silent_walk_test!(
    search_bm25_with_callgraph_reports_an_unreadable_folder,
    ["search", "helper", "{DIR}"]
);
silent_walk_test!(
    search_regex_no_callgraph_reports_an_unreadable_folder,
    ["search", "--regex", "helper", "{DIR}", "--no-callgraph"]
);
silent_walk_test!(
    search_regex_with_callgraph_reports_an_unreadable_folder,
    ["search", "--regex", "helper", "{DIR}"]
);
silent_walk_test!(
    references_reports_an_unreadable_folder,
    ["references", "helper_foo", "{DIR}"]
);
silent_walk_test!(dead_reports_an_unreadable_folder, ["dead", "{DIR}"]);
silent_walk_test!(smells_reports_an_unreadable_folder, ["smells", "{DIR}"]);
silent_walk_test!(health_reports_an_unreadable_folder, ["health", "{DIR}"]);
silent_walk_test!(cohesion_reports_an_unreadable_folder, ["cohesion", "{DIR}"]);
silent_walk_test!(clones_reports_an_unreadable_folder, ["clones", "{DIR}"]);
silent_walk_test!(hubs_reports_an_unreadable_folder, ["hubs", "{DIR}"]);
silent_walk_test!(todo_reports_an_unreadable_folder, ["todo", "{DIR}"]);
/// `interface` prints a bare JSON array, with no place for `files_skipped` /
/// `warnings` (and its source is not part of this change): in JSON the shared
/// fallback in `main` names the folder on stderr, in text on stdout, last. The
/// answer stays exit 0.
#[test]
fn interface_reports_an_unreadable_folder() {
    let project = LockedProject::new();
    // JSON: stdout is the bare array, so the warning goes to stderr.
    let (_, stderr) = run(&project, &["interface", "{DIR}"], "json");
    assert!(
        names_the_folder(&stderr),
        "interface -f json stderr: {stderr}"
    );
    // Text: the skip block is the last thing on stdout.
    let (stdout, _) = run(&project, &["interface", "{DIR}"], "text");
    assert!(
        names_the_folder(&stdout),
        "interface -f text stdout: {stdout}"
    );
}
silent_walk_test!(temporal_reports_an_unreadable_folder, ["temporal", "{DIR}"]);
silent_walk_test!(
    specs_reports_an_unreadable_folder,
    ["specs", "--from-tests", "{DIR}"]
);
silent_walk_test!(verify_reports_an_unreadable_folder, ["verify", "{DIR}"]);
silent_walk_test!(
    invariants_reports_an_unreadable_folder,
    ["invariants", "{DIR}/good/mod.py", "--from-tests", "{DIR}"]
);
silent_walk_test!(
    api_check_reports_an_unreadable_folder,
    ["api-check", "{DIR}"]
);
silent_walk_test!(
    inheritance_reports_an_unreadable_folder,
    ["inheritance", "{DIR}"]
);
#[test]
fn loc_reports_an_unreadable_folder() {
    check_with(&["loc", "{DIR}"], false);
}
silent_walk_test!(deps_reports_an_unreadable_folder, ["deps", "{DIR}"]);
silent_walk_test!(
    importers_reports_an_unreadable_folder,
    ["importers", "json", "{DIR}"]
);
silent_walk_test!(debt_reports_an_unreadable_folder, ["debt", "{DIR}"]);
silent_walk_test!(patterns_reports_an_unreadable_folder, ["patterns", "{DIR}"]);
silent_walk_test!(surface_reports_an_unreadable_folder, ["surface", "{DIR}"]);

/// `surface --lang` walks the folder with its own code in each language: every
/// one of them names the unreadable folder.
#[test]
fn surface_names_the_folder_in_every_language() {
    let languages = [
        ("python", "py", "def a():\n    return 1\n"),
        ("typescript", "ts", "export function a() {}\n"),
        ("javascript", "js", "export function a() {}\n"),
        ("go", "go", "package a\n\nfunc A() {}\n"),
        ("rust", "rs", "pub fn a() {}\n"),
        ("java", "java", "public class A { public void a() {} }\n"),
        ("c", "c", "int a(void) { return 1; }\n"),
        ("cpp", "cpp", "int a() { return 1; }\n"),
        ("ruby", "rb", "def a\nend\n"),
        ("kotlin", "kt", "fun a() {}\n"),
        ("swift", "swift", "public func a() {}\n"),
        ("csharp", "cs", "public class A { public void B() {} }\n"),
        ("scala", "scala", "object A { def a(): Int = 1 }\n"),
        ("php", "php", "<?php\nfunction a() {}\n"),
        ("lua", "lua", "function a() end\n"),
        ("luau", "luau", "function a() end\n"),
        ("elixir", "ex", "defmodule A do\n  def a, do: 1\nend\n"),
        ("ocaml", "ml", "let a () = 1\n"),
    ];
    for (lang, ext, body) in languages {
        let project = LockedProject::new();
        fs::write(project.path().join("good").join(format!("a.{ext}")), body).expect("write");
        let (stdout, _) = run(&project, &["surface", "{DIR}", "--lang", lang], "json");
        let value: Value = serde_json::from_str(&stdout).expect("JSON");
        let warnings = value["warnings"].to_string();
        assert!(names_the_folder(&warnings), "{lang}: {stdout}");
        assert_eq!(value["files_skipped"], 1, "{lang}: {stdout}");
    }
}

/// Two unreadable folders where one name is a prefix of the other (`locked`,
/// `locked2`): both are counted and named, in every command that reports them.
#[test]
fn a_folder_whose_name_prefixes_another_is_not_hidden() {
    let project = LockedProject::new();
    let second = project.path().join("locked2");
    fs::create_dir(&second).expect("mkdir locked2");
    fs::write(second.join("more.py"), HIDDEN_PY).expect("write");
    fs::set_permissions(&second, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    assert!(fs::read_dir(&second).is_err(), "locked2 must be unreadable");
    for command in ["structure", "health", "vuln", "secure"] {
        let (stdout, _) = run(&project, &[command, "{DIR}"], "json");
        let value: Value = serde_json::from_str(&stdout).expect("JSON");
        let warnings: Vec<String> = value["warnings"]
            .as_array()
            .map(|w| {
                w.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let named = |dir: &str| {
            warnings.iter().any(|w| {
                w.contains(&format!("{}/{dir}:", project.path().display()))
                    || w.contains(&format!("/{dir}:"))
            })
        };
        assert!(
            named("locked") && named("locked2"),
            "{command}: {warnings:?}"
        );
        let count = value["files_skipped"]
            .as_u64()
            .or_else(|| value["summary"]["vulnerabilities_files_skipped"].as_u64());
        assert!(count.unwrap_or(0) >= 2, "{command}: {stdout}");
    }
}

/// An aggregate command walks the tree several times (and through more than
/// one spelling of the path): the folder is still counted and named once.
#[test]
fn an_unreadable_folder_is_counted_once_by_an_aggregate_command() {
    let project = LockedProject::new();
    for command in ["health", "todo", "verify"] {
        let (stdout, _) = run(&project, &[command, "{DIR}"], "json");
        let value: Value = serde_json::from_str(&stdout).expect("JSON");
        assert_eq!(value["files_skipped"], 1, "{command}: {stdout}");
        let named = value["warnings"]
            .as_array()
            .map(|w| {
                w.iter()
                    .filter(|x| names_the_folder(x.as_str().unwrap_or_default()))
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(named, 1, "{command}: {stdout}");
    }
}

/// The MCP `tldr_todo` tool passes on the skip fields of its secrets scan.
#[test]
fn mcp_todo_reports_an_unreadable_folder() {
    let project = LockedProject::new();
    let dir = project.path().to_string_lossy().into_owned();
    let result = tldr_mcp::tools::quality::handle_todo(serde_json::json!({ "path": dir }));
    let text = result.content[0].text.clone();
    let value: Value = serde_json::from_str(&text).expect("tool output is JSON");
    assert!(
        value["files_skipped"].as_u64().unwrap_or(0) >= 1,
        "files_skipped: {text}"
    );
    assert!(names_the_folder(&text), "warnings: {text}");
}

/// A tree with no unreadable folder gets no skip count and no skip warning.
#[test]
fn clean_tree_reports_no_skipped_folder() {
    let project = LockedProject::new();
    fs::set_permissions(&project.locked, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    for args in [["structure", "{DIR}"], ["smells", "{DIR}"]] {
        let (stdout, _) = run(&project, &args, "json");
        let value: Value = serde_json::from_str(&stdout).expect("JSON");
        assert!(
            value["files_skipped"].as_u64().unwrap_or(0) == 0,
            "{args:?}: {stdout}"
        );
        assert!(!stdout.contains("could not be read"), "{args:?}: {stdout}");
    }
}

/// SARIF and DOT are documents: the skip block must not be appended to stdout.
/// The warning goes to stderr; stdout still parses (SARIF) or ends with `}` (DOT).
#[test]
fn sarif_and_dot_stdout_stay_documents_and_stderr_names_the_folder() {
    let project = LockedProject::new();
    let (stdout, stderr) = run(&project, &["clones", "{DIR}"], "sarif");
    serde_json::from_str::<Value>(&stdout).expect("clones -f sarif: stdout must parse as JSON");
    assert!(
        names_the_folder(&stderr),
        "clones -f sarif stderr: {stderr}"
    );
    let dot_commands: [&[&str]; 5] = [
        &["calls", "{DIR}"],
        &["impact", "helper_foo", "{DIR}"],
        &["clones", "{DIR}"],
        &["inheritance", "{DIR}"],
        &["hubs", "{DIR}"],
    ];
    for args in dot_commands {
        let (stdout, stderr) = run(&project, args, "dot");
        assert!(
            stdout.trim_end().ends_with('}') && !stdout.contains("Files skipped"),
            "{args:?} -f dot: stdout must end with the closing brace: {stdout}"
        );
        assert!(
            names_the_folder(&stderr),
            "{args:?} -f dot: stderr must name the folder: {stderr}"
        );
    }
}

/// `vuln` and `secure` name the folder in their own report: it appears once in
/// stdout plus stderr, in every format (SARIF used to repeat it on stderr).
#[test]
fn vuln_and_secure_name_the_folder_once() {
    let project = LockedProject::new();
    for (args, format) in [
        (["vuln", "{DIR}"], "sarif"),
        (["vuln", "{DIR}"], "json"),
        (["vuln", "{DIR}"], "text"),
        (["secure", "{DIR}"], "json"),
        (["secure", "{DIR}"], "text"),
    ] {
        let (stdout, stderr) = run(&project, &args, format);
        let all = format!("{stdout}{stderr}");
        assert_eq!(
            all.matches("could not be read").count(),
            1,
            "{args:?} -f {format}: the folder must be named once: {all}"
        );
    }
}

/// `secure` and `vuln` name the folders THEIR walk met; a folder only another
/// walk sees (here 12 levels down, past `secure`'s depth limit) must still be
/// reported, not dropped with theirs: it is on stderr, and `locked` stays once.
#[test]
fn secure_keeps_a_folder_only_another_walk_sees() {
    let project = LockedProject::new();
    let deep = project.path().join(DEEP_LOCKED);
    fs::create_dir_all(&deep).expect("mkdir deep");
    fs::write(deep.join("z.py"), HIDDEN_PY).expect("write");
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    assert!(
        fs::read_dir(&deep).is_err(),
        "deeplocked must be unreadable"
    );
    let (stdout, stderr) = run(&project, &["secure", "{DIR}"], "json");
    assert!(
        stderr.contains("deeplocked") && stderr.contains("could not be read"),
        "the deep folder must be reported: stdout: {stdout} stderr: {stderr}"
    );
    let all = format!("{stdout}{stderr}");
    assert_eq!(
        all.matches("/locked: could not be read").count(),
        1,
        "locked must be named once: {all}"
    );
    // Text: the deep folder is in the skip block, last on stdout.
    let (text_out, _) = run(&project, &["secure", "{DIR}"], "text");
    assert!(
        text_out.contains("deeplocked") && text_out.contains("Files skipped"),
        "text must name the deep folder: {text_out}"
    );
    assert_eq!(
        text_out.matches("/locked: could not be read").count(),
        1,
        "locked must be named once in text: {text_out}"
    );
}

/// `--quiet` only silences progress: the folder is still in the report.
#[test]
fn quiet_keeps_the_folder_in_the_report() {
    let project = LockedProject::new();
    for command in ["structure", "vuln", "secure"] {
        let (stdout, _) = run(&project, &[command, "{DIR}", "-q"], "json");
        let value: Value = serde_json::from_str(&stdout).expect("JSON");
        let warnings = value["warnings"].to_string();
        assert!(names_the_folder(&warnings), "{command} -q: {stdout}");
    }
}

/// A reader that closed the pipe ends the run quietly (exit 0), never a panic
/// (exit 101): the skip block is written with a returned error, like the rest.
/// The pipe is closed before the child writes, so this guards the write path;
/// the block itself is only reached after a successful write, which a test
/// cannot arrange.
#[test]
fn a_closed_stdout_pipe_is_not_a_panic() {
    let project = LockedProject::new();
    let dir = project.path().to_string_lossy().into_owned();
    for format in ["text", "json"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .args(["structure", &dir, "-f", format])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn");
        drop(child.stdout.take());
        let status = child.wait().expect("wait");
        assert_eq!(status.code(), Some(0), "{format}: {status:?}");
    }
}

/// `diagnostics` ends with `process::exit` after printing (exit 1 when it found
/// errors), which bypasses `main`: the skip block must still be printed first.
/// A stand-in `pyright`, first on PATH, reports one error.
#[test]
fn diagnostics_with_errors_still_names_the_folder() {
    let project = LockedProject::new();
    let bin = TempDir::new().expect("tempdir");
    let tool = bin.path().join("pyright");
    fs::write(
        &tool,
        "#!/bin/sh\ncat <<'EOF'\n{\"generalDiagnostics\":[{\"file\":\"good/mod.py\",\"severity\":\"error\",\"message\":\"m\",\"rule\":\"r\",\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":1}}}]}\nEOF\n",
    )
    .expect("write");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    for format in ["text", "json"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .arg("diagnostics")
            .arg(project.path())
            .args(["--tools", "pyright", "-f", format])
            .env("PATH", &path)
            .output()
            .expect("tldr failed to run");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "-f {format} stdout: {stdout} stderr: {stderr}"
        );
        assert!(
            names_the_folder(&stdout),
            "-f {format} stdout: {stdout} stderr: {stderr}"
        );
    }
}

/// A command that answers "not found" (exit 20) after a walk that lost a folder
/// still names the folder: the symbol may be in it. Text: on stdout; JSON: on
/// stderr, with the error.
#[test]
fn a_symbol_not_found_still_names_the_folder() {
    let project = LockedProject::new();
    let dir = project.path().to_string_lossy().into_owned();
    // Go: for Python, `definition` follows imports and walks no folder.
    let file = format!("{dir}/good/a.go");
    fs::write(&file, "package a\n\nfunc A() { Hidden() }\n").expect("write");
    let cases: [&[&str]; 2] = [
        &["impact", "hidden_func", &dir],
        &[
            "definition",
            "--symbol",
            "Hidden",
            "--file",
            &file,
            "--project",
            &dir,
        ],
    ];
    for args in cases {
        for format in ["text", "json"] {
            let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
                .args(args)
                .args(["-f", format])
                .output()
                .expect("tldr failed to run");
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let all = format!("{args:?} -f {format} stdout: {stdout} stderr: {stderr}");
            assert_eq!(output.status.code(), Some(20), "{all}");
            let place = if format == "text" { &stdout } else { &stderr };
            assert!(names_the_folder(place), "{all}");
        }
    }
}

/// With `-O` the report goes to a file: the file names the folder once, and a
/// SARIF file (no place for the shared fields beyond its own) still has stderr
/// name it, so nothing is lost.
#[test]
fn output_file_keeps_the_folder() {
    let project = LockedProject::new();
    let out = TempDir::new().expect("tempdir");
    for (args, flag) in [(["vuln", "{DIR}"], "-O"), (["secure", "{DIR}"], "-o")] {
        let file = out.path().join(format!("{}.json", args[0]));
        let file_str = file.to_string_lossy().into_owned();
        let (stdout, stderr) = run(&project, &[args[0], args[1], flag, &file_str], "json");
        assert!(stdout.trim().is_empty(), "{args:?}: stdout: {stdout}");
        let body = fs::read_to_string(&file).expect("output file");
        assert_eq!(
            body.matches("could not be read").count(),
            1,
            "{args:?}: the file names the folder once: {body} stderr: {stderr}"
        );
    }
    let file = out.path().join("vuln.sarif");
    let file_str = file.to_string_lossy().into_owned();
    let (_, stderr) = run(&project, &["vuln", "{DIR}", "-O", &file_str], "sarif");
    let body = fs::read_to_string(&file).expect("sarif file");
    serde_json::from_str::<Value>(&body).expect("the SARIF file parses");
    assert!(
        names_the_folder(&body) || names_the_folder(&stderr),
        "sarif -O: the folder must be somewhere: {body} {stderr}"
    );
}

/// A broken symlink or a symlink loop is not a read failure: `inheritance`
/// follows links, and neither hides anything another command would read.
#[test]
fn broken_symlink_and_symlink_loop_are_not_skipped_files() {
    for kind in ["broken", "loop"] {
        let project = LockedProject::new();
        let link = project.path().join("good").join(kind);
        let target = if kind == "broken" { "nowhere" } else { "." };
        std::os::unix::fs::symlink(target, &link).expect("symlink");
        let (stdout, _) = run(&project, &["inheritance", "{DIR}"], "json");
        let value: Value = serde_json::from_str(&stdout).expect("JSON");
        // Only the unreadable folder is a skip.
        assert_eq!(value["files_skipped"], 1, "{kind}: {stdout}");
        assert!(
            !stdout.contains(&format!("good/{kind}")),
            "{kind}: the link must not be reported: {stdout}"
        );
    }
}

/// A command that prints its text in several pieces (`halstead`): the skip
/// block, when it is printed at all, is the last thing in stdout.
#[test]
fn the_skip_block_is_the_last_thing_a_multi_piece_text_report_prints() {
    let project = LockedProject::new();
    for args in [
        ["halstead", "{DIR}"],
        ["cohesion", "{DIR}"],
        ["temporal", "{DIR}"],
    ] {
        let (stdout, _) = run(&project, &args, "text");
        assert!(names_the_folder(&stdout), "{args:?}: {stdout}");
        if let Some(at) = stdout.rfind("Files skipped") {
            let tail: Vec<&str> = stdout[at..].lines().skip(1).collect();
            assert!(
                tail.iter()
                    .all(|l| l.trim().is_empty() || l.trim_start().starts_with("Skipped ")),
                "{args:?}: text after the skip block: {stdout}"
            );
        }
    }
}
