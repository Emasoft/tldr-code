//! whatbreaks-importers-v1 (TRDD-E5HGBZN4) - `tldr whatbreaks <file>` must count
//! the files that import the target through a RELATIVE specifier.
//!
//! Pre-fix, `whatbreaks` queried importers with the root-relative dotted name
//! (`src.lib`) while a TypeScript file spells the import `./lib`, so a project
//! with a marker file (root = project folder) reported 0 importers.
//!
//! Contract pinned here, for a FILE target only:
//! - TypeScript / JavaScript: `./` and `../` specifiers resolve against the
//!   IMPORTING file's folder and must land on the target: exact path, an omitted
//!   extension, a `.js` specifier naming the `.ts` source, or a folder whose
//!   index file is the target.
//! - Python: `from .lib import x`, `from . import lib`, `from ..pkg import lib`
//!   resolve the same way; a same-named module in another folder never counts.
//! - Non-relative imports behave as before.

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

struct Project {
    _top: TempDir,
    root: PathBuf,
}

/// A project folder with a `package.json` (or `pyproject.toml`) marker.
fn project(marker: &str) -> Project {
    let top = tempfile::tempdir().expect("tempdir");
    let root = top.path().join("proj");
    write(root.join(marker), "{}\n");
    Project {
        root: {
            fs::create_dir_all(&root).expect("mkdir proj");
            root.canonicalize().expect("canonicalize")
        },
        _top: top,
    }
}

/// Run `tldr whatbreaks <target> <root> -f json`; return the importer file
/// paths relative to the project root, sorted.
fn importers_of(p: &Project, target: &str) -> Vec<String> {
    importers_at(p, &p.root, target)
}

/// Same, with the PATH argument spelled as `root_arg` (a symlink to the root).
fn importers_at(p: &Project, root_arg: &Path, target: &str) -> Vec<String> {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    let out = cmd
        .env_remove("TLDR_QUIET")
        .args([
            "whatbreaks",
            target,
            root_arg.to_str().expect("utf8"),
            "-f",
            "json",
        ])
        .output()
        .expect("run the tldr binary");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON");
    let list = json["sub_results"]["importers"]["data"]["importers"]
        .as_array()
        .expect("importers array");
    let count = json["summary"]["importer_count"].as_u64().expect("count");
    assert_eq!(count as usize, list.len(), "{json}");
    let mut files: Vec<String> = list
        .iter()
        .map(|i| {
            let f = Path::new(i["file"].as_str().expect("file field"));
            let f = f.canonicalize().unwrap_or_else(|_| f.to_path_buf());
            f.strip_prefix(&p.root)
                .expect("importer under the root")
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .collect();
    files.sort();
    files
}

const LIB_TS: &str = "export function betaFn(): number {\n  return 1;\n}\n";

#[test]
fn ts_same_folder_relative_import() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/app.ts"]);
}

#[test]
fn ts_nested_folder_relative_imports() {
    let p = project("package.json");
    write(p.root.join("src/util/deep.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./util/deep\";\nexport const x = betaFn();\n",
    );
    write(
        p.root.join("src/util/other.ts"),
        "import { betaFn } from \"./deep\";\nexport const y = betaFn();\n",
    );
    assert_eq!(
        importers_of(&p, "src/util/deep.ts"),
        vec!["src/app.ts", "src/util/other.ts"]
    );
}

#[test]
fn ts_parent_folder_specifier() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(
        p.root.join("src/util/x.ts"),
        "import { betaFn } from \"../lib\";\nexport const x = betaFn();\n",
    );
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/util/x.ts"]);
}

#[test]
fn ts_folder_index_file() {
    let p = project("package.json");
    write(p.root.join("src/lib/index.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
    assert_eq!(importers_of(&p, "src/lib/index.ts"), vec!["src/app.ts"]);
}

/// `import "."` names the folder: its index file, not a sibling `src.ts`.
#[test]
fn ts_dot_specifier_names_only_the_index_file() {
    let p = project("package.json");
    write(p.root.join("src/index.ts"), LIB_TS);
    write(p.root.join("src.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \".\";\nexport const x = betaFn();\n",
    );
    write(
        p.root.join("src/sub/b.ts"),
        "import { betaFn } from \"../\";\nexport const y = betaFn();\n",
    );
    assert_eq!(
        importers_of(&p, "src/index.ts"),
        vec!["src/app.ts", "src/sub/b.ts"]
    );
    assert!(importers_of(&p, "src.ts").is_empty());
}

#[test]
fn ts_js_specifier_names_the_ts_source() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./lib.js\";\nexport const x = betaFn();\n",
    );
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/app.ts"]);
}

#[test]
fn ts_same_named_file_in_another_folder_is_not_counted() {
    let p = project("package.json");
    write(p.root.join("a/lib.ts"), LIB_TS);
    write(p.root.join("b/lib.ts"), LIB_TS);
    write(
        p.root.join("a/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
    write(
        p.root.join("b/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const y = betaFn();\n",
    );
    assert_eq!(importers_of(&p, "a/lib.ts"), vec!["a/app.ts"]);
    assert_eq!(importers_of(&p, "b/lib.ts"), vec!["b/app.ts"]);
}

#[test]
fn ts_relative_import_of_another_file_is_not_counted() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(p.root.join("src/other.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./other\";\nexport const x = betaFn();\n",
    );
    assert!(importers_of(&p, "src/lib.ts").is_empty());
}

#[test]
fn python_relative_imports_resolve_to_the_target() {
    let p = project("pyproject.toml");
    write(p.root.join("pkg/__init__.py"), "");
    write(p.root.join("pkg/lib.py"), "def f():\n    return 1\n");
    write(p.root.join("pkg/a.py"), "from .lib import f\n");
    write(p.root.join("pkg/b.py"), "from . import lib\n");
    write(p.root.join("pkg/sub/__init__.py"), "");
    write(p.root.join("pkg/sub/c.py"), "from ..lib import f\n");
    write(p.root.join("pkg/sub/d.py"), "from .. import lib\n");
    write(p.root.join("app/x.py"), "from ..pkg import lib\n");
    // Same-named module elsewhere: its own relative imports are not ours.
    write(p.root.join("other/__init__.py"), "");
    write(p.root.join("other/lib.py"), "def g():\n    return 2\n");
    write(p.root.join("other/e.py"), "from .lib import g\n");
    write(p.root.join("other/f.py"), "from . import lib\n");
    assert_eq!(
        importers_of(&p, "pkg/lib.py"),
        vec![
            "app/x.py",
            "pkg/a.py",
            "pkg/b.py",
            "pkg/sub/c.py",
            "pkg/sub/d.py"
        ]
    );
    assert_eq!(
        importers_of(&p, "other/lib.py"),
        vec!["other/e.py", "other/f.py"]
    );
}

#[test]
fn python_non_relative_imports_are_unchanged() {
    let p = project("pyproject.toml");
    write(p.root.join("pkg/__init__.py"), "");
    write(p.root.join("pkg/lib.py"), "def f():\n    return 1\n");
    write(p.root.join("app/y.py"), "import pkg.lib\n");
    write(p.root.join("app/z.py"), "from pkg.lib import f\n");
    assert_eq!(importers_of(&p, "pkg/lib.py"), vec!["app/y.py", "app/z.py"]);
}

/// The project is reached through a symlinked folder, and the target is
/// spelled through the real folder (or the other way round): both spellings
/// name the same files, so the importer is still found.
#[cfg(unix)]
#[test]
fn ts_symlinked_root_and_target_spellings_agree() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
    let link = p.root.parent().expect("parent").join("link-to-proj");
    std::os::unix::fs::symlink(&p.root, &link).expect("symlink");

    // PATH through the symlink, target by its real absolute path.
    let real_target = p.root.join("src/lib.ts");
    assert_eq!(
        importers_at(&p, &link, real_target.to_str().expect("utf8")),
        vec!["src/app.ts"]
    );
    // PATH through the symlink, target relative to PATH.
    assert_eq!(importers_at(&p, &link, "src/lib.ts"), vec!["src/app.ts"]);
    // PATH real, target spelled through the symlink.
    let link_target = link.join("src/lib.ts");
    assert_eq!(
        importers_at(&p, &p.root, link_target.to_str().expect("utf8")),
        vec!["src/app.ts"]
    );
}

/// whatbreaks-root-v1 layout (target outside the cwd, no PATH, marker root):
/// the importer is found, importer_count 1 (moved here from
/// whatbreaks_root_v1.rs, whose `c_outside_target_with_marker_uses_marker_root`
/// asserts only the root and change-impact).
#[test]
fn outside_target_with_marker_finds_importer() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
    let elsewhere = p.root.parent().expect("parent").join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("mkdir elsewhere");
    let target = p.root.join("src/lib.ts");
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env_remove("TLDR_QUIET")
        .args(["whatbreaks", target.to_str().expect("utf8"), "-f", "json"])
        .current_dir(&elsewhere)
        .output()
        .expect("run the tldr binary");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON");
    assert_eq!(json["summary"]["importer_count"], 1, "{json}");
}

/// The cwd is BELOW the marker root and the target is spelled relative to the
/// cwd (`lib.ts`): the scan root is the marker folder, so the relative
/// spelling must still resolve to src/lib.ts, not to the same-named decoy
/// `lib.ts` at the root.
#[test]
fn relative_target_from_a_cwd_below_the_marker_root() {
    let p = project("package.json");
    write(p.root.join("src/lib.ts"), LIB_TS);
    write(p.root.join("lib.ts"), LIB_TS);
    write(
        p.root.join("src/app.ts"),
        "import { betaFn } from \"./lib\";\nexport const x = betaFn();\n",
    );
    write(
        p.root.join("decoy-app.ts"),
        "import { betaFn } from \"./lib\";\nexport const y = betaFn();\n",
    );
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env_remove("TLDR_QUIET")
        .args(["whatbreaks", "lib.ts", "-f", "json"])
        .current_dir(p.root.join("src"))
        .output()
        .expect("run the tldr binary");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON");
    let files: Vec<&str> = json["sub_results"]["importers"]["data"]["importers"]
        .as_array()
        .expect("importers array")
        .iter()
        .map(|i| i["file"].as_str().expect("file"))
        .collect();
    assert_eq!(files.len(), 1, "{json}");
    assert!(files[0].ends_with("src/app.ts"), "{json}");
}
