//! whatbreaks-aliases-v1 (TRDD-EC868AMY) - `find_importers_of_file` resolves
//! a NON-relative TypeScript / JavaScript import through a workspace package
//! (package.json `name` found inside the scanned root) to the file it names.
//!
//! The CLI's scanned root is the target's nearest project marker, so a
//! sibling package is outside its scan; the cross-package cases are pinned
//! here against the library, with the root chosen by the test. The tsconfig
//! alias cases run through the CLI in tldr-cli/tests/whatbreaks_aliases_v1.rs.

use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use tldr_core::analysis::importers::find_importers_of_file;
use tldr_core::Language;

struct Root {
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

fn root(files: &[(&str, &str)]) -> Root {
    let top = tempfile::tempdir().expect("tempdir");
    let root = top.path().join("proj");
    fs::create_dir_all(&root).expect("mkdir proj");
    for (name, body) in files {
        write(root.join(name), body);
    }
    Root {
        root: root.canonicalize().expect("canonicalize"),
        _top: top,
    }
}

/// Importer files (relative to the root, sorted) of the root-relative
/// `target`, queried the way whatbreaks does (dotted module name, no
/// extension).
fn importers_of(r: &Root, target: &str) -> Vec<String> {
    let module = target.trim_end_matches(".ts").replace('/', ".");
    let report =
        find_importers_of_file(&r.root, &r.root.join(target), &module, Language::TypeScript)
            .expect("find importers");
    let mut files: Vec<String> = report
        .importers
        .iter()
        .map(|i| {
            i.file
                .canonicalize()
                .expect("importer exists")
                .strip_prefix(&r.root)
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

#[test]
fn sibling_package_main_is_an_importer() {
    let r = root(&[
        (
            "packages/core/package.json",
            r#"{ "name": "@acme/core", "main": "src/index.ts" }"#,
        ),
        ("packages/core/src/index.ts", LIB),
        ("packages/app/src/main.ts", &imports("@acme/core")),
    ]);
    assert_eq!(
        importers_of(&r, "packages/core/src/index.ts"),
        vec!["packages/app/src/main.ts"]
    );
}

#[test]
fn package_without_main_or_exports_resolves_to_its_index() {
    let r = root(&[
        ("packages/plain/package.json", r#"{ "name": "plain" }"#),
        ("packages/plain/index.ts", LIB),
        ("packages/plain/deep/x.ts", LIB),
        ("app/a.ts", &imports("plain")),
        ("app/b.ts", &imports("plain/deep/x")),
    ]);
    assert_eq!(
        importers_of(&r, "packages/plain/index.ts"),
        vec!["app/a.ts"]
    );
    assert_eq!(
        importers_of(&r, "packages/plain/deep/x.ts"),
        vec!["app/b.ts"]
    );
}

#[test]
fn package_module_field_and_main_field_both_count() {
    let r = root(&[
        (
            "packages/dual/package.json",
            r#"{ "name": "dual", "module": "src/esm.ts", "main": "src/cjs.ts" }"#,
        ),
        ("packages/dual/src/esm.ts", LIB),
        ("packages/dual/src/cjs.ts", LIB),
        ("app/main.ts", &imports("dual")),
    ]);
    assert_eq!(
        importers_of(&r, "packages/dual/src/esm.ts"),
        vec!["app/main.ts"]
    );
    assert_eq!(
        importers_of(&r, "packages/dual/src/cjs.ts"),
        vec!["app/main.ts"]
    );
}

const UI_PACKAGE: &str = r#"{
  "name": "@acme/ui",
  "exports": {
    ".": "./src/index.ts",
    "./button": "./src/button.ts",
    "./icons/*": "./src/icons/*.ts",
    "./icons/special": "./src/special.ts"
  },
  "main": "src/not-exported.ts"
}"#;

#[test]
fn package_exports_string_dot_subpath_and_pattern() {
    let r = root(&[
        ("packages/ui/package.json", UI_PACKAGE),
        ("packages/ui/src/index.ts", LIB),
        ("packages/ui/src/button.ts", LIB),
        ("packages/ui/src/icons/home.ts", LIB),
        ("packages/ui/src/icons/special.ts", LIB),
        ("packages/ui/src/special.ts", LIB),
        ("packages/ui/src/not-exported.ts", LIB),
        ("packages/ui/src/secret.ts", LIB),
        ("app/a.ts", &imports("@acme/ui")),
        ("app/b.ts", &imports("@acme/ui/button")),
        ("app/c.ts", &imports("@acme/ui/icons/home")),
        ("app/d.ts", &imports("@acme/ui/secret")),
        ("app/e.ts", &imports("@acme/ui/icons/special")),
    ]);
    assert_eq!(
        importers_of(&r, "packages/ui/src/index.ts"),
        vec!["app/a.ts"]
    );
    assert_eq!(
        importers_of(&r, "packages/ui/src/button.ts"),
        vec!["app/b.ts"]
    );
    assert_eq!(
        importers_of(&r, "packages/ui/src/icons/home.ts"),
        vec!["app/c.ts"]
    );
    // An exact key beats a pattern.
    assert_eq!(
        importers_of(&r, "packages/ui/src/special.ts"),
        vec!["app/e.ts"]
    );
    assert!(importers_of(&r, "packages/ui/src/icons/special.ts").is_empty());
    // `exports` is present: `main` and unlisted subpaths are unreachable.
    assert!(importers_of(&r, "packages/ui/src/not-exported.ts").is_empty());
    assert!(importers_of(&r, "packages/ui/src/secret.ts").is_empty());
}

#[test]
fn package_exports_conditions_any_supported_condition_counts() {
    let r = root(&[
        (
            "packages/c/package.json",
            r#"{ "name": "c", "exports": { ".": {
                "browser": "./src/browser.ts",
                "types": "./src/types.ts",
                "import": "./src/esm.ts",
                "require": "./src/cjs.ts",
                "default": "./src/fallback.ts" } } }"#,
        ),
        ("packages/c/src/browser.ts", LIB),
        ("packages/c/src/types.ts", LIB),
        ("packages/c/src/esm.ts", LIB),
        ("packages/c/src/cjs.ts", LIB),
        ("packages/c/src/fallback.ts", LIB),
        ("app/main.ts", &imports("c")),
    ]);
    for supported in ["types", "esm", "cjs", "fallback"] {
        assert_eq!(
            importers_of(&r, &format!("packages/c/src/{supported}.ts")),
            vec!["app/main.ts"],
            "{supported}"
        );
    }
    // `browser` is not one of the four supported conditions.
    assert!(importers_of(&r, "packages/c/src/browser.ts").is_empty());
}

#[test]
fn package_exports_pointing_at_a_missing_file_is_a_miss_not_a_guess() {
    // Only built output is exported and it does not exist: no importer, and
    // the source file is not guessed.
    let r = root(&[
        (
            "packages/built/package.json",
            r#"{ "name": "built", "exports": "./dist/index.js", "main": "src/index.ts" }"#,
        ),
        ("packages/built/src/index.ts", LIB),
        ("app/main.ts", &imports("built")),
    ]);
    assert!(importers_of(&r, "packages/built/src/index.ts").is_empty());
}

#[test]
fn package_resolving_to_another_file_is_not_an_importer() {
    // The package is named like the root-level target `lib.ts`: the name
    // match used to count `app.ts`; the package says it is `src/index.ts`.
    let r = root(&[
        (
            "packages/lib/package.json",
            r#"{ "name": "lib", "main": "src/index.ts" }"#,
        ),
        ("packages/lib/src/index.ts", LIB),
        ("lib.ts", LIB),
        ("app.ts", &imports("lib")),
    ]);
    assert!(importers_of(&r, "lib.ts").is_empty());
    assert_eq!(
        importers_of(&r, "packages/lib/src/index.ts"),
        vec!["app.ts"]
    );
}

#[test]
fn node_modules_packages_are_never_read() {
    let r = root(&[
        (
            "node_modules/@acme/nm/package.json",
            r#"{ "name": "@acme/nm", "main": "../../../src/lib.ts" }"#,
        ),
        ("src/lib.ts", LIB),
        ("src/app.ts", &imports("@acme/nm")),
    ]);
    assert!(importers_of(&r, "src/lib.ts").is_empty());
}

#[test]
fn package_targets_outside_the_root_are_a_miss() {
    // The package main climbs out of the scanned root and back in through a
    // sibling folder name; resolution is confined to the root.
    let top = tempfile::tempdir().expect("tempdir");
    write(top.path().join("outside/lib.ts"), LIB);
    let root = top.path().join("proj");
    write(
        root.join("packages/esc/package.json"),
        r#"{ "name": "esc", "main": "../../../outside/lib.ts" }"#,
    );
    write(root.join("app.ts"), &imports("esc"));
    let report = find_importers_of_file(
        &root.canonicalize().expect("canonicalize"),
        &top.path()
            .join("outside/lib.ts")
            .canonicalize()
            .expect("canonicalize"),
        "outside.lib",
        Language::TypeScript,
    )
    .expect("find importers");
    assert!(report.importers.is_empty(), "{:?}", report.importers);
}
