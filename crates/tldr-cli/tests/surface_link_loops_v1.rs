//! TRDD-B0SBXCDE - `surface` must not follow a link to a folder. The walks of
//! every language used `path.is_dir()`, which follows links, so a folder with a
//! link to itself (`ln -s . again`) or to its parent was entered again at every
//! level and each API was listed dozens of times. Each language has two tests:
//! the self link and the parent link, both asserting the exact entry count of
//! the same folder without any link.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

/// The qualified names `tldr surface <dir> --lang <lang> -f json` lists.
fn qualified_names(dir: &Path, lang: &str) -> Vec<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .arg("surface")
        .arg(dir)
        .args(["--lang", lang, "-f", "json"])
        .output()
        .expect("tldr failed to run");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "{lang}: surface must exit 0, stdout: {stdout} stderr: {stderr}"
    );
    let value: Value = serde_json::from_str(&stdout).expect("JSON");
    value["apis"]
        .as_array()
        .expect("apis array")
        .iter()
        .map(|api| {
            api["qualified_name"]
                .as_str()
                .expect("qualified_name")
                .to_string()
        })
        .collect()
}

/// The number of entries `tldr surface <dir> --lang <lang> -f json` lists.
fn entry_count(dir: &Path, lang: &str) -> usize {
    qualified_names(dir, lang).len()
}

/// `file` holds `body` in a folder that also holds a link to itself.
fn self_link(lang: &str, file: &str, body: &str, expected: usize) {
    let tmp = TempDir::new().expect("tempdir");
    fs::write(tmp.path().join(file), body).expect("write");
    symlink(".", tmp.path().join("again")).expect("symlink");
    assert_eq!(
        entry_count(tmp.path(), lang),
        expected,
        "{lang}: a link to the folder itself changed the entries"
    );
}

/// `file` holds `body` in `inner/`, which holds a link to its parent; the walk
/// starts at the parent.
fn parent_link(lang: &str, file: &str, body: &str, expected: usize) {
    let tmp = TempDir::new().expect("tempdir");
    let inner = tmp.path().join("inner");
    fs::create_dir(&inner).expect("mkdir");
    fs::write(inner.join(file), body).expect("write");
    symlink("..", inner.join("up")).expect("symlink");
    assert_eq!(
        entry_count(tmp.path(), lang),
        expected,
        "{lang}: a link to the parent folder changed the entries"
    );
}

/// A link to a folder inside the walked one adds nothing: that folder is read in
/// place.
#[test]
fn a_link_to_a_folder_inside_the_root_adds_nothing() {
    let tmp = TempDir::new().expect("tempdir");
    let shared = tmp.path().join("shared");
    fs::create_dir(&shared).expect("mkdir");
    fs::write(shared.join("a.rb"), "def a\nend\n").expect("write");
    symlink("shared", tmp.path().join("alias")).expect("symlink");
    assert_eq!(
        entry_count(tmp.path(), "ruby"),
        1,
        "a link to a folder inside the root was read again"
    );
}

/// A folder `main/` holds `a.rb` and a link to its sibling `dep/`, which holds
/// `b.rb` and a link to a second sibling `dep2/`; `dep2/` links back to `dep/`
/// and to `main/`. Each folder is read once: a linked sibling keeps its API and
/// the links back add nothing.
#[test]
fn linked_sibling_folders_are_read_once_each() {
    let tmp = TempDir::new().expect("tempdir");
    let (main, dep, dep2) = (
        tmp.path().join("main"),
        tmp.path().join("dep"),
        tmp.path().join("dep2"),
    );
    for folder in [&main, &dep, &dep2] {
        fs::create_dir(folder).expect("mkdir");
    }
    fs::write(main.join("a.rb"), "def a\nend\n").expect("write");
    fs::write(dep.join("b.rb"), "def b\nend\n").expect("write");
    fs::write(dep2.join("c.rb"), "def c\nend\n").expect("write");
    symlink("../dep", main.join("dep")).expect("symlink");
    symlink("../dep2", dep.join("next")).expect("symlink");
    symlink("../dep", dep2.join("back")).expect("symlink");
    symlink("../main", dep2.join("main")).expect("symlink");
    let mut names = qualified_names(&main, "ruby");
    names.sort();
    assert_eq!(
        names,
        ["main.a.a", "main.dep.b.b", "main.dep.next.c.c"],
        "a linked sibling folder was lost, read twice or named by a path outside the root"
    );
}

/// Two links to the same sibling folder read it once.
#[test]
fn two_links_to_one_sibling_folder_read_it_once() {
    let tmp = TempDir::new().expect("tempdir");
    let (main, dep) = (tmp.path().join("main"), tmp.path().join("dep"));
    fs::create_dir(&main).expect("mkdir");
    fs::create_dir(&dep).expect("mkdir");
    fs::write(main.join("a.rb"), "def a\nend\n").expect("write");
    fs::write(dep.join("b.rb"), "def b\nend\n").expect("write");
    symlink("../dep", main.join("first")).expect("symlink");
    symlink("../dep", main.join("second")).expect("symlink");
    assert_eq!(
        entry_count(&main, "ruby"),
        2,
        "the sibling folder was read twice"
    );
}

/// One Swift package walks several library targets in one run. Two of them link
/// the same folder outside the package: it is read once, so its file is listed
/// once.
#[test]
fn two_swift_targets_linking_one_folder_read_it_once() {
    let tmp = TempDir::new().expect("tempdir");
    let package = tmp.path().join("pkg");
    let shared = tmp.path().join("shared");
    for target in ["A", "B"] {
        fs::create_dir_all(package.join("Sources").join(target)).expect("mkdir");
    }
    fs::create_dir(&shared).expect("mkdir");
    fs::write(
        package.join("Package.swift"),
        "// swift-tools-version:5.5\nimport PackageDescription\nlet package = Package(name: \"P\", products: [.library(name: \"P\", targets: [\"A\", \"B\"])], targets: [.target(name: \"A\"), .target(name: \"B\")])\n",
    )
    .expect("write");
    fs::write(package.join("Sources/A/a.swift"), "public func a() {}\n").expect("write");
    fs::write(package.join("Sources/B/b.swift"), "public func b() {}\n").expect("write");
    fs::write(shared.join("s.swift"), "public func s() {}\n").expect("write");
    symlink("../../../shared", package.join("Sources/A/shared")).expect("symlink");
    symlink("../../../shared", package.join("Sources/B/shared")).expect("symlink");
    assert_eq!(
        entry_count(&package, "swift"),
        3,
        "the folder both targets link to was read once per target"
    );
}

/// A Swift target links to another target of the same package: that target is
/// read once, as a root of its own.
#[test]
fn a_swift_target_linking_another_target_does_not_read_it_twice() {
    let tmp = TempDir::new().expect("tempdir");
    let package = tmp.path().join("pkg");
    for target in ["A", "B"] {
        fs::create_dir_all(package.join("Sources").join(target)).expect("mkdir");
    }
    fs::write(
        package.join("Package.swift"),
        "// swift-tools-version:5.5\nimport PackageDescription\nlet package = Package(name: \"P\", products: [.library(name: \"P\", targets: [\"A\", \"B\"])], targets: [.target(name: \"A\"), .target(name: \"B\")])\n",
    )
    .expect("write");
    fs::write(package.join("Sources/A/a.swift"), "public func a() {}\n").expect("write");
    fs::write(package.join("Sources/B/b.swift"), "public func b() {}\n").expect("write");
    symlink("../B", package.join("Sources/A/to_b")).expect("symlink");
    assert_eq!(
        entry_count(&package, "swift"),
        2,
        "a target reached by a link was read again as a root"
    );
}

/// The C and C++ walks used to skip every linked folder. They now follow a link to
/// a sibling folder like the other languages: its header keeps its entry.
#[test]
fn a_linked_sibling_folder_keeps_its_headers_in_c_and_cpp() {
    for (lang, a, b) in [("c", "a.h", "b.h"), ("cpp", "a.hpp", "b.hpp")] {
        let tmp = TempDir::new().expect("tempdir");
        let (main, dep) = (tmp.path().join("main"), tmp.path().join("dep"));
        fs::create_dir(&main).expect("mkdir");
        fs::create_dir(&dep).expect("mkdir");
        fs::write(main.join(a), "int a(void);\n").expect("write");
        fs::write(dep.join(b), "int b(void);\n").expect("write");
        symlink("../dep", main.join("dep")).expect("symlink");
        assert_eq!(
            entry_count(&main, lang),
            2,
            "{lang}: a linked sibling folder was lost or read twice"
        );
    }
}

macro_rules! link_tests {
    ($($name:ident: $lang:expr, $file:expr, $body:expr, $expected:expr;)*) => {
        mod self_link_lists_each_entry_once {
            use super::*;
            $(
                #[test]
                fn $name() {
                    self_link($lang, $file, $body, $expected);
                }
            )*
        }
        mod parent_link_lists_each_entry_once {
            use super::*;
            $(
                #[test]
                fn $name() {
                    parent_link($lang, $file, $body, $expected);
                }
            )*
        }
    };
}

link_tests! {
    python: "python", "a.py", "def a():\n    return 1\n", 1;
    typescript: "typescript", "a.ts", "export function a() {}\n", 1;
    javascript: "javascript", "a.js", "export function a() {}\n", 1;
    go: "go", "a.go", "package a\n\nfunc A() {}\n", 1;
    rust: "rust", "a.rs", "pub fn a() {}\n", 1;
    java: "java", "A.java", "public class A { public void a() {} }\n", 2;
    c: "c", "a.h", "int a(void);\n", 1;
    cpp: "cpp", "a.hpp", "int a();\n", 1;
    ruby: "ruby", "a.rb", "def a\nend\n", 1;
    kotlin: "kotlin", "a.kt", "fun a() {}\n", 1;
    swift: "swift", "a.swift", "public func a() {}\n", 1;
    csharp: "csharp", "A.cs", "public class A { public void B() {} }\n", 2;
    scala: "scala", "A.scala", "object A { def a(): Int = 1 }\n", 2;
    php: "php", "a.php", "<?php\nfunction a() {}\n", 1;
    lua: "lua", "a.lua", "local M = {}\nfunction M.a() end\nreturn M\n", 1;
    luau: "luau", "a.luau", "function a() end\n", 1;
    elixir: "elixir", "a.ex", "defmodule A do\n  def a, do: 1\nend\n", 2;
    ocaml: "ocaml", "a.mli", "val a : int -> int\n", 1;
}
