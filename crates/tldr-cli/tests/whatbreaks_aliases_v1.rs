//! whatbreaks-aliases-v1 (TRDD-EC868AMY) - `tldr whatbreaks <file>` must count
//! the TypeScript / JavaScript files that import the target through a tsconfig
//! path alias or a workspace package name.
//!
//! Contract pinned here, for a FILE target:
//! - nearest `tsconfig.json` / `jsconfig.json` above the importer (inside the
//!   scanned root): `baseUrl`, `paths` (exact pattern first, else the longest
//!   prefix; several targets tried in order), relative `extends` chains,
//!   comments and trailing commas.
//! - a package whose package.json `name` is found inside the scanned root:
//!   `exports` (string, `.` and subpaths, conditions import / require /
//!   default / types, one `*`), else `module` / `main`.
//! - an alias or package that resolves to ANOTHER existing file never counts;
//!   one that does not resolve falls back to the old name match.
//! - never reads node_modules, never leaves the scanned root.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct Proj {
    _top: TempDir,
    /// Canonical `<top>/proj`, holds a `package.json` marker.
    root: PathBuf,
}

fn write(p: impl AsRef<Path>, body: &str) {
    let p = p.as_ref();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir -p");
    }
    fs::write(p, body).expect("write fixture");
}

fn proj(files: &[(&str, &str)]) -> Proj {
    let top = tempfile::tempdir().expect("tempdir");
    let root = top.path().join("proj");
    write(root.join("package.json"), "{ \"name\": \"proj-root\" }\n");
    for (name, body) in files {
        write(top.path().join("proj").join(name), body);
    }
    Proj {
        root: root.canonicalize().expect("canonicalize"),
        _top: top,
    }
}

/// Importer files (relative to the root, sorted) of `target`, run from the
/// root with PATH = the root.
fn importers_of(p: &Proj, target: &str) -> Vec<String> {
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .env_remove("TLDR_QUIET")
        .current_dir(&p.root)
        .args(["whatbreaks", target, p.root.to_str().expect("utf8")])
        .args(["-f", "json"])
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
            f.canonicalize()
                .expect("importer exists")
                .strip_prefix(&p.root)
                .expect("importer under the root")
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .collect();
    files.sort();
    files
}

const LIB: &str = "export const lib = 1;\n";

fn imports(spec: &str) -> String {
    format!("import {{ lib }} from \"{spec}\";\nexport const x = lib;\n")
}

// ------------------------------------------------------------ tsconfig paths

#[test]
fn paths_wildcard_alias_is_an_importer() {
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] } } }"#,
        ),
        ("src/lib.ts", LIB),
        ("src/app.ts", &imports("@/lib")),
    ]);
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/app.ts"]);
}

#[test]
fn comments_and_trailing_commas_in_tsconfig_are_tolerated() {
    let p = proj(&[
        (
            "tsconfig.json",
            "// a comment\n{\n  /* block */ \"compilerOptions\": {\n    \"baseUrl\": \".\", // the root\n    \"paths\": {\n      \"@/*\": [\"src/*\",], \"url\": [\"http://x//y\"],\n    },\n  },\n}\n",
        ),
        ("src/lib.ts", LIB),
        ("src/app.ts", &imports("@/lib")),
    ]);
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/app.ts"]);
}

#[test]
fn paths_without_base_url_are_relative_to_the_config() {
    let p = proj(&[
        (
            "web/tsconfig.json",
            r#"{ "compilerOptions": { "paths": { "~/*": ["./src/*"] } } }"#,
        ),
        ("web/src/lib.ts", LIB),
        ("web/src/app.ts", &imports("~/lib")),
    ]);
    assert_eq!(importers_of(&p, "web/src/lib.ts"), vec!["web/src/app.ts"]);
}

#[test]
fn base_url_alone_resolves_a_bare_specifier() {
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": "src" } }"#,
        ),
        ("src/util/lib.ts", LIB),
        ("src/app.ts", &imports("util/lib")),
    ]);
    assert_eq!(importers_of(&p, "src/util/lib.ts"), vec!["src/app.ts"]);
}

#[test]
fn several_targets_are_tried_in_order() {
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@a/*": ["missing/*", "src/*"] } } }"#,
        ),
        ("src/lib.ts", LIB),
        ("src/app.ts", &imports("@a/lib")),
    ]);
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/app.ts"]);
}

#[test]
fn exact_pattern_beats_wildcard_and_longest_prefix_wins() {
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": {
                "@app/*": ["wrong/*"],
                "@app/deep/*": ["wrong2/*"],
                "@app/deep/lib": ["src/lib.ts"] } } }"#,
        ),
        ("src/lib.ts", LIB),
        ("wrong/deep/lib.ts", LIB),
        ("wrong2/lib.ts", LIB),
        ("src/app.ts", &imports("@app/deep/lib")),
    ]);
    assert_eq!(importers_of(&p, "src/lib.ts"), vec!["src/app.ts"]);
    // The wildcard targets are NOT what the importer resolved to.
    assert!(importers_of(&p, "wrong/deep/lib.ts").is_empty());
    assert!(importers_of(&p, "wrong2/lib.ts").is_empty());
}

#[test]
fn extends_chain_inherits_paths_and_overrides_base_url() {
    let p = proj(&[
        (
            "tsconfig.base.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@x/*": ["lib/*"] } } }"#,
        ),
        (
            "app/tsconfig.json",
            r#"{ "extends": "../tsconfig.base", "compilerOptions": { "baseUrl": "./src" } }"#,
        ),
        // paths are relative to the child's baseUrl: app/src/lib/*
        ("app/src/lib/lib.ts", LIB),
        ("lib/lib.ts", LIB),
        ("app/src/app.ts", &imports("@x/lib")),
    ]);
    assert_eq!(
        importers_of(&p, "app/src/lib/lib.ts"),
        vec!["app/src/app.ts"]
    );
    assert!(importers_of(&p, "lib/lib.ts").is_empty());
}

#[test]
fn nearest_tsconfig_decides_per_importer() {
    let p = proj(&[
        (
            "packages/web/tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] } } }"#,
        ),
        (
            "packages/other/tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] } } }"#,
        ),
        ("packages/web/src/lib.ts", LIB),
        ("packages/other/src/lib.ts", LIB),
        ("packages/web/src/app.ts", &imports("@/lib")),
        ("packages/other/src/app.ts", &imports("@/lib")),
    ]);
    assert_eq!(
        importers_of(&p, "packages/web/src/lib.ts"),
        vec!["packages/web/src/app.ts"]
    );
    assert_eq!(
        importers_of(&p, "packages/other/src/lib.ts"),
        vec!["packages/other/src/app.ts"]
    );
}

#[test]
fn alias_resolving_to_another_file_is_not_an_importer() {
    // `lib` is also the name of the root-level target `lib.ts`: before the
    // alias was resolved, the name match counted `app.ts` for it.
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "lib": ["other/lib.ts"] } } }"#,
        ),
        ("lib.ts", LIB),
        ("other/lib.ts", LIB),
        ("app.ts", &imports("lib")),
    ]);
    assert!(importers_of(&p, "lib.ts").is_empty());
    assert_eq!(importers_of(&p, "other/lib.ts"), vec!["app.ts"]);
}

#[test]
fn unresolved_alias_falls_back_to_the_old_name_match() {
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "lib": ["missing/lib.ts"] } } }"#,
        ),
        ("lib.ts", LIB),
        ("app.ts", &imports("lib")),
    ]);
    assert_eq!(importers_of(&p, "lib.ts"), vec!["app.ts"]);
}

#[test]
fn extends_outside_the_scanned_root_is_not_followed() {
    let top = tempfile::tempdir().expect("tempdir");
    write(
        top.path().join("shared/tsconfig.base.json"),
        r#"{ "compilerOptions": { "paths": { "@/*": ["../proj/src/*"] } } }"#,
    );
    let root = top.path().join("proj");
    write(root.join("package.json"), "{}\n");
    write(
        root.join("tsconfig.json"),
        r#"{ "extends": "../shared/tsconfig.base.json" }"#,
    );
    write(root.join("src/lib.ts"), LIB);
    write(root.join("src/app.ts"), &imports("@/lib"));
    let p = Proj {
        root: root.canonicalize().expect("canonicalize"),
        _top: top,
    };
    assert!(importers_of(&p, "src/lib.ts").is_empty());
}

// -------------------------------------------------------------- packages
//
// With PATH omitted the scanned root of `whatbreaks <file>` is the target's
// NEAREST project marker folder (package.json, ...): a package's own folder.
// An explicit PATH that contains that folder is the root instead
// (TRDD-P0NWECVB), so `whatbreaks packages/core/src/index.ts .` also scans the
// sibling packages and finds their imports of the package by name. These
// tests pass PATH = the project folder, which contains every package.
// The library-level cases are in tldr-core/tests/importers_aliases_v1.rs.

#[test]
fn package_name_self_reference_through_main_is_an_importer() {
    let p = proj(&[
        (
            "packages/core/package.json",
            r#"{ "name": "@acme/core", "main": "src/index.ts" }"#,
        ),
        ("packages/core/src/index.ts", LIB),
        ("packages/core/test/index.test.ts", &imports("@acme/core")),
    ]);
    assert_eq!(
        importers_of(&p, "packages/core/src/index.ts"),
        vec!["packages/core/test/index.test.ts"]
    );
}

#[test]
fn package_name_self_reference_through_exports_is_an_importer() {
    let p = proj(&[
        (
            "packages/ui/package.json",
            r#"{ "name": "@acme/ui", "exports": { ".": "./src/index.ts", "./button": "./src/button.ts" } }"#,
        ),
        ("packages/ui/src/index.ts", LIB),
        ("packages/ui/src/button.ts", LIB),
        ("packages/ui/test/a.test.ts", &imports("@acme/ui")),
        ("packages/ui/test/b.test.ts", &imports("@acme/ui/button")),
    ]);
    assert_eq!(
        importers_of(&p, "packages/ui/src/index.ts"),
        vec!["packages/ui/test/a.test.ts"]
    );
    assert_eq!(
        importers_of(&p, "packages/ui/src/button.ts"),
        vec!["packages/ui/test/b.test.ts"]
    );
}

#[test]
fn sibling_package_importing_by_name_is_found_with_a_workspace_path() {
    let p = proj(&[
        (
            "packages/core/package.json",
            r#"{ "name": "@acme/core", "exports": { ".": "./src/index.ts", "./util": "./src/util.ts" } }"#,
        ),
        ("packages/core/src/index.ts", LIB),
        ("packages/core/src/util.ts", LIB),
        ("packages/app/package.json", r#"{ "name": "@acme/app" }"#),
        ("packages/app/src/a.ts", &imports("@acme/core")),
        ("packages/app/src/b.ts", &imports("@acme/core/util")),
        ("packages/web/package.json", r#"{ "name": "@acme/web" }"#),
        ("packages/web/src/c.ts", &imports("@acme/core")),
    ]);
    assert_eq!(
        importers_of(&p, "packages/core/src/index.ts"),
        vec!["packages/app/src/a.ts", "packages/web/src/c.ts"]
    );
    assert_eq!(
        importers_of(&p, "packages/core/src/util.ts"),
        vec!["packages/app/src/b.ts"]
    );
}

#[test]
fn node_modules_packages_are_never_read() {
    let p = proj(&[
        (
            "node_modules/@acme/nm/package.json",
            r#"{ "name": "@acme/nm", "main": "../../../src/lib.ts" }"#,
        ),
        ("src/lib.ts", LIB),
        ("src/app.ts", &imports("@acme/nm")),
    ]);
    assert!(importers_of(&p, "src/lib.ts").is_empty());
}

#[test]
fn relative_imports_and_unrelated_packages_are_unchanged() {
    let p = proj(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] } } }"#,
        ),
        ("src/lib.ts", LIB),
        ("src/rel.ts", &imports("./lib")),
        ("src/ext.ts", &imports("react")),
        ("src/alias.ts", &imports("@/lib")),
    ]);
    assert_eq!(
        importers_of(&p, "src/lib.ts"),
        vec!["src/alias.ts", "src/rel.ts"]
    );
}
