//! TRDD-J3RNWLAP: `-o` / `-O` is honored under every output format.
//!
//! `diff` wrote the output file for `json` and `text` only; its fallback arm
//! (which serves `compact`) printed to stdout and left the file unwritten, so a
//! pipeline that asked for a file got no file. Every command that takes an
//! output file is checked here under `json`, `compact` and `text`: the file
//! exists and is not empty, and (all but `explain`, which also echoes to
//! stdout) nothing is printed.

use assert_cmd::Command;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

const A_PY: &str = "import os\n\ndef f(x):\n    y = x + 1\n    os.system(input())\n    return y\n\ndef g(a):\n    return f(a) * 2\n";
const B_PY: &str = "from a import f\n\ndef h():\n    return f(2)\n";

/// Runs `tldr <args> <flag> <out> -f <format>`; returns (stdout, file content).
fn run_with_output(cwd: &Path, args: &[&str], flag: &str, format: &str) -> (String, String) {
    let out = cwd.join(format!("out-{}-{}.txt", args[0], format));
    let output = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env("NO_COLOR", "1")
        .current_dir(cwd)
        .args(args)
        .args([flag, out.to_str().expect("utf8"), "-f", format])
        .output()
        .expect("run tldr");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let written = fs::read_to_string(&out).unwrap_or_default();
    (stdout, written)
}

#[test]
fn the_output_file_is_written_under_every_format() {
    let dir = tempdir().expect("tempdir");
    let p = dir.path();
    fs::write(p.join("a.py"), A_PY).expect("write a.py");
    fs::write(p.join("b.py"), B_PY).expect("write b.py");
    let (a, b, ps) = (
        p.join("a.py").to_str().expect("utf8").to_owned(),
        p.join("b.py").to_str().expect("utf8").to_owned(),
        p.to_str().expect("utf8").to_owned(),
    );
    // (command, output flag, whether it also echoes to stdout)
    let cases: Vec<(Vec<&str>, &str, bool)> = vec![
        (vec!["secure", ps.as_str()], "-o", false),
        (vec!["vuln", ps.as_str()], "-O", false),
        (vec!["explain", a.as_str(), "f"], "-o", true),
        (vec!["definition", a.as_str(), "3", "4"], "-O", false),
        (vec!["api-check", ps.as_str()], "-O", false),
        (vec!["todo", ps.as_str()], "-O", false),
        (vec!["diff", a.as_str(), b.as_str()], "-O", false),
    ];
    for (args, flag, echoes) in cases {
        for format in ["json", "compact", "text"] {
            let (stdout, written) = run_with_output(p, &args, flag, format);
            assert!(
                !written.trim().is_empty(),
                "{} -f {format}: {flag} was ignored (stdout: {stdout:?})",
                args[0]
            );
            if !echoes {
                assert!(
                    stdout.trim().is_empty(),
                    "{} -f {format}: printed to stdout despite {flag}: {stdout:?}",
                    args[0]
                );
            }
        }
    }
}

/// Directory forms of `diff` write the file too (the two-file form is above).
#[test]
fn directory_diff_honors_the_output_file() {
    let dir = tempdir().expect("tempdir");
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    fs::create_dir_all(&one).expect("mkdir");
    fs::create_dir_all(&two).expect("mkdir");
    fs::write(one.join("a.py"), "def f(x):\n    return x\n").expect("write");
    fs::write(two.join("a.py"), "def f(x):\n    return x + 1\n").expect("write");
    let args = vec![
        "diff",
        one.to_str().expect("utf8"),
        two.to_str().expect("utf8"),
        "-g",
        "file",
    ];
    for format in ["json", "compact", "text"] {
        let (stdout, written) = run_with_output(dir.path(), &args, "-O", format);
        assert!(
            !written.trim().is_empty(),
            "diff -g file -f {format}: -O was ignored (stdout: {stdout:?})"
        );
        assert!(stdout.trim().is_empty(), "{format}: {stdout:?}");
    }
}

/// `fix apply --diff -o FILE` printed the diff and left the file unwritten, for
/// every format (the `--diff` branch never looked at `-o`).
#[test]
fn fix_apply_diff_honors_the_output_file() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("e.py");
    fs::write(&src, "import json\nprint(os.getcwd())\n").expect("write");
    let args = vec![
        "fix",
        "apply",
        "--source",
        src.to_str().expect("utf8"),
        "-e",
        "NameError: name 'os' is not defined",
        "--diff",
    ];
    for format in ["json", "compact", "text"] {
        let (stdout, written) = run_with_output(dir.path(), &args, "-o", format);
        assert!(
            !written.trim().is_empty(),
            "fix apply --diff -f {format}: -o was ignored (stdout: {stdout:?})"
        );
        assert!(stdout.trim().is_empty(), "{format}: {stdout:?}");
    }
}
