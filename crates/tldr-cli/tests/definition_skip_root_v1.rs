//! definition-skip-root-v1: the project walk of `definition --project` skips
//! well-known non-source folders (`build`, `dist`, `target`, ...) only BELOW
//! the root the user passed. Before this, a root whose own folder name was in
//! the skip list was pruned too, so every symbol came back "not found".

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Rust takes the generic project walk (Python follows imports instead).
fn write_pair(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("a.rs"), "pub fn target_fn() {}\n").unwrap();
    fs::write(dir.join("b.rs"), "fn main() { target_fn(); }\n").unwrap();
}

fn run_definition(file: &Path, project: &Path) -> Output {
    tldr_cmd()
        .args([
            "definition",
            "--symbol",
            "target_fn",
            "--file",
            file.to_str().unwrap(),
            "--project",
            project.to_str().unwrap(),
            "-f",
            "json",
        ])
        .output()
        .expect("tldr ran")
}

#[test]
fn test_root_named_like_a_skipped_dir_is_walked() {
    for name in ["build", "dist", "target", "node_modules", ".git"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join(name);
        write_pair(&root);
        let out = run_definition(&root.join("b.rs"), &root);
        assert!(
            out.status.success(),
            "root named {name}: stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
        let file = json["definition"]["file"]
            .as_str()
            .expect("definition.file");
        assert!(file.ends_with("a.rs"), "root named {name}: got {file}");
    }
}

#[test]
fn test_skipped_dir_below_a_normal_root_is_still_skipped() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("b.rs"), "fn main() { target_fn(); }\n").unwrap();
    fs::create_dir_all(root.join("build")).unwrap();
    fs::write(root.join("build").join("a.rs"), "pub fn target_fn() {}\n").unwrap();
    let out = run_definition(&root.join("b.rs"), &root);
    assert_eq!(
        out.status.code(),
        Some(20),
        "a build/ subfolder must stay skipped: stdout={}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("not found"));
}
