//! definition-fixes-v1: TypeScript type declarations, the NAME DIR hint,
//! import-first cross-file resolution, and the broad-root refusal.
//!
//! Issues 26 (TRDD-N2MD629N), 17 (TRDD-PF1Z7QBY), 20 (TRDD-61VYK9FN) and
//! 21 (TRDD-VE44AUAJ). Every fixture lives in a temp folder; the tests that
//! need a "home" point `HOME` at a temp folder, never at the real one.

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

fn run(args: &[&str]) -> Output {
    tldr_cmd().args(args).output().expect("tldr ran")
}

fn json_ok(args: &[&str]) -> Value {
    let out = run(args);
    assert!(
        out.status.success(),
        "tldr {:?} failed: code={:?} stderr={}",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("valid JSON")
}

fn write(dir: &Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, body).expect("write fixture");
}

fn def_file(v: &Value) -> String {
    v["definition"]["file"]
        .as_str()
        .expect("definition.file")
        .to_string()
}

fn def_line(v: &Value) -> u64 {
    v["definition"]["line"].as_u64().expect("definition.line")
}

fn kind(v: &Value) -> String {
    v["symbol"]["kind"]
        .as_str()
        .expect("symbol.kind")
        .to_string()
}

// ---------------------------------------------------------------------------
// Issue 26: TypeScript type aliases, interfaces and enums
// ---------------------------------------------------------------------------

const TS_TYPES: &str = "import { X } from \"./x\";\n\
\n\
export type Plain = string | number;\n\
export type SplitJob<U extends X = X> = Omit<X, \"units\"> & { units: U[] };\n\
export interface Shape {\n  area(): number;\n}\n\
export enum Color {\n  Red,\n  Green,\n}\n\
export const enum Flag {\n  On = 1,\n}\n\
declare type Ambient = { a: number };\n";

fn ts_types_fixture() -> (TempDir, String) {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "planner.ts", TS_TYPES);
    let file = tmp.path().join("planner.ts").display().to_string();
    (tmp, file)
}

fn lookup_ts(symbol: &str, file: &str, project: &str) -> Value {
    json_ok(&[
        "definition",
        "--symbol",
        symbol,
        "--file",
        file,
        "--project",
        project,
    ])
}

#[test]
fn ts_generic_type_alias_is_found() {
    let (tmp, file) = ts_types_fixture();
    let v = lookup_ts("SplitJob", &file, &tmp.path().display().to_string());
    assert_eq!(def_line(&v), 4, "{v}");
    assert_eq!(kind(&v), "type", "{v}");
    assert!(def_file(&v).ends_with("planner.ts"), "{v}");
}

#[test]
fn ts_plain_type_alias_is_found() {
    let (tmp, file) = ts_types_fixture();
    let v = lookup_ts("Plain", &file, &tmp.path().display().to_string());
    assert_eq!(def_line(&v), 3, "{v}");
    assert_eq!(kind(&v), "type", "{v}");
}

#[test]
fn ts_interface_is_found() {
    let (tmp, file) = ts_types_fixture();
    let v = lookup_ts("Shape", &file, &tmp.path().display().to_string());
    assert_eq!(def_line(&v), 5, "{v}");
    assert_eq!(kind(&v), "interface", "{v}");
}

#[test]
fn ts_enum_is_found() {
    let (tmp, file) = ts_types_fixture();
    let v = lookup_ts("Color", &file, &tmp.path().display().to_string());
    assert_eq!(def_line(&v), 8, "{v}");
    assert_eq!(kind(&v), "type", "{v}");
}

#[test]
fn ts_const_enum_and_declare_type_are_found() {
    let (tmp, file) = ts_types_fixture();
    let root = tmp.path().display().to_string();
    let v = lookup_ts("Flag", &file, &root);
    assert_eq!(def_line(&v), 12, "{v}");
    let v = lookup_ts("Ambient", &file, &root);
    assert_eq!(def_line(&v), 15, "{v}");
}

#[test]
fn ts_type_name_inside_a_string_is_not_a_definition() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "a.ts",
        "const s = \"type Ghost = number\";\n// type Ghost = string\n",
    );
    let file = tmp.path().join("a.ts").display().to_string();
    let out = run(&["definition", "--symbol", "Ghost", "--file", &file]);
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
}

// ---------------------------------------------------------------------------
// Issue 17: NAME DIR hint
// ---------------------------------------------------------------------------

const SYMBOL_FORM: &str = "tldr definition --symbol <name> --file <file> [--project <dir>]";

#[test]
fn name_dir_keeps_exit_2_and_prints_the_symbol_form() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().display().to_string();
    let out = run(&["definition", "someName", &dir]);
    assert_eq!(out.status.code(), Some(2), "{:?}", out);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("invalid value"), "clap text kept: {err}");
    assert!(err.contains(SYMBOL_FORM), "hint missing: {err}");
}

#[test]
fn bad_column_keeps_exit_2_and_prints_the_symbol_form() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.py", "x = 1\n");
    let file = tmp.path().join("a.py").display().to_string();
    let out = run(&["definition", &file, "1", "nope"]);
    assert_eq!(out.status.code(), Some(2), "{:?}", out);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(SYMBOL_FORM), "hint missing: {err}");
}

#[test]
fn symbol_without_file_shows_the_full_form() {
    let out = run(&["definition", "--symbol", "foo"]);
    assert!(!out.status.success(), "{:?}", out);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--file is required with --symbol"), "{err}");
    assert!(err.contains(SYMBOL_FORM), "full form missing: {err}");
}

#[test]
fn a_valid_position_lookup_prints_no_hint() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.py", "def f():\n    return 1\n");
    let file = tmp.path().join("a.py").display().to_string();
    let out = run(&["definition", &file, "1", "4"]);
    assert!(out.status.success(), "{:?}", out);
    assert!(!String::from_utf8_lossy(&out.stderr).contains(SYMBOL_FORM));
}

// ---------------------------------------------------------------------------
// Issues 20 and 21: import-first resolution, with or without a project root
// ---------------------------------------------------------------------------

fn position(file: &Path, line: u32, col: u32) -> Value {
    json_ok(&[
        "definition",
        &file.display().to_string(),
        &line.to_string(),
        &col.to_string(),
    ])
}

fn ts_pair(lib_name: &str, lib_body: &str, import_line: &str, call: &str) -> (TempDir, Value) {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), lib_name, lib_body);
    let app = format!("{import_line}\n\nfunction main() {{\n  {call};\n}}\n");
    write(tmp.path(), "src/app.ts", &app);
    let col = app
        .lines()
        .nth(3)
        .expect("call line")
        .find(call)
        .expect("call col") as u32;
    let v = position(&tmp.path().join("src/app.ts"), 4, col);
    (tmp, v)
}

#[test]
fn issue_20_reproducer_no_marker_resolves_the_relative_import() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "src/lib.ts",
        "export function betaFn(x: number): number {\n  return x;\n}\n",
    );
    write(
        tmp.path(),
        "src/app.ts",
        "import { betaFn } from \"./lib\";\n\nfunction main() {\n  betaFn(1);\n}\n",
    );
    let v = position(&tmp.path().join("src/app.ts"), 4, 3);
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
    assert_eq!(kind(&v), "function", "{v}");
}

#[test]
fn text_format_of_the_reproducer_names_lib_ts_line_1() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "src/lib.ts",
        "export function betaFn(x: number): number {\n  return x;\n}\n",
    );
    write(
        tmp.path(),
        "src/app.ts",
        "import { betaFn } from \"./lib\";\n\nfunction main() {\n  betaFn(1);\n}\n",
    );
    let app = tmp.path().join("src/app.ts").display().to_string();
    let out = run(&["definition", &app, "4", "3", "-f", "text"]);
    assert!(out.status.success(), "{:?}", out);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("src/lib.ts"), "{text}");
    assert!(text.contains("Line: 1"), "{text}");
}

#[test]
fn aliased_import_resolves_the_unaliased_name() {
    let (_tmp, v) = ts_pair(
        "src/lib.ts",
        "export function betaFn(x: number): number {\n  return x;\n}\n",
        "import { betaFn as b } from \"./lib\";",
        "b(1)",
    );
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
}

#[test]
fn default_import_resolves_the_default_export() {
    let (_tmp, v) = ts_pair(
        "src/lib.ts",
        "const pad = 1;\nexport default function gamma(x: number) {\n  return x;\n}\n",
        "import g from \"./lib\";",
        "g(1)",
    );
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
    assert_eq!(def_line(&v), 2, "{v}");
}

#[test]
fn directory_import_resolves_to_index_file() {
    let (_tmp, v) = ts_pair(
        "src/pkg/index.ts",
        "export function fromIndex() {\n  return 1;\n}\n",
        "import { fromIndex } from \"./pkg\";",
        "fromIndex()",
    );
    assert!(def_file(&v).ends_with("src/pkg/index.ts"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
}

#[test]
fn js_extension_naming_a_ts_file_resolves() {
    let (_tmp, v) = ts_pair(
        "src/lib.ts",
        "export function betaFn() {\n  return 1;\n}\n",
        "import { betaFn } from \"./lib.js\";",
        "betaFn()",
    );
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
}

#[test]
fn export_from_chain_is_followed() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "src/core.ts",
        "// core\nexport function deep() {\n  return 1;\n}\n",
    );
    write(
        tmp.path(),
        "src/mid.ts",
        "export { deep as shallow } from \"./core\";\n",
    );
    write(tmp.path(), "src/barrel.ts", "export * from \"./mid\";\n");
    write(
        tmp.path(),
        "src/app.ts",
        "import { shallow } from \"./barrel\";\n\nshallow();\n",
    );
    let v = position(&tmp.path().join("src/app.ts"), 3, 1);
    assert!(def_file(&v).ends_with("src/core.ts"), "{v}");
    assert_eq!(def_line(&v), 2, "{v}");
}

#[test]
fn export_cycle_terminates_with_an_import_only_answer() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "src/a.ts", "export * from \"./b\";\n");
    write(tmp.path(), "src/b.ts", "export * from \"./a\";\n");
    write(
        tmp.path(),
        "src/app.ts",
        "import { ghost } from \"./a\";\n\nghost();\n",
    );
    let v = position(&tmp.path().join("src/app.ts"), 3, 1);
    assert!(def_file(&v).ends_with("src/app.ts"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
    assert_eq!(v["symbol"]["module"].as_str(), Some("./a"), "{v}");
}

#[test]
fn import_only_answer_is_recognisable_in_json_and_text() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "app.ts",
        "import { chunk } from \"lodash\";\n\nchunk([1]);\n",
    );
    let app = tmp.path().join("app.ts");
    let v = position(&app, 3, 1);
    assert_eq!(kind(&v), "module", "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
    assert_eq!(v["symbol"]["module"].as_str(), Some("lodash"), "{v}");
    let out = run(&[
        "definition",
        &app.display().to_string(),
        "3",
        "1",
        "-f",
        "text",
    ]);
    assert!(out.status.success(), "{:?}", out);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("import line only"), "{text}");
    assert!(text.contains("lodash"), "{text}");
}

#[test]
fn symbol_mode_follows_the_relative_import_without_a_marker() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "src/lib.ts",
        "export function betaFn() {\n  return 1;\n}\n",
    );
    write(
        tmp.path(),
        "src/app.ts",
        "import { betaFn as b } from \"./lib\";\n",
    );
    let v = json_ok(&[
        "definition",
        "--symbol",
        "b",
        "--file",
        &tmp.path().join("src/app.ts").display().to_string(),
    ]);
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
}

#[test]
fn python_relative_import_resolves_without_a_marker() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "pkg/__init__.py", "");
    write(tmp.path(), "pkg/util.py", "def helper():\n    return 42\n");
    write(
        tmp.path(),
        "pkg/app.py",
        "from .util import helper\n\ndef main():\n    helper()\n",
    );
    let v = position(&tmp.path().join("pkg/app.py"), 4, 4);
    assert!(def_file(&v).ends_with("pkg/util.py"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
    assert_eq!(kind(&v), "function", "{v}");
}

#[test]
fn python_without_a_marker_does_not_walk_unrelated_trees() {
    // The by-name lookup follows imports only: a name that is not imported
    // is not searched for in sibling folders when no project root exists.
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "proj/a.py", "x = 1\n");
    write(tmp.path(), "other/b.py", "def far():\n    return 1\n");
    let a = tmp.path().join("proj/a.py").display().to_string();
    let out = run(&["definition", "--symbol", "far", "--file", &a]);
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
}

fn run_in(dir: &Path, args: &[&str]) -> Value {
    let out = tldr_cmd()
        .current_dir(dir)
        .args(args)
        .output()
        .expect("tldr ran");
    assert!(
        out.status.success(),
        "tldr {:?} failed: code={:?} stderr={}",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("valid JSON")
}

// The marker sits in the current folder and the FILE argument is relative:
// root detection must not take the empty ancestor for the filesystem root.
#[test]
fn relative_file_with_marker_in_cwd_python_absolute_import() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), "pkg/util.py", "def helper():\n    return 1\n");
    let body = "from pkg.util import helper\n\ndef main():\n    helper()\n";
    write(tmp.path(), "src/app.py", body);
    write(tmp.path(), "app.py", body);
    for file in ["src/app.py", "app.py"] {
        let v = run_in(tmp.path(), &["definition", file, "4", "4"]);
        assert!(def_file(&v).ends_with("pkg/util.py"), "{file}: {v}");
        let v = run_in(
            tmp.path(),
            &["definition", "--symbol", "helper", "--file", file],
        );
        assert!(def_file(&v).ends_with("pkg/util.py"), "{file}: {v}");
    }
}

#[test]
fn relative_file_with_marker_in_cwd_walk_finds_unimported_symbol() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), "lib/other.ts", "export function other() {}\n");
    write(tmp.path(), "src/app.ts", "other();\n");
    write(tmp.path(), "app.ts", "other();\n");
    for file in ["src/app.ts", "app.ts"] {
        let v = run_in(
            tmp.path(),
            &["definition", "--symbol", "other", "--file", file],
        );
        assert!(def_file(&v).ends_with("lib/other.ts"), "{file}: {v}");
        let v = run_in(tmp.path(), &["definition", file, "1", "1"]);
        assert!(def_file(&v).ends_with("lib/other.ts"), "{file}: {v}");
    }
}

// The marker sits ABOVE the current folder and the FILE argument is relative:
// the ancestors of the relative path never reach the marker.
#[test]
fn relative_file_with_marker_above_cwd_is_resolved() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), "lib/other.ts", "export function other() {}\n");
    write(tmp.path(), "src/deep/app.ts", "other();\n");
    let cwd = tmp.path().join("src/deep");
    let v = run_in(
        &cwd,
        &["definition", "--symbol", "other", "--file", "app.ts"],
    );
    assert!(def_file(&v).ends_with("lib/other.ts"), "{v}");
    let v = run_in(&cwd, &["definition", "app.ts", "1", "1"]);
    assert!(def_file(&v).ends_with("lib/other.ts"), "{v}");
}

// `../../x` from a relative file keeps both `..`: folding them away would
// look for `x` in the current folder.
#[test]
fn relative_file_importing_two_folders_up_is_resolved() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "lib.ts", "// top\nexport function up() {}\n");
    write(tmp.path(), "src/deep/lib.ts", "export function up() {}\n");
    write(
        tmp.path(),
        "src/deep/app.ts",
        "import { up } from \"../../lib\";\n\nup();\n",
    );
    let v = run_in(
        &tmp.path().join("src/deep"),
        &["definition", "app.ts", "3", "0"],
    );
    assert_eq!(def_file(&v), "../../lib.ts", "{v}");
    assert_eq!(def_line(&v), 2, "{v}");
}

// `import "."` means the folder's index file, never a sibling `<folder>.ts`.
#[test]
fn dot_specifiers_resolve_only_to_the_folder_index() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "src.ts", "export function x() {}\n");
    write(
        tmp.path(),
        "src/index.ts",
        "// index\nexport function x() {}\n",
    );
    for (spec, app) in [
        (".", "src/app.ts"),
        ("./", "src/app.ts"),
        ("..", "src/sub/app.ts"),
    ] {
        write(
            tmp.path(),
            app,
            &format!("import {{ x }} from \"{spec}\";\n\nx();\n"),
        );
        let v = position(&tmp.path().join(app), 3, 0);
        assert!(def_file(&v).ends_with("src/index.ts"), "{spec}: {v}");
        assert_eq!(def_line(&v), 2, "{spec}: {v}");
    }
}

#[test]
fn import_only_flag_is_set_only_for_import_line_answers() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "lib.ts", "export function real() {}\n");
    write(
        tmp.path(),
        "app.ts",
        "import { real } from \"./lib\";\nimport { chunk } from \"lodash\";\n\nreal();\nchunk();\n",
    );
    let resolved = position(&tmp.path().join("app.ts"), 4, 0);
    assert!(resolved.get("import_only").is_none(), "{resolved}");
    let import_only = position(&tmp.path().join("app.ts"), 5, 0);
    assert_eq!(
        import_only["import_only"].as_bool(),
        Some(true),
        "{import_only}"
    );
}

// ---------------------------------------------------------------------------
// Issue 21: the auto-detected root is never `/`, home or a system temp folder
// ---------------------------------------------------------------------------

/// A fake home that carries a `.git` marker and a symbol defined in a sibling
/// project, which only a whole-home walk would find.
fn fake_home() -> TempDir {
    let home = TempDir::new().expect("tempdir");
    fs::create_dir_all(home.path().join(".git")).expect("marker");
    write(home.path(), "proj/a.ts", "export function here() {}\n");
    write(home.path(), "other/b.ts", "export function farAway() {}\n");
    home
}

fn with_home(home: &Path, args: &[&str]) -> Output {
    tldr_cmd()
        .env("HOME", home)
        .args(args)
        .output()
        .expect("tldr ran")
}

#[test]
fn auto_detected_home_root_is_not_walked() {
    let home = fake_home();
    let a = home.path().join("proj/a.ts").display().to_string();
    let out = with_home(
        home.path(),
        &["definition", "--symbol", "farAway", "--file", &a],
    );
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
}

#[test]
fn explicit_project_naming_home_is_still_walked() {
    let home = fake_home();
    let a = home.path().join("proj/a.ts").display().to_string();
    let root = home.path().display().to_string();
    let out = with_home(
        home.path(),
        &[
            "definition",
            "--symbol",
            "farAway",
            "--file",
            &a,
            "--project",
            &root,
        ],
    );
    assert!(out.status.success(), "{:?}", out);
}

#[test]
fn a_project_folder_below_home_is_still_walked() {
    let home = fake_home();
    write(home.path(), "proj/.git/keep", "");
    write(
        home.path(),
        "proj/sub/c.ts",
        "export function nearby() {}\n",
    );
    let a = home.path().join("proj/a.ts").display().to_string();
    let out = with_home(
        home.path(),
        &["definition", "--symbol", "nearby", "--file", &a],
    );
    assert!(out.status.success(), "{:?}", out);
}

#[test]
fn progress_names_the_root_being_walked_and_the_refusal() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), "a.ts", "export function here() {}\n");
    let a = tmp.path().join("a.ts").display().to_string();
    let out = run(&["definition", "--symbol", "here", "--file", &a, "-f", "text"]);
    assert!(out.status.success(), "{:?}", out);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("project root"), "root line missing: {err}");
    assert!(
        err.contains(
            &tmp.path()
                .file_name()
                .expect("name")
                .to_string_lossy()
                .to_string()
        ),
        "root path missing: {err}"
    );

    let home = fake_home();
    let a = home.path().join("proj/a.ts").display().to_string();
    let out = with_home(
        home.path(),
        &["definition", "--symbol", "here", "--file", &a, "-f", "text"],
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not walking"), "refusal line missing: {err}");
    assert!(err.contains("the home folder"), "kind missing: {err}");
}

// ---------------------------------------------------------------------------
// TRDD-S2A9VOEG follow-ups
// ---------------------------------------------------------------------------

fn run_in_raw(dir: &Path, args: &[&str]) -> Output {
    tldr_cmd()
        .current_dir(dir)
        .args(args)
        .output()
        .expect("tldr ran")
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

// Item 1: a `..` in the FILE argument must not make the current folder the
// project of a file that lives elsewhere.
#[test]
fn dotdot_file_without_marker_does_not_search_the_cwd_symbol_mode() {
    let tmp = TempDir::new().expect("tempdir");
    let cwd = tmp.path().join("cwd");
    fs::create_dir_all(cwd.join(".git")).expect("marker");
    write(&cwd, "a.ts", "export function decoy() {}\n");
    write(tmp.path(), "out/a.ts", "decoy();\n");
    let out = run_in_raw(
        &cwd,
        &["definition", "--symbol", "decoy", "--file", "../out/a.ts"],
    );
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
}

#[test]
fn dotdot_file_without_marker_does_not_search_the_cwd_position_mode() {
    let tmp = TempDir::new().expect("tempdir");
    let cwd = tmp.path().join("cwd");
    fs::create_dir_all(cwd.join(".git")).expect("marker");
    write(&cwd, "a.ts", "export function decoy() {}\n");
    write(tmp.path(), "out/a.ts", "decoy();\n");
    let out = run_in_raw(&cwd, &["definition", "../out/a.ts", "1", "1"]);
    assert!(!out.status.success(), "{:?}", out);
}

#[test]
fn dotdot_file_with_marker_above_the_file_searches_that_project() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join("proj/.git")).expect("marker");
    write(tmp.path(), "proj/lib/b.ts", "export function nearby() {}\n");
    write(tmp.path(), "proj/out/a.ts", "nearby();\n");
    let cwd = tmp.path().join("cwd");
    fs::create_dir_all(&cwd).expect("cwd");
    let v = run_in(
        &cwd,
        &[
            "definition",
            "--symbol",
            "nearby",
            "--file",
            "../proj/out/a.ts",
        ],
    );
    assert!(def_file(&v).ends_with("lib/b.ts"), "{v}");
    let v = run_in(&cwd, &["definition", "../proj/out/a.ts", "1", "1"]);
    assert!(def_file(&v).ends_with("lib/b.ts"), "{v}");
}

// A marker folder reached only through the spelling of the path (`sub` is
// not a parent of the real file) must not be taken for the project.
#[test]
fn dotdot_spelling_does_not_borrow_a_marker_from_a_side_folder() {
    let tmp = TempDir::new().expect("tempdir");
    let cwd = tmp.path().join("cwd");
    fs::create_dir_all(cwd.join("sub/.git")).expect("marker");
    write(&cwd, "sub/far.ts", "export function decoy() {}\n");
    write(&cwd, "a.ts", "decoy();\n");
    let out = run_in_raw(
        &cwd,
        &["definition", "--symbol", "decoy", "--file", "sub/../a.ts"],
    );
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
}

// Item 2: multi-line imports give the import-only answer.
#[test]
fn multi_line_js_import_gives_the_import_only_answer() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "app.ts",
        "import {\n  chunk,\n  x\n} from \"lodash\";\n\nchunk();\nx();\n",
    );
    for line in [6u32, 7] {
        let v = position(&tmp.path().join("app.ts"), line, 0);
        assert_eq!(v["import_only"].as_bool(), Some(true), "{v}");
        assert_eq!(v["symbol"]["module"].as_str(), Some("lodash"), "{v}");
        assert_eq!(kind(&v), "module", "{v}");
        assert_eq!(def_line(&v), 1, "{v}");
    }
}

#[test]
fn multi_line_python_import_gives_the_import_only_answer() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "app.py",
        "from m import (\n    a,\n    b  # note\n)\n\nb()\na()\n",
    );
    for line in [6u32, 7] {
        let v = position(&tmp.path().join("app.py"), line, 0);
        assert_eq!(v["import_only"].as_bool(), Some(true), "{v}");
        assert_eq!(v["symbol"]["module"].as_str(), Some("m"), "{v}");
        assert_eq!(def_line(&v), 1, "{v}");
    }
}

// Item 3: top-level constants and variables of JS/TS modules.
const CFG_TS: &str = "export const LIMIT = 3;\n\
export let counter = 0;\n\
export var legacy = 1;\n\
const PLAIN = 4;\n\
export { PLAIN };\n\
export const fast = (x: number) => x;\n\
export const { da, db: renamed } = pair();\n\
export const [first, second] = list();\n";

#[test]
fn imported_constants_resolve_to_their_module() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "src/cfg.ts", CFG_TS);
    write(
        tmp.path(),
        "src/app.ts",
        "import { LIMIT, counter, legacy, PLAIN, fast, da, renamed, first } from \"./cfg\";\n",
    );
    let app = tmp.path().join("src/app.ts").display().to_string();
    for (name, line, want) in [
        ("LIMIT", 1u64, "constant"),
        ("counter", 2, "variable"),
        ("legacy", 3, "variable"),
        ("PLAIN", 4, "constant"),
        ("fast", 6, "function"),
        ("da", 7, "constant"),
        ("renamed", 7, "constant"),
        ("first", 8, "constant"),
    ] {
        let v = json_ok(&["definition", "--symbol", name, "--file", &app]);
        assert!(def_file(&v).ends_with("src/cfg.ts"), "{name}: {v}");
        assert_eq!(def_line(&v), line, "{name}: {v}");
        assert_eq!(kind(&v), want, "{name}: {v}");
        assert!(v.get("import_only").is_none(), "{name}: {v}");
    }
}

#[test]
fn imported_constant_resolves_by_position() {
    let (_tmp, v) = ts_pair(
        "src/cfg.ts",
        CFG_TS,
        "import { LIMIT } from \"./cfg\";",
        "LIMIT",
    );
    assert!(def_file(&v).ends_with("src/cfg.ts"), "{v}");
    assert_eq!(def_line(&v), 1, "{v}");
    assert_eq!(kind(&v), "constant", "{v}");
}

#[test]
fn js_module_constant_resolves_in_a_js_file() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "cfg.js",
        "export const LIMIT = 3;\nlet n = 1;\nexport { n };\n",
    );
    write(
        tmp.path(),
        "app.js",
        "import { LIMIT, n } from \"./cfg\";\n",
    );
    let app = tmp.path().join("app.js").display().to_string();
    let v = json_ok(&["definition", "--symbol", "LIMIT", "--file", &app]);
    assert!(def_file(&v).ends_with("cfg.js"), "{v}");
    assert_eq!(kind(&v), "constant", "{v}");
    let v = json_ok(&["definition", "--symbol", "n", "--file", &app]);
    assert!(def_file(&v).ends_with("cfg.js"), "{v}");
    assert_eq!(def_line(&v), 2, "{v}");
}

// A `require` binding is an import, not a definition: the project walk that
// finds the real definition must still run.
#[test]
fn require_binding_is_not_taken_for_the_definition() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(
        tmp.path(),
        "lib/h.js",
        "function helper() {}\nmodule.exports = { helper };\n",
    );
    write(
        tmp.path(),
        "app.js",
        "const { helper } = require(\"./lib/h\");\nhelper();\n",
    );
    let app = tmp.path().join("app.js").display().to_string();
    let v = json_ok(&["definition", "--symbol", "helper", "--file", &app]);
    assert!(def_file(&v).ends_with("lib/h.js"), "{v}");
}

// Item 4: `--workspace=false` stays in the source file.
#[test]
fn workspace_false_does_not_follow_imports() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "src/lib.ts", "export function betaFn() {}\n");
    write(
        tmp.path(),
        "src/app.ts",
        "import { betaFn } from \"./lib\";\n\nbetaFn();\n",
    );
    let app = tmp.path().join("src/app.ts").display().to_string();
    let out = run(&[
        "definition",
        "--symbol",
        "betaFn",
        "--file",
        &app,
        "--workspace=false",
    ]);
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
    let out = run(&["definition", &app, "3", "0", "--workspace=false"]);
    assert!(out.status.success(), "{:?}", out);
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(v["import_only"].as_bool(), Some(true), "{v}");
    // The default still follows the import, and so does an explicit project.
    let v = json_ok(&["definition", "--symbol", "betaFn", "--file", &app]);
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
    let root = tmp.path().display().to_string();
    let v = json_ok(&[
        "definition",
        "--symbol",
        "betaFn",
        "--file",
        &app,
        "--workspace=false",
        "--project",
        &root,
    ]);
    assert!(def_file(&v).ends_with("src/lib.ts"), "{v}");
}

#[test]
fn workspace_false_does_not_follow_python_relative_imports() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "pkg/m.py", "def far():\n    return 1\n");
    write(tmp.path(), "pkg/app.py", "from .m import far\n\nfar()\n");
    let app = tmp.path().join("pkg/app.py").display().to_string();
    let v = json_ok(&["definition", "--symbol", "far", "--file", &app]);
    assert!(def_file(&v).ends_with("pkg/m.py"), "{v}");
    let out = run(&[
        "definition",
        "--symbol",
        "far",
        "--file",
        &app,
        "--workspace=false",
    ]);
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
}

// Item 5: the progress line says what really happens per language.
fn root_line(file: &str, body: &str) -> String {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), file, body);
    let path = tmp.path().join(file).display().to_string();
    let out = run(&[
        "definition",
        "--symbol",
        "here",
        "--file",
        &path,
        "-f",
        "text",
    ]);
    stderr_of(&out)
        .lines()
        .find(|l| l.contains("Cross-file project root"))
        .unwrap_or("")
        .to_string()
}

#[test]
fn progress_line_is_true_per_language() {
    let py = root_line("a.py", "def here():\n    return 1\n");
    assert!(py.contains("never walked"), "{py}");
    assert!(!py.contains("walked only"), "{py}");
    let ts = root_line("a.ts", "export function here() {}\n");
    assert!(
        ts.contains("walked only if the name is not found in the file or its relative imports"),
        "{ts}"
    );
    let rs = root_line("a.rs", "pub fn here() {}\n");
    assert!(
        rs.contains("walked only if the name is not found in the file)"),
        "{rs}"
    );
}

// Item 6: a refused auto-detected root is named in the not-found error.
#[test]
fn refused_root_is_named_in_the_not_found_error_in_every_format() {
    let home = fake_home();
    let a = home.path().join("proj/a.ts").display().to_string();
    for format in ["json", "text", "compact"] {
        let out = with_home(
            home.path(),
            &[
                "definition",
                "--symbol",
                "farAway",
                "--file",
                &a,
                "-f",
                format,
            ],
        );
        assert_eq!(out.status.code(), Some(20), "{format}: {:?}", out);
        let err = stderr_of(&out);
        assert!(err.contains("the home folder"), "{format}: {err}");
        assert!(err.contains("--project"), "{format}: {err}");
    }
    write(home.path(), "proj/c.ts", "farAway();\n");
    let c = home.path().join("proj/c.ts").display().to_string();
    let out = with_home(home.path(), &["definition", &c, "1", "1"]);
    assert!(!out.status.success(), "{:?}", out);
    let err = stderr_of(&out);
    assert!(err.contains("the home folder"), "{err}");
    assert!(err.contains("--project"), "{err}");
}

#[test]
fn ordinary_not_found_does_not_mention_a_refusal() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), "a.ts", "export function here() {}\n");
    let a = tmp.path().join("a.ts").display().to_string();
    let out = run(&["definition", "--symbol", "nowhere", "--file", &a]);
    assert_eq!(out.status.code(), Some(20), "{:?}", out);
    assert!(!stderr_of(&out).contains("--project"), "{:?}", out);
}

// Item 7: the walk skips files that never spell a plain name. For each
// language, a nameless file sorts first, the file that holds the name sorts
// last: the walk must still land on the last one.
#[test]
fn walk_skips_nameless_files_and_finds_the_defining_one() {
    // (extension, defining file body, nameless file body)
    let table: [(&str, &str, &str); 13] = [
        (
            "ts",
            "export function walk_probe_fn() {}\n",
            "export function other() {}\n",
        ),
        (
            "js",
            "function walk_probe_fn() {}\n",
            "function other() {}\n",
        ),
        (
            "php",
            "<?php\nfunction walk_probe_fn() {}\n",
            "<?php\nfunction other() {}\n",
        ),
        ("rb", "def walk_probe_fn\nend\n", "def other\nend\n"),
        (
            "ex",
            "defmodule Z do\n  def walk_probe_fn do\n    1\n  end\nend\n",
            "defmodule Y do\n  def other do\n    1\n  end\nend\n",
        ),
        ("ml", "let walk_probe_fn x = x\n", "let other x = x\n"),
        (
            "lua",
            "function walk_probe_fn()\nend\n",
            "function other()\nend\n",
        ),
        (
            "go",
            "package z\n\nfunc walk_probe_fn() {}\n",
            "package y\n\nfunc other() {}\n",
        ),
        ("rs", "pub fn walk_probe_fn() {}\n", "pub fn other() {}\n"),
        (
            "java",
            "class Z {\n  void walk_probe_fn() {}\n}\n",
            "class Y {\n  void other() {}\n}\n",
        ),
        (
            "c",
            "void walk_probe_fn(void) {}\n",
            "void other(void) {}\n",
        ),
        ("kt", "fun walk_probe_fn() {}\n", "fun other() {}\n"),
        (
            "cs",
            "class Z {\n  void walk_probe_fn() {}\n}\n",
            "class Y {\n  void other() {}\n}\n",
        ),
    ];
    for (ext, defining, nameless) in table {
        let tmp = TempDir::new().expect("tempdir");
        fs::create_dir_all(tmp.path().join(".git")).expect("marker");
        write(tmp.path(), &format!("a_first.{ext}"), nameless);
        write(tmp.path(), &format!("m_query.{ext}"), nameless);
        write(tmp.path(), &format!("z_def.{ext}"), defining);
        let query = tmp
            .path()
            .join(format!("m_query.{ext}"))
            .display()
            .to_string();
        let v = json_ok(&["definition", "--symbol", "walk_probe_fn", "--file", &query]);
        assert!(
            def_file(&v).ends_with(&format!("z_def.{ext}")),
            "{ext}: {v}"
        );
    }
}

// A qualified spelling is never skipped by the name check: it resolves as it
// did before the check existed.
#[test]
fn qualified_names_still_resolve_through_the_walk() {
    // `M.f` (Lua) did not resolve before the name check either, so it is not
    // pinned here.
    let (ext, symbol, defining) = (
        "cpp",
        "Widget::draw",
        "class Widget { void draw(); };\nvoid Widget::draw() {}\n",
    );
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), &format!("a_first.{ext}"), "// nothing\n");
    write(tmp.path(), &format!("m_query.{ext}"), "// nothing\n");
    write(tmp.path(), &format!("z_def.{ext}"), defining);
    let query = tmp
        .path()
        .join(format!("m_query.{ext}"))
        .display()
        .to_string();
    let v = json_ok(&["definition", "--symbol", symbol, "--file", &query]);
    assert!(
        def_file(&v).ends_with(&format!("z_def.{ext}")),
        "{symbol}: {v}"
    );
}

// A same-named module-level variable in an unrelated file that sorts first
// must not beat the real function found by the project walk.
#[test]
fn walk_prefers_the_real_definition_over_a_value_binding() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(
        tmp.path(),
        "a.ts",
        "const widget = 1;\nexport const other = 2;\n",
    );
    write(tmp.path(), "m.ts", "widget();\n");
    write(tmp.path(), "z.ts", "export function widget() {}\n");
    let query = tmp.path().join("m.ts").display().to_string();
    let v = json_ok(&["definition", "--symbol", "widget", "--file", &query]);
    assert!(def_file(&v).ends_with("z.ts"), "{v}");
    assert_eq!(kind(&v), "function", "{v}");
    let v = position(&tmp.path().join("m.ts"), 1, 0);
    assert!(def_file(&v).ends_with("z.ts"), "{v}");
}

// TRDD-8XWHD7JZ: Python imports spread over several lines, with aliases,
// comments, a trailing comma and a backslash continuation, next to one-line
// imports, followed to the local module.
const PY_M: &str = "def far():\n    return 1\n\ndef near():\n    return 2\n\ndef third():\n    return 3\n\ndef fourth():\n    return 4\n\ndef fifth():\n    return 5\n";

const PY_APP: &str = "from .m import (\n    far,  # comment\n    near as n,\n)\nfrom .m import third\nfrom .m import \\\n    fourth, \\\n    fifth as f5\n\nfar()\nn()\nthird()\nfourth()\nf5()\n";

// (bound name in app.py, line of its call in app.py, definition line in m.py)
const PY_CASES: [(&str, u32, u64); 5] = [
    ("far", 10, 1),
    ("n", 11, 4),
    ("third", 12, 7),
    ("fourth", 13, 10),
    ("f5", 14, 13),
];

fn py_fixture(with_marker: bool) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    if with_marker {
        fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    }
    write(tmp.path(), "pkg/m.py", PY_M);
    write(tmp.path(), "pkg/app.py", PY_APP);
    tmp
}

fn check_py_cases(tmp: &TempDir) {
    let app = tmp.path().join("pkg/app.py");
    let app_s = app.display().to_string();
    for (name, call_line, def_line_no) in PY_CASES {
        let v = json_ok(&["definition", "--symbol", name, "--file", &app_s]);
        assert!(def_file(&v).ends_with("pkg/m.py"), "{name}: {v}");
        assert_eq!(def_line(&v), def_line_no, "{name}: {v}");
        assert!(v.get("import_only").is_none(), "{name}: {v}");
        let v = position(&app, call_line, 0);
        assert!(def_file(&v).ends_with("pkg/m.py"), "{name}: {v}");
        assert_eq!(def_line(&v), def_line_no, "{name}: {v}");
        assert!(v.get("import_only").is_none(), "{name}: {v}");
    }
}

#[test]
fn python_multi_line_relative_imports_resolve_without_a_marker() {
    check_py_cases(&py_fixture(false));
}

#[test]
fn python_multi_line_relative_imports_resolve_with_a_marker() {
    check_py_cases(&py_fixture(true));
}

#[test]
fn python_multi_line_import_chain_and_parent_package_resolve() {
    for with_marker in [false, true] {
        let tmp = TempDir::new().expect("tempdir");
        if with_marker {
            fs::create_dir_all(tmp.path().join(".git")).expect("marker");
        }
        write(tmp.path(), "pkg/m.py", PY_M);
        write(tmp.path(), "pkg/m2.py", "from .m import (\n    far\n)\n");
        write(
            tmp.path(),
            "pkg/sub/app.py",
            "from ..m2 import (\n    far,\n)\n\nfar()\n",
        );
        let app = tmp.path().join("pkg/sub/app.py");
        let app_s = app.display().to_string();
        let v = json_ok(&["definition", "--symbol", "far", "--file", &app_s]);
        assert!(def_file(&v).ends_with("pkg/m.py"), "{with_marker}: {v}");
        let v = position(&app, 5, 0);
        assert!(def_file(&v).ends_with("pkg/m.py"), "{with_marker}: {v}");
        assert_eq!(def_line(&v), 1, "{with_marker}: {v}");
    }
}

#[test]
fn python_multi_line_absolute_import_resolves_with_a_marker() {
    let tmp = TempDir::new().expect("tempdir");
    fs::create_dir_all(tmp.path().join(".git")).expect("marker");
    write(tmp.path(), "pkg/m.py", PY_M);
    write(
        tmp.path(),
        "app.py",
        "from pkg.m import (\n    near as n,\n    far,\n)\n\nn()\n",
    );
    let app = tmp.path().join("app.py");
    let v = position(&app, 6, 0);
    assert!(def_file(&v).ends_with("pkg/m.py"), "{v}");
    assert_eq!(def_line(&v), 4, "{v}");
}

// TRDD-8XWHD7JZ follow-up: the statement that binds the name wins; an alias
// of the same original name, or a star import, in an earlier statement must
// not decide the answer.
fn check_explicit_binding_wins(first: &str) {
    for with_marker in [false, true] {
        let tmp = TempDir::new().expect("tempdir");
        if with_marker {
            fs::create_dir_all(tmp.path().join(".git")).expect("marker");
        }
        write(tmp.path(), "pkg/a.py", "def far():\n    return 1\n");
        write(tmp.path(), "pkg/b.py", "# b\ndef far():\n    return 2\n");
        let app_body = format!("{first}from .b import far\n\nfar()\n");
        write(tmp.path(), "pkg/app.py", &app_body);
        let call_line = app_body.lines().count() as u32;
        let app = tmp.path().join("pkg/app.py");
        let app_s = app.display().to_string();
        let ctx = format!("{first:?} marker={with_marker}");
        let v = json_ok(&["definition", "--symbol", "far", "--file", &app_s]);
        assert!(def_file(&v).ends_with("pkg/b.py"), "{ctx}: {v}");
        assert_eq!(def_line(&v), 2, "{ctx}: {v}");
        let v = position(&app, call_line, 0);
        assert!(def_file(&v).ends_with("pkg/b.py"), "{ctx}: {v}");
        assert_eq!(def_line(&v), 2, "{ctx}: {v}");
    }
}

#[test]
fn python_explicit_binding_beats_an_earlier_one_line_alias() {
    check_explicit_binding_wins("from .a import far as f\n");
}

#[test]
fn python_explicit_binding_beats_an_earlier_multi_line_alias() {
    check_explicit_binding_wins("from .a import (\n    far as f,\n)\n");
}

#[test]
fn python_explicit_binding_beats_an_earlier_star_import() {
    check_explicit_binding_wins("from .a import *\n");
}

// With no statement binding the name, a star import still brings it in.
#[test]
fn python_star_import_still_resolves_when_nothing_binds_the_name() {
    for with_marker in [false, true] {
        let tmp = TempDir::new().expect("tempdir");
        if with_marker {
            fs::create_dir_all(tmp.path().join(".git")).expect("marker");
        }
        write(tmp.path(), "pkg/a.py", "def far():\n    return 1\n");
        write(tmp.path(), "pkg/app.py", "from .a import *\n\nfar()\n");
        let app = tmp.path().join("pkg/app.py");
        let app_s = app.display().to_string();
        let v = json_ok(&["definition", "--symbol", "far", "--file", &app_s]);
        assert!(def_file(&v).ends_with("pkg/a.py"), "{with_marker}: {v}");
        let v = position(&app, 3, 0);
        assert!(def_file(&v).ends_with("pkg/a.py"), "{with_marker}: {v}");
    }
}

// The original name of an alias is not bound by that statement.
#[test]
fn python_alias_original_name_is_a_last_resort() {
    for with_marker in [false, true] {
        let tmp = TempDir::new().expect("tempdir");
        if with_marker {
            fs::create_dir_all(tmp.path().join(".git")).expect("marker");
        }
        write(tmp.path(), "pkg/a.py", "def far():\n    return 1\n");
        write(tmp.path(), "pkg/app.py", "from .a import far as f\n\nf()\n");
        let app = tmp.path().join("pkg/app.py");
        let app_s = app.display().to_string();
        let ctx = format!("marker={with_marker}");
        let v = json_ok(&["definition", "--symbol", "f", "--file", &app_s]);
        assert!(def_file(&v).ends_with("pkg/a.py"), "{ctx}: {v}");
        // Go-to-definition on the original name inside the import line.
        let v = position(&app, 1, 15);
        assert!(def_file(&v).ends_with("pkg/a.py"), "{ctx}: {v}");
        assert_eq!(def_line(&v), 1, "{ctx}: {v}");
        let v = json_ok(&["definition", "--symbol", "far", "--file", &app_s]);
        assert!(def_file(&v).ends_with("pkg/a.py"), "{ctx}: {v}");
    }
}

// TRDD-YGYOAYBL: an out-of-range line or column is an error: non-zero exit,
// nothing on stdout, and a message that names the position asked for and the
// real size (the line count, or the byte length of the line).
const OOB_SRC: &str = "def a():\n    return 1\n\nx = a()\n";

fn oob_run(args: &[&str]) -> (Option<i32>, String, String) {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "s.py", OOB_SRC);
    let file = tmp.path().join("s.py").display().to_string();
    let mut all = vec!["definition", file.as_str()];
    all.extend_from_slice(args);
    let out = run(&all);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        stderr_of(&out),
    )
}

// The assertion every case uses. `oob_assertion_rejects_a_success` feeds it a
// success on purpose, so a regression to "exit 0 with an empty result" turns
// these tests red (red proof without touching the production code).
fn assert_oob_error(code: Option<i32>, stdout: &str, stderr: &str, needles: &[&str]) {
    assert_eq!(code, Some(1), "stderr={stderr}");
    assert!(stdout.is_empty(), "stdout must stay empty: {stdout}");
    for needle in needles {
        assert!(stderr.contains(needle), "{needle:?} missing in: {stderr}");
    }
}

#[test]
fn out_of_range_lines_exit_1_and_name_the_line_and_the_line_count() {
    for (line, needles) in [
        ("9999", ["line 9999 out of range", "file has 4 lines"]),
        ("5", ["line 5 out of range", "file has 4 lines"]),
        ("0", ["line 0 out of range", "file has 4 lines"]),
    ] {
        for format in ["json", "text"] {
            let (code, stdout, stderr) = oob_run(&[line, "0", "-f", format]);
            assert_oob_error(code, &stdout, &stderr, &needles);
        }
    }
}

#[test]
fn a_column_past_the_end_of_the_line_exits_1_and_names_column_line_and_length() {
    // Line 4 is `x = a()`: 7 bytes. Column 8 is past the end; an empty line
    // (3) allows column 0 only.
    let (code, stdout, stderr) = oob_run(&["4", "8"]);
    assert_oob_error(
        code,
        &stdout,
        &stderr,
        &["column 8 out of range on line 4", "line has 7 bytes"],
    );
    let (code, stdout, stderr) = oob_run(&["3", "5"]);
    assert_oob_error(
        code,
        &stdout,
        &stderr,
        &["column 5 out of range on line 3", "line has 0 bytes"],
    );
}

// In range but on no identifier (the end of a line, punctuation, an empty
// line): also an error, with the other message: nothing is named there.
#[test]
fn an_in_range_position_on_no_identifier_exits_1_with_an_unresolved_message() {
    // Pinned: exit 1 and "not an out-of-range error". The wording after that
    // ("unresolved at ...") is not pinned, so a clearer message can replace it.
    for (line, col) in [("4", "7"), ("4", "6"), ("3", "0")] {
        let (code, stdout, stderr) = oob_run(&[line, col]);
        assert_oob_error(code, &stdout, &stderr, &[]);
        assert!(!stderr.contains("out of range"), "{line}:{col}: {stderr}");
    }
}

// Control: the same file with a position on `a` answers, exit 0.
#[test]
fn the_same_file_with_a_valid_position_exits_0() {
    let (code, stdout, _) = oob_run(&["4", "4"]);
    assert_eq!(code, Some(0));
    assert!(stdout.contains("\"definition\""), "{stdout}");
}

#[test]
#[should_panic(expected = "stderr=")]
fn oob_assertion_rejects_a_success() {
    // What a regression looks like: exit 0, empty result.
    assert_oob_error(Some(0), "", "", &["line 9999 out of range"]);
}
