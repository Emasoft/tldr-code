//! `-f compact` prints ONE line of JSON on every command that writes its own
//! JSON (TRDD-F6EFGFTG, compact-single-line-v1).
//!
//! Before the fix `vuln`, `taint`, `reaching-defs`, `cohesion`, `temporal`,
//! `resources`, `diff`, `available --killed-by`, `daemon status`, `cache stats`
//! and `stats` printed indented JSON under `-f compact` (their match arm for
//! `Json | Compact`, or a `_` fallback, called `to_string_pretty`), and
//! `explain -o` / `definition -o` wrote an indented file. `secure`, `tree` and
//! `structure` already printed one line and are kept as guards.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

const A_PY: &str = "import os\n\ndef f(x):\n    y = x + 1\n    os.system(input())\n    return y\n\ndef g(a):\n    return f(a) * 2\n\nclass C:\n    def m(self):\n        return g(1)\n";
const B_PY: &str = "from a import f\n\ndef h():\n    return f(2)\n";

fn project() -> tempfile::TempDir {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("a.py"), A_PY).expect("write a.py");
    fs::write(dir.path().join("b.py"), B_PY).expect("write b.py");
    dir
}

/// Runs `tldr <args> -f compact` in `cwd` and returns stdout.
fn compact(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env("NO_COLOR", "1")
        .current_dir(cwd)
        .args(args)
        .args(["-f", "compact"])
        .output()
        .expect("run tldr");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// One line of valid JSON, nothing else on stdout.
fn assert_one_line_json(what: &str, text: &str) {
    let body = text.trim_end_matches('\n');
    assert!(!body.is_empty(), "{what}: no output");
    assert_eq!(
        body.lines().count(),
        1,
        "{what}: -f compact must print one line, got:\n{text}"
    );
    let parsed: Result<Value, _> = serde_json::from_str(body);
    assert!(parsed.is_ok(), "{what}: not JSON: {body}");
}

fn check(what: &str, cwd: &Path, args: &[&str]) {
    assert_one_line_json(what, &compact(cwd, args));
}

#[test]
fn analysis_commands_print_one_line() {
    let dir = project();
    let p = dir.path();
    let a = p.join("a.py");
    let b = p.join("b.py");
    let (ps, as_, bs) = (
        p.to_str().expect("utf8"),
        a.to_str().expect("utf8"),
        b.to_str().expect("utf8"),
    );
    check("vuln", p, &["vuln", ps]);
    check("taint", p, &["taint", as_, "f"]);
    check("reaching-defs", p, &["reaching-defs", as_, "f"]);
    check("cohesion", p, &["cohesion", ps]);
    check("temporal", p, &["temporal", ps]);
    check("resources", p, &["resources", as_]);
    check("diff", p, &["diff", as_, bs]);
    check(
        "available --killed-by",
        p,
        &["available", as_, "f", "--killed-by", "x"],
    );
    // Guards: these already printed one line.
    check("secure", p, &["secure", ps]);
    check("tree", p, &["tree", ps]);
    check("structure", p, &["structure", ps]);
}

#[test]
fn daemon_status_commands_print_one_line() {
    let dir = project();
    let p = dir.path();
    check("daemon status", p, &["daemon", "status"]);
    check("cache stats", p, &["cache", "stats"]);
    check("stats", p, &["stats"]);
    check("daemon list", p, &["daemon", "list"]);
}

#[test]
fn output_files_are_one_line() {
    let dir = project();
    let p = dir.path();
    let a = p.join("a.py");
    let as_ = a.to_str().expect("utf8");
    // (label, output flag, args): `definition` spells the flag `-O`.
    for (what, flag, args) in [
        ("explain -o", "-o", vec!["explain", as_, "f"]),
        ("definition -O", "-O", vec!["definition", as_, "3", "4"]),
    ] {
        let out = p.join(format!("{}.json", what.replace([' ', '-'], "_")));
        let out_s = out.to_str().expect("utf8").to_owned();
        let mut full = args.clone();
        full.extend([flag, out_s.as_str()]);
        compact(p, &full);
        let written = fs::read_to_string(&out).expect("the -o file was written");
        assert_one_line_json(what, &written);
    }
}
