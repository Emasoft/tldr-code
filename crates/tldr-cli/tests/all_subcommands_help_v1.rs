//! TRDD-0F951YC1: every subcommand (nested ones too) builds under clap's debug
//! assertions.
//!
//! clap checks an argument set when it builds a command, and only in a debug
//! build: `tldr fix check --help` panicked with "Short option names must be
//! unique ... -f is in use by both file and format" (the global `-f` is the
//! output format), while a release build skipped the check and left `-f`
//! ambiguous. This test walks the whole subcommand tree by following each
//! `Commands:` section of `--help`, so a new clash fails here, not for a user.
//! Run it with the test (debug) profile: that is where the assertions live.

use assert_cmd::Command;

fn help_of(path: &[String]) -> (bool, String, String) {
    let output = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env("NO_COLOR", "1")
        .args(path)
        .arg("--help")
        .output()
        .expect("run tldr");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The subcommand names in the `Commands:` section of a help text.
fn subcommands(help: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_section = false;
    for line in help.lines() {
        if line.starts_with("Commands:") {
            in_section = true;
            continue;
        }
        if in_section {
            if line.trim().is_empty() {
                break;
            }
            if let Some(name) = line.split_whitespace().next() {
                if name != "help" {
                    names.push(name.to_string());
                }
            }
        }
    }
    names
}

#[test]
fn every_subcommand_builds_and_prints_help() {
    let mut visited = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut stack: Vec<Vec<String>> = vec![Vec::new()];
    while let Some(path) = stack.pop() {
        let (ok, stdout, stderr) = help_of(&path);
        visited += 1;
        let shown = if path.is_empty() {
            "tldr".to_string()
        } else {
            format!("tldr {}", path.join(" "))
        };
        if !ok || stderr.contains("panicked") {
            failures.push(format!("{shown} --help: {}", stderr.trim()));
            continue;
        }
        for name in subcommands(&stdout) {
            let mut child = path.clone();
            child.push(name);
            stack.push(child);
        }
    }
    assert!(
        visited > 50,
        "the walk found only {visited} commands: the help format changed?"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `-f` is the global output format everywhere: no subcommand takes it for
/// something else (the `fix check` source file is `--file`).
#[test]
fn fix_check_takes_its_file_by_long_option_only() {
    let (ok, help, stderr) = help_of(&["fix".to_string(), "check".to_string()]);
    assert!(ok, "{stderr}");
    assert!(help.contains("--file <FILE>"), "{help}");
    assert!(!help.contains("-f, --file"), "{help}");
}
