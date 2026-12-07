//! TRDD-EU2KD3SR: `tldr diff` on OCaml interface files (`.mli`).
//!
//! Before the fix an `.mli` was parsed with the implementation grammar, where `val` is
//! not an item: `tldr diff one.ml one.mli` reported `read` as deleted, and
//! `tldr diff a.mli b.mli` reported token rows (`:`, `'`, `>`, `val`, `close`) in place
//! of one deleted declaration. Each test pins an exact change list, as
//! `<change_type>:<node_kind>:<name>` rows in the order the report gives them.
//!
//! Decisions pinned here:
//! - A `val` pairs with the `let` of the same name. The two texts always differ (one has a
//!   body, the other a signature), so the pair is one `update`, never a delete or insert.
//! - A pair is never silent: an empty list for differing bytes would fall back to token
//!   rows.
//! - A name inside a nested module is qualified (`M.f`), so it cannot meet a top-level `f`.
//! - In an interface pair a `move` means the relative order changed, not that a line shifted.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn tldr() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

fn put(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// Run `tldr diff a b -g <g>` and return the JSON report; the command must exit 0.
fn diff_at(a: &str, b: &str, granularity: &str, extra: &[&str]) -> Value {
    let out = tldr()
        .args(["diff", a, b, "-g", granularity, "--format", "json"])
        .args(extra)
        .output()
        .expect("spawn tldr");
    assert!(
        out.status.success(),
        "diff -g {granularity} {a} {b} exited {:?}: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("diff prints JSON")
}

fn rows(report: &Value) -> Vec<String> {
    report["changes"]
        .as_array()
        .expect("changes array")
        .iter()
        .map(|c| {
            format!(
                "{}:{}:{}",
                c["change_type"].as_str().unwrap_or("?"),
                c["node_kind"].as_str().unwrap_or("?"),
                c["name"].as_str().unwrap_or("?")
            )
        })
        .collect()
}

/// Diff two inline files named `a_name` and `b_name` at the default (function) level.
fn pair(a_name: &str, a_src: &str, b_name: &str, b_src: &str) -> Value {
    let d = TempDir::new().expect("tempdir");
    let a = put(d.path(), a_name, a_src);
    let b = put(d.path(), b_name, b_src);
    diff_at(&a, &b, "function", &[])
}

fn assert_no_fallback(report: &Value) {
    assert!(
        report["fallback_granularity"].is_null(),
        "no token or line fallback expected: {report}"
    );
}

#[test]
fn val_pairs_with_let_of_the_same_name() {
    let r = pair(
        "one.ml",
        "let read path = path\n",
        "one.mli",
        "val read : string -> string\n",
    );
    assert_eq!(rows(&r), ["update:function:read"], "{r}");
    assert_no_fallback(&r);
    assert_eq!(r["identical"], false);
}

#[test]
fn val_pairs_with_a_let_that_has_no_parameter() {
    let r = pair("x.ml", "let x = 5\n", "x.mli", "val x : int\n");
    assert_eq!(rows(&r), ["update:function:x"], "{r}");
    assert_no_fallback(&r);
}

#[test]
fn let_without_val_is_a_delete_and_val_without_let_is_an_insert() {
    let r = pair(
        "m.ml",
        "let read path = path\nlet helper x = x\n",
        "m.mli",
        "val read : string -> string\nval extra : int\n",
    );
    assert_eq!(
        rows(&r),
        [
            "delete:function:helper",
            "update:function:read",
            "insert:function:extra"
        ],
        "{r}"
    );
    assert_no_fallback(&r);
}

#[test]
fn mli_against_ml_in_either_order_pairs_the_same_names() {
    let r = pair(
        "one.mli",
        "val read : string -> string\n",
        "one.ml",
        "let read path = path\n",
    );
    assert_eq!(rows(&r), ["update:function:read"], "{r}");
    assert_no_fallback(&r);
}

#[test]
fn mli_against_mli_removed_val_is_one_delete() {
    let a = "val read : string -> string\nval close : int -> unit\n";
    let b = "val read : string -> string\n";
    let r = pair("a.mli", a, "b.mli", b);
    assert_eq!(rows(&r), ["delete:function:close"], "{r}");
    assert_no_fallback(&r);
    assert_eq!(r["summary"]["total_changes"], 1);
}

#[test]
fn mli_against_mli_val_removed_from_the_middle_is_one_delete_and_no_move() {
    let a = "val one : int\nval two : string\nval three : bool\n";
    let b = "val one : int\nval three : bool\n";
    let r = pair("a.mli", a, "b.mli", b);
    assert_eq!(rows(&r), ["delete:function:two"], "{r}");
}

#[test]
fn mli_against_mli_added_val_is_one_insert() {
    let a = "val read : string -> string\n";
    let b = "val close : int -> unit\nval read : string -> string\n";
    let r = pair("a.mli", a, "b.mli", b);
    assert_eq!(rows(&r), ["insert:function:close"], "{r}");
    assert_no_fallback(&r);
}

#[test]
fn mli_against_mli_changed_signature_is_one_update_of_that_name() {
    let r = pair(
        "a.mli",
        "val read : string -> string\nval keep : int\n",
        "b.mli",
        "val read : string -> int\nval keep : int\n",
    );
    assert_eq!(rows(&r), ["update:function:read"], "{r}");
    assert_no_fallback(&r);
}

#[test]
fn mli_against_mli_renamed_val_is_one_rename() {
    let r = pair(
        "a.mli",
        "val read : string -> string\n",
        "b.mli",
        "val load : string -> string\n",
    );
    assert_eq!(rows(&r), ["rename:function:read"], "{r}");
    assert_eq!(r["changes"][0]["new_text"], "load");
}

#[test]
fn mli_against_mli_unrelated_remove_and_add_is_not_a_rename() {
    let r = pair(
        "a.mli",
        "val read : string -> string\n",
        "b.mli",
        "val close : int -> unit\n",
    );
    assert_eq!(
        rows(&r),
        ["delete:function:read", "insert:function:close"],
        "{r}"
    );
}

#[test]
fn mli_against_mli_swapped_order_is_one_move() {
    let a = "val one : int\nval two : string\nval three : bool\n";
    let b = "val two : string\nval one : int\nval three : bool\n";
    let r = pair("a.mli", a, "b.mli", b);
    let got = rows(&r);
    assert_eq!(got.len(), 1, "{r}");
    assert!(
        got[0] == "move:function:one" || got[0] == "move:function:two",
        "{r}"
    );
}

#[test]
fn mli_declaration_kinds_are_one_named_node_each() {
    let a = "type t = int\nexception Boom of string\nexternal now : unit -> float = \"caml_now\"\nmodule type S = sig val f : int end\nmodule M : sig val g : int end\nval top : int\n";
    let b = "val top : int\n";
    let r = pair("a.mli", a, "b.mli", b);
    assert_eq!(
        rows(&r),
        [
            "delete:class:t",
            "delete:class:Boom",
            "delete:function:now",
            "delete:class:S",
            "delete:function:S.f",
            "delete:class:M",
            "delete:function:M.g"
        ],
        "{r}"
    );
    assert_no_fallback(&r);
}

#[test]
fn mli_type_with_and_is_one_node_per_binding() {
    let r = pair("a.mli", "type a = X\nand b = Y\n", "b.mli", "type a = X\n");
    assert_eq!(rows(&r), ["delete:class:b"], "{r}");
}

#[test]
fn mli_type_and_val_of_the_same_name_do_not_pair() {
    let r = pair(
        "a.mli",
        "type name = string\nval name : int -> string\n",
        "b.mli",
        "val name : int -> string\n",
    );
    assert_eq!(rows(&r), ["delete:class:name"], "{r}");
}

#[test]
fn nested_modules_pair_ml_struct_with_mli_sig() {
    let ml =
        "let f x = x\nmodule M = struct\n  let f x = x\n  let hidden x = x\nend\nlet top x = x\n";
    let mli = "module M : sig\n  val f : int -> int\nend\nval top : int -> int\n";
    let r = pair("m.ml", ml, "m.mli", mli);
    assert_eq!(
        rows(&r),
        [
            "delete:function:f",
            "delete:function:M.hidden",
            "update:function:M.f",
            "update:function:top"
        ],
        "{r}"
    );
    assert_no_fallback(&r);
}

#[test]
fn nested_modules_in_mli_against_mli() {
    let a = "module M : sig\n  val f : int\n  val g : int\nend\n";
    let b = "module M : sig\n  val f : int\nend\n";
    let r = pair("a.mli", a, "b.mli", b);
    assert_eq!(rows(&r), ["delete:function:M.g"], "{r}");
}

#[test]
fn every_function_level_granularity_names_declarations() {
    let d = TempDir::new().expect("tempdir");
    let ml = put(d.path(), "m.ml", "let read path = path\nlet helper x = x\n");
    let mli = put(d.path(), "m.mli", "val read : string -> string\n");
    let a = put(
        d.path(),
        "a.mli",
        "val read : string -> string\nval close : int -> unit\n",
    );
    let b = put(d.path(), "b.mli", "val read : string -> string\n");
    for g in ["function", "statement", "class"] {
        let r = diff_at(&ml, &mli, g, &[]);
        assert_eq!(
            rows(&r),
            ["delete:function:helper", "update:function:read"],
            "-g {g}: {r}"
        );
        assert_no_fallback(&r);
        let r = diff_at(&a, &b, g, &[]);
        assert_eq!(rows(&r), ["delete:function:close"], "-g {g}: {r}");
        assert_no_fallback(&r);
    }
}

#[test]
fn token_and_expression_granularities_run_on_interface_files() {
    let d = TempDir::new().expect("tempdir");
    let ml = put(d.path(), "m.ml", "let read path = path\n");
    let mli = put(d.path(), "m.mli", "val read : string -> string\n");
    let a = put(
        d.path(),
        "a.mli",
        "val read : string -> string\nval close : int -> unit\n",
    );
    let b = put(d.path(), "b.mli", "val read : string -> string\n");
    for g in ["token", "expression"] {
        for (x, y) in [(&ml, &mli), (&a, &b)] {
            let r = diff_at(x, y, g, &[]);
            assert_eq!(r["identical"], false, "-g {g}: {r}");
            assert!(!rows(&r).is_empty(), "-g {g}: {r}");
        }
    }
}

#[test]
fn directory_granularities_run_on_interface_files() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "a/m.mli",
        "val read : string -> string\nval close : int -> unit\n",
    );
    put(d.path(), "b/m.mli", "val read : string -> string\n");
    let a = d.path().join("a").display().to_string();
    let b = d.path().join("b").display().to_string();
    for g in ["file", "module", "architecture", "class"] {
        let r = diff_at(&a, &b, g, &[]);
        assert_eq!(r["identical"], false, "-g {g}: {r}");
    }
}

#[test]
fn comment_only_change_in_an_mli_is_identical_under_semantic_only() {
    let d = TempDir::new().expect("tempdir");
    let a = put(d.path(), "a.mli", "val read : string -> string\n");
    let b = put(
        d.path(),
        "b.mli",
        "(* reads a file *)\nval read : string -> string\n",
    );
    let r = diff_at(&a, &b, "function", &["--semantic-only"]);
    assert_eq!(r["identical"], true, "{r}");
}

#[test]
fn ml_bindings_that_declare_no_name_are_not_deletes() {
    let r = pair(
        "m.ml",
        "let read path = path\nlet _ = print_string \"x\"\nlet () = ()\nlet (a, b) = (1, 2)\n",
        "m.mli",
        "val read : string -> string\n",
    );
    assert_eq!(rows(&r), ["update:function:read"], "{r}");
}

#[test]
fn mli_class_include_and_open_are_declarations_not_a_whitespace_fallback() {
    let a =
        "open Foo\ninclude S\nclass c : object end\nclass type ct = object end\nval top : int\n";
    let b = "val top : int\n";
    let r = pair("a.mli", a, "b.mli", b);
    assert_eq!(
        rows(&r),
        [
            "delete:class:open Foo",
            "delete:class:include S",
            "delete:class:c",
            "delete:class:ct"
        ],
        "{r}"
    );
    assert_no_fallback(&r);
    let changed = pair(
        "a.mli",
        "class c : object end\n",
        "b.mli",
        "class c : object method m : int end\n",
    );
    assert_eq!(rows(&changed), ["update:class:c"], "{changed}");
}

#[test]
fn mli_change_touching_only_include_or_external_is_not_a_whitespace_fallback() {
    let r = pair(
        "a.mli",
        "include S\nexternal now : unit -> float = \"caml_now\"\n",
        "b.mli",
        "include T\nexternal now : unit -> int = \"caml_now\"\n",
    );
    assert_eq!(
        rows(&r),
        [
            "delete:class:include S",
            "update:function:now",
            "insert:class:include T"
        ],
        "{r}"
    );
    assert_no_fallback(&r);
}

#[test]
fn ml_against_ml_is_unchanged() {
    // The implementation-only path: a function with a body of its own pairs by name.
    let r = pair(
        "a.ml",
        "let read path =\n  path\nlet other x = x\n",
        "b.ml",
        "let read path =\n  path ^ \"x\"\nlet other x = x\n",
    );
    assert_eq!(rows(&r), ["update:function:read"], "{r}");
}
