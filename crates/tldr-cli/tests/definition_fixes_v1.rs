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
