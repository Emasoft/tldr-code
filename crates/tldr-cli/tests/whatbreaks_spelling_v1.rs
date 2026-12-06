//! whatbreaks-spelling-v1 (TRDD-6Y60EWI2) - `tldr whatbreaks <file> <PATH>`
//! must analyse the same root, target and importers however the file is
//! spelled: from the current folder, from PATH, absolute, or through `./` and
//! `..`.
//!
//! Pre-fix, a target spelled from the current folder (`fx/b.ts fx`) was joined
//! onto PATH (`fx/fx/b.ts`), which does not exist, so the project marker above
//! PATH was not looked up: the scan stopped at PATH and missed every importer
//! outside it, while `b.ts fx` (spelled from PATH) scanned the marker root.
//! Rule: with an explicit PATH, a relative file target is the one under the
//! current folder if that file exists, else the one under PATH. When both
//! exist and are different files the current folder wins and one stderr
//! `note:` says so.
//!
//! Every test sets `current_dir`: the suite never relies on the ambient cwd.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn write(p: impl AsRef<Path>, body: &str) {
    let p = p.as_ref();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir -p");
    }
    fs::write(p, body).expect("write fixture");
}

struct Proj {
    _top: TempDir,
    /// Canonical `<top>/proj`; the current folder of every run.
    proj: PathBuf,
}

/// `<proj>/fx/{b,a}.ts` + `fx/sub/s.ts` import `b`; `<proj>/other/o.ts`
/// (outside `fx`) imports it as `../fx/b`. `marker` adds `<proj>/package.json`.
fn proj(marker: bool) -> Proj {
    let top = tempfile::tempdir().expect("tempdir");
    let proj = top.path().join("proj");
    write(proj.join("fx/b.ts"), "export const b = 1;\n");
    write(
        proj.join("fx/a.ts"),
        "import { b } from \"./b\";\nexport const a = b;\n",
    );
    write(
        proj.join("fx/sub/s.ts"),
        "import { b } from \"../b\";\nexport const s = b;\n",
    );
    write(
        proj.join("other/o.ts"),
        "import { b } from \"../fx/b\";\nexport const o = b;\n",
    );
    if marker {
        write(proj.join("package.json"), "{}\n");
    }
    Proj {
        proj: proj.canonicalize().expect("canonicalize"),
        _top: top,
    }
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str], cwd: &Path, envs: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    cmd.env_remove("TLDR_QUIET").args(args).current_dir(cwd);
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

/// What the analysis saw, in spelling-independent form.
#[derive(Debug, PartialEq)]
struct Seen {
    /// Canonical scanned root.
    root: PathBuf,
    /// Importer files relative to the canonical root, sorted.
    importers: Vec<String>,
    /// change-impact's changed files (root-relative as reported).
    changed: Vec<String>,
}

fn seen(target: &str, path: &str, cwd: &Path) -> Seen {
    let r = run(&["whatbreaks", target, path, "-f", "json"], cwd, &[]);
    assert_eq!(r.code, Some(0), "{target} {path}: stderr={}", r.stderr);
    assert!(
        !r.stderr.contains("Warning") && !r.stderr.contains("Path traversal"),
        "{target} {path}: stderr={}",
        r.stderr
    );
    let json: Value = serde_json::from_str(&r.stdout).expect("stdout is JSON");
    let root = Path::new(json["path"].as_str().expect("path field"));
    let root_abs = if root.is_absolute() {
        root.to_path_buf()
    } else {
        cwd.join(root)
    };
    let root = root_abs.canonicalize().expect("reported root exists");
    let list = json["sub_results"]["importers"]["data"]["importers"]
        .as_array()
        .expect("importers array");
    let mut importers: Vec<String> = list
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
                .strip_prefix(&root)
                .expect("importer under the root")
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .collect();
    importers.sort();
    let changed = json["sub_results"]["change-impact"]["data"]["changed_files"]
        .as_array()
        .expect("changed_files array")
        .iter()
        .map(|c| c.as_str().expect("changed file").to_string())
        .collect();
    Seen {
        root,
        importers,
        changed,
    }
}

/// Every spelling of `<proj>/fx/b.ts` with PATH `<proj>/fx`, run from `<proj>`.
fn spellings(p: &Proj) -> Vec<(String, String)> {
    let abs = p.proj.to_str().expect("utf8").to_string();
    vec![
        ("fx/b.ts".into(), "fx".into()),
        ("b.ts".into(), "fx".into()),
        (format!("{abs}/fx/b.ts"), "fx".into()),
        ("./fx/b.ts".into(), "./fx".into()),
        ("fx/../fx/b.ts".into(), "fx".into()),
        ("fx/b.ts".into(), format!("{abs}/fx")),
        ("b.ts".into(), format!("{abs}/fx")),
        ("../proj/fx/b.ts".into(), "fx".into()),
        ("fx/b.ts".into(), "fx/../fx".into()),
    ]
}

#[test]
fn marker_above_path_every_spelling_gives_the_same_answer() {
    let p = proj(true);
    let all = spellings(&p);
    let reference = seen(&all[0].0, &all[0].1, &p.proj);
    // The marker above PATH still sets the root (owner's decision), so the
    // importer outside PATH is found.
    assert_eq!(reference.root, p.proj);
    assert_eq!(
        reference.importers,
        vec!["fx/a.ts", "fx/sub/s.ts", "other/o.ts"]
    );
    for (target, path) in &all {
        assert_eq!(
            seen(target, path, &p.proj),
            reference,
            "spelling `{target}` with PATH `{path}`"
        );
    }
}

#[test]
fn no_marker_every_spelling_scans_path_and_gives_the_same_answer() {
    let p = proj(false);
    let all = spellings(&p);
    let reference = seen(&all[0].0, &all[0].1, &p.proj);
    assert_eq!(reference.root, p.proj.join("fx"));
    assert_eq!(reference.importers, vec!["a.ts", "sub/s.ts"]);
    assert_eq!(reference.changed, vec!["b.ts"]);
    for (target, path) in &all {
        assert_eq!(
            seen(target, path, &p.proj),
            reference,
            "spelling `{target}` with PATH `{path}`"
        );
    }
}

#[test]
fn file_outside_path_is_still_exit_2_for_every_spelling() {
    let p = proj(true);
    let sub = p.proj.join("fx/sub");
    let sub = sub.to_str().expect("utf8");
    for target in ["fx/b.ts", "../b.ts"] {
        let cwd = if target == "fx/b.ts" {
            p.proj.clone()
        } else {
            p.proj.join("fx/sub")
        };
        let r = run(&["whatbreaks", target, sub, "-f", "json"], &cwd, &[]);
        assert_eq!(r.code, Some(2), "{target}: stderr={}", r.stderr);
        assert!(r.stdout.is_empty(), "{target}: stdout={:?}", r.stdout);
        assert!(r.stderr.contains("outside PATH"), "{}", r.stderr);
    }
}

#[test]
fn parent_path_from_inside_the_folder_every_spelling_gives_the_same_answer() {
    // cwd = `<proj>/fx`, PATH = `..` (the folder above the cwd).
    for marker in [true, false] {
        let p = proj(marker);
        let cwd = p.proj.join("fx");
        let abs = p.proj.to_str().expect("utf8").to_string();
        let targets = [
            "b.ts".to_string(),
            "./b.ts".to_string(),
            "../fx/b.ts".to_string(),
            format!("{abs}/fx/b.ts"),
        ];
        let reference = seen(&targets[0], "..", &cwd);
        assert_eq!(reference.root, p.proj, "marker={marker}");
        assert_eq!(
            reference.importers,
            vec!["fx/a.ts", "fx/sub/s.ts", "other/o.ts"],
            "marker={marker}"
        );
        for target in &targets {
            for path in ["..", "../fx/..", abs.as_str()] {
                assert_eq!(
                    seen(target, path, &cwd),
                    reference,
                    "marker={marker} `{target}` with PATH `{path}`"
                );
            }
        }
    }
}

/// `<proj>/b.ts` and `<proj>/fx/b.ts` both exist: from `<proj>`, `b.ts fx`
/// names two different files.
fn two_files() -> Proj {
    let p = proj(false);
    write(p.proj.join("b.ts"), "export const other = 2;\n");
    p
}

#[test]
fn both_exist_current_folder_wins_and_one_note_says_so() {
    let p = two_files();
    // From `<proj>/fx`, PATH `..` contains both `./b.ts` and `../b.ts`.
    let cwd = p.proj.join("fx");
    let r = run(&["whatbreaks", "b.ts", "..", "-f", "text"], &cwd, &[]);
    assert_eq!(r.code, Some(0), "stderr={}", r.stderr);
    let notes: Vec<&str> = r
        .stderr
        .lines()
        .filter(|l| l.starts_with("note:"))
        .collect();
    assert_eq!(notes.len(), 1, "stderr={}", r.stderr);
    assert!(notes[0].contains("current directory"), "note={}", notes[0]);
    // The current folder's file (fx/b.ts) was analysed, not the root-level
    // b.ts: its three importers (fx/a.ts, fx/sub/s.ts, other/o.ts) are counted.
    assert!(
        r.stdout.contains("proj/fx/b.ts (file)"),
        "stdout={}",
        r.stdout
    );
    assert!(r.stdout.contains("3 files"), "stdout={}", r.stdout);
}

#[test]
fn both_exist_current_folder_file_outside_path_is_exit_2_with_the_note() {
    let p = two_files();
    // `<proj>/b.ts` (cwd) wins over `<proj>/fx/b.ts` (PATH), and it lies
    // outside PATH `fx`.
    let r = run(&["whatbreaks", "b.ts", "fx", "-f", "text"], &p.proj, &[]);
    assert_eq!(r.code, Some(2), "stderr={}", r.stderr);
    assert!(r.stdout.is_empty(), "stdout={:?}", r.stdout);
    assert_eq!(
        r.stderr.lines().filter(|l| l.starts_with("note:")).count(),
        1,
        "stderr={}",
        r.stderr
    );
    assert!(r.stderr.contains("outside PATH"), "stderr={}", r.stderr);
}

#[test]
fn note_is_silent_under_quiet_and_for_the_same_file() {
    let p = two_files();
    let cwd = p.proj.join("fx");
    let quiet = run(
        &["whatbreaks", "b.ts", "..", "-f", "text", "--quiet"],
        &cwd,
        &[],
    );
    assert_eq!(quiet.code, Some(0), "stderr={}", quiet.stderr);
    assert!(!quiet.stderr.contains("note:"), "{}", quiet.stderr);
    let env = run(
        &["whatbreaks", "b.ts", "..", "-f", "text"],
        &cwd,
        &[("TLDR_QUIET", "1")],
    );
    assert!(!env.stderr.contains("note:"), "{}", env.stderr);
    // PATH `.` and PATH naming the same folder: one file, no ambiguity.
    for path in [".", cwd.to_str().expect("utf8")] {
        let same = run(&["whatbreaks", "b.ts", path, "-f", "text"], &cwd, &[]);
        assert_eq!(same.code, Some(0), "{path}: stderr={}", same.stderr);
        assert!(!same.stderr.contains("note:"), "{path}: {}", same.stderr);
    }
}
