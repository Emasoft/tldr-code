//! diff-directories-v1 — regression tests for TRDD-ETIAOVBO (left over from
//! issue #32). A directory diff at `-g class`, `file`, `module` and `architecture`
//! reported `identical: true` when the folders differed only in files that the
//! level does not read (Markdown, JSON, YAML, unknown extensions, added or removed
//! non-source files; at `architecture` level also source files). `identical` must
//! be true only when both folders hold the same files with equal bytes (or, with
//! `--semantic-only`, no change the flag counts).

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const LEVELS: [&str; 4] = ["class", "file", "module", "architecture"];

const PY_A: &str = "X = 1\n\n\ndef f():\n    return 1\n";
const PY_WS: &str = "X = 1\n\n\ndef f():\n    return 1\n\n\n";
const PY_BODY: &str = "X = 1\n\n\ndef f():\n    return 2\n";

fn tldr() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

fn write(dir: &Path, name: &str, content: &[u8]) {
    let p = dir.join(name);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(&p, content).expect("write fixture");
}

/// Two folders `a` and `b`, each with the shared base files plus its own files.
fn two_dirs(
    shared: &[(&str, &str)],
    a_only: &[(&str, &str)],
    b_only: &[(&str, &str)],
) -> (TempDir, String, String) {
    let d = TempDir::new().expect("tempdir");
    for (n, c) in shared.iter().chain(a_only.iter()) {
        write(d.path(), &format!("a/{n}"), c.as_bytes());
    }
    for (n, c) in shared.iter().chain(b_only.iter()) {
        write(d.path(), &format!("b/{n}"), c.as_bytes());
    }
    let a = d.path().join("a").display().to_string();
    let b = d.path().join("b").display().to_string();
    (d, a, b)
}

fn diff_json(a: &str, b: &str, g: &str, semantic_only: bool) -> Value {
    let mut cmd = tldr();
    cmd.args(["diff", a, b, "-g", g]);
    if semantic_only {
        cmd.arg("--semantic-only");
    }
    let out = cmd
        .args(["--format", "json", "-q"])
        .output()
        .expect("spawn tldr diff");
    assert_eq!(
        out.status.code(),
        Some(0),
        "diff -g {g}: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        Value::String(format!(
            "bad JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        ))
    });
    assert!(v.is_object(), "diff -g {g}: not a JSON object: {v}");
    v
}

/// The relative paths a report lists, from the field its level uses.
fn listed(v: &Value, g: &str) -> Vec<String> {
    let (field, key) = match g {
        "file" => ("file_changes", "relative_path"),
        "module" => ("module_changes", "module_path"),
        _ => ("changes", "name"),
    };
    v[field]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c[key].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn assert_differs_listing(v: &Value, g: &str, rel: &str, ctx: &str) {
    assert_eq!(v["identical"], Value::Bool(false), "{ctx} -g {g}: {v}");
    assert!(
        listed(v, g).iter().any(|n| n == rel),
        "{ctx} -g {g}: {rel} not listed: {v}"
    );
    assert_eq!(v["fallback_granularity"], "files", "{ctx} -g {g}: {v}");
}

const BASE: &[(&str, &str)] = &[("pkg/m.py", PY_A), ("top.py", PY_A)];

#[test]
fn differing_markdown_only_is_not_identical() {
    let (_d, a, b) = two_dirs(
        BASE,
        &[("docs/README.md", "# A\n\nAlpha.\n")],
        &[("docs/README.md", "# A\n\nBeta.\n")],
    );
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_differs_listing(&v, g, "docs/README.md", "md");
    }
}

#[test]
fn differing_json_only_is_not_identical() {
    let (_d, a, b) = two_dirs(
        BASE,
        &[("cfg.json", "{\"k\": 1}\n")],
        &[("cfg.json", "{\"k\": 2}\n")],
    );
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_differs_listing(&v, g, "cfg.json", "json");
    }
}

#[test]
fn added_and_removed_non_source_files_are_not_identical() {
    let (_d, a, b) = two_dirs(BASE, &[], &[("notes/new.txt", "hello\n")]);
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_differs_listing(&v, g, "notes/new.txt", "added");
    }
    // The same pair reversed: the file is now removed.
    for g in LEVELS {
        let v = diff_json(&b, &a, g, false);
        assert_differs_listing(&v, g, "notes/new.txt", "removed");
    }
}

#[test]
fn unknown_extension_and_extensionless_files_are_compared() {
    let (_d, a, b) = two_dirs(
        BASE,
        &[("data.xyz", "one\n"), ("Makefile", "all:\n\techo 1\n")],
        &[("data.xyz", "two\n"), ("Makefile", "all:\n\techo 1\n")],
    );
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_differs_listing(&v, g, "data.xyz", "unknown ext");
        assert!(
            !listed(&v, g).iter().any(|n| n == "Makefile"),
            "equal Makefile listed -g {g}: {v}"
        );
    }
    let (_d, a, b) = two_dirs(
        BASE,
        &[("Makefile", "all:\n\techo 1\n")],
        &[("Makefile", "all:\n\techo 2\n")],
    );
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_differs_listing(&v, g, "Makefile", "no ext");
    }
}

#[test]
fn truly_identical_folders_stay_identical() {
    let shared: Vec<(&str, &str)> = BASE
        .iter()
        .copied()
        .chain([
            ("docs/README.md", "# A\n"),
            ("cfg.json", "{}\n"),
            ("data.xyz", "x\n"),
            ("Makefile", "all:\n"),
        ])
        .collect();
    let (_d, a, b) = two_dirs(&shared, &[], &[]);
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_eq!(v["identical"], Value::Bool(true), "-g {g}: {v}");
        assert!(v.get("fallback_granularity").is_none(), "-g {g}: {v}");
        assert!(listed(&v, g).is_empty(), "-g {g}: {v}");
    }
}

#[test]
fn version_control_and_tool_data_is_not_compared() {
    let (_d, a, b) = two_dirs(
        BASE,
        &[
            (".git/index", "one"),
            (".git/hooks/h.py", PY_A),
            ("sub/.git", "gitdir: x\n"),
            (".tldr/cache/c.json", "1"),
        ],
        &[
            (".git/index", "two"),
            (".git/hooks/h.py", PY_BODY),
            ("sub/.git", "gitdir: y\n"),
            ("pkg/__pycache__/m.pyc", "x"),
        ],
    );
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_eq!(v["identical"], Value::Bool(true), "-g {g}: {v}");
    }
}

#[test]
fn same_size_differences_and_large_files_are_found() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "a/s.dat", b"aaaa");
    write(d.path(), "b/s.dat", b"aaab");
    // 200 KB, one byte differs in the last chunk, same size.
    let mut big_a = vec![b'x'; 200_000];
    let mut big_b = big_a.clone();
    big_a[199_999] = b'p';
    big_b[199_999] = b'q';
    write(d.path(), "a/big.bin", &big_a);
    write(d.path(), "b/big.bin", &big_b);
    // Equal large file, different sizes elsewhere.
    write(d.path(), "a/eq.bin", &big_a);
    write(d.path(), "b/eq.bin", &big_a);
    write(d.path(), "a/len.bin", b"12");
    write(d.path(), "b/len.bin", b"123");
    let a = d.path().join("a").display().to_string();
    let b = d.path().join("b").display().to_string();
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        for rel in ["s.dat", "big.bin", "len.bin"] {
            assert_differs_listing(&v, g, rel, "bytes");
        }
        assert!(
            !listed(&v, g).iter().any(|n| n == "eq.bin"),
            "equal file listed -g {g}: {v}"
        );
    }
}

#[test]
fn semantic_only_keeps_source_formatting_hidden_but_counts_other_files() {
    // Whitespace-only .py change plus an equal .md: identical under the flag.
    let (_d, a, b) = two_dirs(
        &[("m.md", "# same\n")],
        &[("m.py", PY_A)],
        &[("m.py", PY_WS)],
    );
    for g in LEVELS {
        let v = diff_json(&a, &b, g, true);
        assert_eq!(v["identical"], Value::Bool(true), "ws .py -g {g}: {v}");
        let v = diff_json(&a, &b, g, false);
        assert_eq!(
            v["identical"],
            Value::Bool(false),
            "ws .py no flag -g {g}: {v}"
        );
    }
    // A differing .md still counts under the flag.
    let (_d, a, b) = two_dirs(&[], &[("m.md", "one\n")], &[("m.md", "two\n")]);
    for g in LEVELS {
        let v = diff_json(&a, &b, g, true);
        assert_differs_listing(&v, g, "m.md", "semantic-only md");
    }
}

#[test]
fn architecture_level_sees_a_changed_source_body() {
    let (_d, a, b) = two_dirs(
        &[("svc/other.py", PY_A)],
        &[("svc/m.py", PY_A)],
        &[("svc/m.py", PY_BODY)],
    );
    let v = diff_json(&a, &b, "architecture", false);
    assert_differs_listing(&v, "architecture", "svc/m.py", "arch py body");
    let v = diff_json(&a, &b, "architecture", true);
    assert_differs_listing(&v, "architecture", "svc/m.py", "arch py body semantic-only");
}

#[cfg(unix)]
#[test]
fn symlinked_folders_are_not_followed() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "x/f.md", b"one\n");
    write(d.path(), "y/f.md", b"two\n");
    write(d.path(), "a/keep.md", b"same\n");
    write(d.path(), "b/keep.md", b"same\n");
    std::os::unix::fs::symlink(d.path().join("x"), d.path().join("a/link")).expect("link a");
    std::os::unix::fs::symlink(d.path().join("y"), d.path().join("b/link")).expect("link b");
    let a = d.path().join("a").display().to_string();
    let b = d.path().join("b").display().to_string();
    for g in LEVELS {
        let v = diff_json(&a, &b, g, false);
        assert_eq!(
            v["identical"],
            Value::Bool(true),
            "symlinked dir -g {g}: {v}"
        );
    }
}
