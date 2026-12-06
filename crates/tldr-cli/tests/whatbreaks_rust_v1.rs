//! whatbreaks-rust-v1 (TRDD-PVG9CZPB) - `tldr whatbreaks <file.rs>` must count
//! the Rust files that import the target module.
//!
//! Pre-fix, importers of a Rust file were matched by a root-relative dotted
//! name (`src.cache`) against the module of each `use` (`crate::cache`), so a
//! file with `use crate::cache::L1Cache` was never found (exit 0, 0 importers).
//!
//! Contract pinned here, for a Rust FILE target (module = file by layout: `x.rs`
//! or `x/mod.rs`, children of `x.rs` in `x/`):
//! - `use crate::..`, `use self::..`, `use super::..` (also `super::super`),
//!   grouped uses, globs, `as` renames, `pub use` / `pub(crate) use`: counted
//!   when the path walks to the target module (the deepest module file the
//!   path names; items after it do not matter).
//! - `use crate::` names the IMPORTER'S crate (nearest Cargo.toml): a module of
//!   the same name in another crate never counts.
//! - `mod x;` counts the DECLARING file as an importer; an inline `mod x {..}`
//!   does not.
//! - a binary next to a library: `use <lib_name>::x` counts, and a
//!   `src/bin/*.rs` crate root has its own `crate::`.
//! - inline `crate::a::b()` paths (expressions and types) count; comments,
//!   strings and macro arguments do not.
//!
//! Every test runs from the project folder with PATH = the project folder.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct Proj {
    _top: TempDir,
    root: PathBuf,
}

fn write(p: impl AsRef<Path>, body: &str) {
    let p = p.as_ref();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir -p");
    }
    fs::write(p, body).expect("write fixture");
}

fn manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
}

/// `<top>/proj` with the given files (root-relative); no Cargo.toml unless
/// listed.
fn proj(files: &[(&str, &str)]) -> Proj {
    let top = tempfile::tempdir().expect("tempdir");
    let root = top.path().join("proj");
    fs::create_dir_all(&root).expect("mkdir proj");
    for (name, body) in files {
        write(root.join(name), body);
    }
    Proj {
        root: root.canonicalize().expect("canonicalize"),
        _top: top,
    }
}

struct Seen {
    files: Vec<String>,
    json: Value,
}

/// `whatbreaks <target> <path>` run from the project folder: importer files
/// relative to the project folder, sorted.
fn seen(p: &Proj, target: &str, path: &str) -> Seen {
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env_remove("TLDR_QUIET")
        .current_dir(&p.root)
        .args(["whatbreaks", target, path, "-f", "json"])
        .output()
        .expect("run the tldr binary");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{target}: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON");
    let list = json["sub_results"]["importers"]["data"]["importers"]
        .as_array()
        .expect("importers array");
    let mut files: Vec<String> = list
        .iter()
        .map(|i| {
            let f = Path::new(i["file"].as_str().expect("file field"));
            let f = if f.is_absolute() {
                f.to_path_buf()
            } else {
                p.root.join(f)
            };
            f.canonicalize()
                .expect("importer exists")
                .strip_prefix(&p.root)
                .expect("importer under the project folder")
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .collect();
    files.sort();
    Seen { files, json }
}

fn importers_of(p: &Proj, target: &str) -> Vec<String> {
    seen(p, target, ".").files
}

const CACHE: &str = "pub struct L1Cache;\npub fn make() {}\n";

/// A crate whose lib declares `cache` and `other` (and `other::cache`, a
/// DIFFERENT module of the same name), plus the extra files.
fn crate_with(extra: &[(&str, &str)]) -> Proj {
    let mut files: Vec<(&str, &str)> = vec![
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "pub mod cache;\npub mod other;\n"),
        ("src/cache.rs", CACHE),
        ("src/other.rs", "pub mod cache;\npub fn x() {}\n"),
        ("src/other/cache.rs", CACHE),
    ];
    files.extend_from_slice(extra);
    proj(&files)
}

// ------------------------------------------------------------- the repro

#[test]
fn use_crate_path_is_an_importer_with_its_line() {
    let p = crate_with(&[(
        "src/tools/mod.rs",
        "// tools\nuse crate::cache::L1Cache;\npub fn run(_: L1Cache) {}\n",
    )]);
    let s = seen(&p, "src/cache.rs", ".");
    assert_eq!(s.files, vec!["src/lib.rs", "src/tools/mod.rs"]);
    let rows = s.json["sub_results"]["importers"]["data"]["importers"]
        .as_array()
        .expect("importers");
    let tools = rows
        .iter()
        .find(|r| {
            r["file"]
                .as_str()
                .is_some_and(|f| f.ends_with("tools/mod.rs"))
        })
        .expect("tools row");
    assert_eq!(tools["line"], 2, "{tools}");
    assert_eq!(tools["import_statement"], "use crate::cache::L1Cache;");
}

#[test]
fn use_forms_groups_globs_renames_and_visibility() {
    let p = crate_with(&[
        ("src/a.rs", "use crate::cache::L1Cache;\n"),
        ("src/b.rs", "use crate::cache::{self, L1Cache};\n"),
        ("src/c.rs", "use crate::{cache, other};\n"),
        ("src/d.rs", "use crate::cache::*;\n"),
        ("src/e.rs", "pub use crate::cache::L1Cache as C;\n"),
        ("src/f.rs", "pub(crate) use crate::cache::make;\n"),
        (
            "src/g.rs",
            "use crate::{other::{x, y}, cache::{make, L1Cache}};\n",
        ),
        ("src/h.rs", "use crate::cache as c;\n"),
        ("src/i.rs", "use ::demo::cache::make;\n"),
    ]);
    assert_eq!(
        importers_of(&p, "src/cache.rs"),
        vec![
            "src/a.rs",
            "src/b.rs",
            "src/c.rs",
            "src/d.rs",
            "src/e.rs",
            "src/f.rs",
            "src/g.rs",
            "src/h.rs",
            "src/i.rs",
            "src/lib.rs"
        ]
    );
}

#[test]
fn look_alike_paths_are_not_importers() {
    let p = crate_with(&[
        ("src/n1.rs", "use crate::other::cache::L1Cache;\n"),
        ("src/n2.rs", "use std::cache::X;\n"),
        ("src/n3.rs", "use crate::cachex::X;\n"),
        (
            "src/n4.rs",
            "use crate::other::x;\nuse crate::other::{x, y};\n",
        ),
        (
            "src/n5.rs",
            "// use crate::cache::L1Cache;\nfn f() { let _ = \"crate::cache::make\"; }\n",
        ),
        ("src/n6.rs", "mod cache { pub fn f() {} }\n"),
    ]);
    assert_eq!(importers_of(&p, "src/cache.rs"), vec!["src/lib.rs"]);
    // The nested same-named module is its own target.
    assert_eq!(
        importers_of(&p, "src/other/cache.rs"),
        vec!["src/n1.rs", "src/other.rs"]
    );
}

// ------------------------------------------------------------ super / self

#[test]
fn super_and_self_paths_resolve_from_the_importers_module() {
    let p = crate_with(&[
        (
            "src/tools/mod.rs",
            "pub mod sub;\nuse super::cache;\nuse self::inner::Z;\npub mod inner;\n",
        ),
        ("src/tools/inner.rs", "pub struct Z;\n"),
        (
            "src/tools/sub.rs",
            "use super::super::cache::make;\nuse super::inner::Z;\n",
        ),
        ("src/a.rs", "pub mod b;\nuse self::b::W;\n"),
        ("src/a/b.rs", "pub struct W;\n"),
        ("src/tools/deep.rs", "use super::sub::Q;\n"),
    ]);
    // cache.rs: lib.rs (mod), tools/mod.rs (super::cache), tools/sub.rs
    // (super::super::cache)
    assert_eq!(
        importers_of(&p, "src/cache.rs"),
        vec!["src/lib.rs", "src/tools/mod.rs", "src/tools/sub.rs"]
    );
    // self:: from a mod.rs file and from a non-mod-rs file (a.rs -> a/b.rs)
    assert_eq!(
        importers_of(&p, "src/tools/inner.rs"),
        vec!["src/tools/mod.rs", "src/tools/sub.rs"]
    );
    assert_eq!(importers_of(&p, "src/a/b.rs"), vec!["src/a.rs"]);
}

#[test]
fn use_super_star_in_an_inline_test_module_names_the_file_itself() {
    let p = crate_with(&[(
        "src/t.rs",
        "pub fn f() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    use super::super::cache::make;\n}\n",
    )]);
    // `super::*` is t.rs itself; `super::super::cache` is crate::cache.
    assert_eq!(importers_of(&p, "src/t.rs"), Vec::<String>::new());
    assert_eq!(
        importers_of(&p, "src/cache.rs"),
        vec!["src/lib.rs", "src/t.rs"]
    );
}

// ----------------------------------------------------------- mod declaration

#[test]
fn mod_declaration_counts_the_declaring_file() {
    let p = proj(&[
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        (
            "src/lib.rs",
            "mod cache;\nmod tools;\nmod missing;\nmod inline { pub fn f() {} }\n",
        ),
        ("src/cache.rs", CACHE),
        ("src/tools/mod.rs", "pub mod sub;\n"),
        ("src/tools/sub.rs", "pub fn f() {}\n"),
        ("src/a.rs", "mod b;\n"),
        ("src/a/b.rs", "pub fn g() {}\n"),
        ("src/z.rs", "mod cache { pub fn f() {} }\n"),
    ]);
    // `x.rs`
    assert_eq!(importers_of(&p, "src/cache.rs"), vec!["src/lib.rs"]);
    // `x/mod.rs`
    assert_eq!(importers_of(&p, "src/tools/mod.rs"), vec!["src/lib.rs"]);
    // child of a mod.rs file, child of a non-mod-rs file
    assert_eq!(
        importers_of(&p, "src/tools/sub.rs"),
        vec!["src/tools/mod.rs"]
    );
    assert_eq!(importers_of(&p, "src/a/b.rs"), vec!["src/a.rs"]);
}

// -------------------------------------------------- binary next to library

#[test]
fn binary_crate_next_to_a_library_crate() {
    let p = proj(&[
        (
            "Cargo.toml",
            "[package]\nname = \"my-app\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "pub mod cache;\n"),
        ("src/cache.rs", CACHE),
        ("src/main.rs", "use my_app::cache::L1Cache;\nfn main() {}\n"),
        (
            "src/bin/tool.rs",
            "use my_app::cache::make;\nfn main() {}\n",
        ),
        // The crate root of src/bin/own.rs is own.rs: its `crate::cache` is
        // src/bin/cache.rs, not the library's.
        ("src/bin/own.rs", "use crate::cache::make;\nfn main() {}\n"),
        (
            "src/bin/multi/main.rs",
            "use my_app::cache::make;\nfn main() {}\n",
        ),
    ]);
    assert_eq!(
        importers_of(&p, "src/cache.rs"),
        vec![
            "src/bin/multi/main.rs",
            "src/bin/tool.rs",
            "src/lib.rs",
            "src/main.rs"
        ]
    );
}

#[test]
fn binary_with_its_own_module_tree_declares_the_module_itself() {
    let p = proj(&[
        ("Cargo.toml", &manifest("tool")),
        (
            "src/main.rs",
            "mod cache;\nuse crate::cache::make;\nfn main() { make(); }\n",
        ),
        ("src/cache.rs", CACHE),
    ]);
    assert_eq!(importers_of(&p, "src/cache.rs"), vec!["src/main.rs"]);
}

// ------------------------------------------------------------ inline paths

#[test]
fn inline_crate_paths_without_use_count() {
    let p = crate_with(&[
        ("src/call.rs", "pub fn f() { let _ = crate::cache::make(); }\n"),
        ("src/ty.rs", "pub struct S { c: crate::cache::L1Cache }\n"),
        ("src/rel.rs", "pub fn g() { super::cache::make(); self::x(); }\nfn x() {}\n"),
        ("src/no.rs", "// crate::cache::make()\npub fn h() { println!(\"crate::cache::make\"); crate::other::x(); }\n"),
    ]);
    assert_eq!(
        importers_of(&p, "src/cache.rs"),
        vec!["src/call.rs", "src/lib.rs", "src/rel.rs", "src/ty.rs"]
    );
}

#[test]
fn inline_paths_with_generics_count() {
    let p = crate_with(&[
        (
            "src/fish.rs",
            "pub fn f() { crate::cache::L1Cache::<u8>::new(); }\n",
        ),
        (
            "src/arg.rs",
            "pub fn f() { Vec::<crate::cache::L1Cache>::new(); }\n",
        ),
        (
            "src/no.rs",
            "pub fn f() { crate::other::X::<u8>::new(); }\n",
        ),
    ]);
    assert_eq!(
        importers_of(&p, "src/cache.rs"),
        vec!["src/arg.rs", "src/fish.rs", "src/lib.rs"]
    );
}

// ----------------------------------------------------------- other crates

/// `<proj>/{a,b}` crates, both with `src/cache.rs`; PATH = the workspace.
fn workspace() -> Proj {
    proj(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n"),
        ("a/Cargo.toml", &manifest("a")),
        ("a/src/lib.rs", "pub mod cache;\npub mod user;\n"),
        ("a/src/cache.rs", CACHE),
        ("a/src/user.rs", "use crate::cache::L1Cache;\n"),
        ("b/Cargo.toml", &manifest("b")),
        (
            "b/src/lib.rs",
            "pub mod cache;\npub mod user;\npub mod ext;\n",
        ),
        ("b/src/cache.rs", CACHE),
        ("b/src/user.rs", "use crate::cache::L1Cache;\n"),
        ("b/src/ext.rs", "use a::cache::L1Cache;\n"),
    ])
}

#[test]
fn same_named_module_in_another_crate_never_counts() {
    let p = workspace();
    // PATH = the workspace folder so that both crates are scanned.
    assert_eq!(
        seen(&p, "a/src/cache.rs", ".").files,
        vec!["a/src/lib.rs", "a/src/user.rs", "b/src/ext.rs"]
    );
    assert_eq!(
        seen(&p, "b/src/cache.rs", ".").files,
        vec!["b/src/lib.rs", "b/src/user.rs"]
    );
}
