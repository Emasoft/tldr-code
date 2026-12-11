//! ansi-search-v1 (TRDD-AFBD76TV): `tldr search --ansi <visible|codes|raw>`. `codes` finds an OSC 8
//! link by its URL and prints no control character; `codes` and `raw` without `--regex` are refused.

use std::process::{Command, Output};

use tempfile::TempDir;

/// An OSC 8 hyperlink: visible text `click NEEDLE`, URL `https://example.invalid/target-page`.
const HYPERLINK: &[u8] =
    b"see \x1b]8;;https://example.invalid/target-page\x1b\\click NEEDLE\x1b]8;;\x1b\\ end\n";

fn run_tldr(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .output()
        .expect("failed to execute tldr binary")
}

/// Fails on any control character in `stdout` other than the output's own newlines.
fn assert_no_control_character(stdout: &[u8]) {
    let text = String::from_utf8_lossy(stdout);
    for c in text.chars() {
        assert!(
            c == '\n' || !c.is_control(),
            "control {c:?} in output: {text:?}"
        );
    }
}

#[test]
fn codes_mode_finds_the_url_and_prints_no_control_character() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("link.log"), HYPERLINK).unwrap();
    let path = dir.path().to_str().unwrap();

    // a hit: the decoded control is the result, in json and in text
    let out = run_tldr(&[
        "search",
        "--regex",
        "target-page",
        "--ansi",
        "codes",
        "-f",
        "json",
        path,
    ]);
    let json = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(json.contains("\"total_results\": 1"), "{json}");
    assert!(
        json.contains("OSC 8;;https://example.invalid/target-page"),
        "{json}"
    );
    assert!(!json.contains("click NEEDLE"), "{json}");

    let out = run_tldr(&[
        "search",
        "--regex",
        "target-page",
        "--ansi",
        "codes",
        "-f",
        "text",
        path,
    ]);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("L1: OSC 8;;https://example.invalid/target-page"),
        "{text}"
    );
    assert_no_control_character(&out.stdout);

    // the visible link text is no codes hit: no result
    let out = run_tldr(&[
        "search", "--regex", "NEEDLE", "--ansi", "codes", "-f", "json", path,
    ]);
    let json = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(json.contains("\"total_results\": 0"), "{json}");
}

#[test]
fn codes_and_raw_without_regex_are_refused() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("link.log"), HYPERLINK).unwrap();
    let path = dir.path().to_str().unwrap();

    for mode in ["codes", "raw"] {
        let out = run_tldr(&["search", "target-page", "--ansi", mode, path]);
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            !out.status.success(),
            "--ansi {mode} without --regex must fail"
        );
        assert!(stderr.contains("--regex"), "{stderr:?}");
    }
}

#[test]
fn codes_mode_reports_every_control_on_a_line() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("link.log"), HYPERLINK).unwrap();
    let path = dir.path().to_str().unwrap();

    // the open and the close OSC 8 control share line 1: both are entries of the card
    let out = run_tldr(&[
        "search", "--regex", "OSC 8", "--ansi", "codes", "-f", "json", path,
    ]);
    let json = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(json.contains("\"match_count\": 2"), "{json}");
    assert!(json.contains("\"text\": \"OSC 8;;\""), "{json}");
}

#[test]
fn codes_mode_skips_a_scrollback_file_over_the_size_cap_with_a_warning() {
    let dir = TempDir::new().unwrap();
    // just over 8 MiB, every line with a color code: the codes size cap applies
    let line = "\x1b[31mred\x1b[0m line\n";
    let big = line.repeat(8 * 1024 * 1024 / line.len() + 1);
    std::fs::write(dir.path().join("big.log"), big).unwrap();
    let path = dir.path().to_str().unwrap();

    let out = run_tldr(&[
        "search", "--regex", "red", "--ansi", "codes", "-f", "json", path,
    ]);
    let json = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(json.contains("\"total_results\": 0"), "{json}");
    assert!(json.contains("Skipped "), "{json}");
    assert!(json.contains("big.log"), "{json}");
    assert!(
        json.contains("too large for --ansi codes (over 8 MiB)"),
        "{json}"
    );
}

#[test]
fn raw_mode_escapes_control_bytes_in_card_signature() {
    let dir = TempDir::new().unwrap();
    // an ESC byte inside a default argument: it is part of the function's signature card
    std::fs::write(
        dir.path().join("mod.py"),
        "def f(x=\"\x1b[31mred\x1b[0m\"):\n    return x\n",
    )
    .unwrap();
    let path = dir.path().to_str().unwrap();

    let out = run_tldr(&[
        "search", "--regex", "def f", "--ansi", "raw", "-f", "text", path,
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("def f"), "{stdout:?}");
    assert!(stdout.contains("\\u{1b}"), "{stdout:?}");
    assert_no_control_character(&out.stdout);
}
