//! reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): `tldr reaching-defs` on Elixir and OCaml
//! reported called names (`Enum.map`, `List.length`, `Printf.printf`, `helper(n)`) and the
//! bindings of `case`, `fn` / `fun`, `match` and tuple patterns as uninitialized, because the
//! report-time filter (`dfg/report_filter.rs`) did not run for either language.
//!
//! Per language: a NEGATIVE fixture (every reported name is a false alarm, so the report must be
//! empty) and a POSITIVE fixture (names that are genuinely never bound must still be reported:
//! a bare undefined name, a guard operand, an Elixir `cond` condition). Every fixture is an
//! inline temp-folder file; every test runs the `tldr` binary cargo built for this run. All
//! assertions are on SETS: the order of the report rows varies between runs.

use assert_cmd::Command;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn run_json(args: &[&str]) -> Value {
    let mut full: Vec<&str> = args.to_vec();
    full.extend(["--format", "json"]);
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .args(&full)
        .output()
        .expect("failed to execute tldr");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(
        out.status.code().unwrap_or(-1),
        0,
        "`tldr {}` failed: stdout={stdout}",
        full.join(" ")
    );
    serde_json::from_str(&stdout).expect("JSON output")
}

/// The names of every uninitialized use `reaching-defs` reports for `function` in a temp file
/// `name` holding `source`.
fn reported(name: &str, source: &str, function: &str) -> BTreeSet<String> {
    let d = TempDir::new().expect("tempdir");
    let path = d.path().join(name);
    fs::write(&path, source).expect("write fixture");
    let file = Path::new(&path).display().to_string();
    let v = run_json(&["reaching-defs", &file, function]);
    let rows = v["uninitialized"].as_array().expect("uninitialized array");
    rows.iter()
        .map(|u| u["var"].as_str().unwrap_or("").to_string())
        .collect()
}

fn assert_nothing_reported(name: &str, source: &str, function: &str) {
    let got = reported(name, source, function);
    assert!(
        got.is_empty(),
        "false alarms still reported in {name}::{function}: {got:?}"
    );
}

fn assert_still_reported(name: &str, source: &str, function: &str, expected: &[&str]) {
    let got = reported(name, source, function);
    let missing: Vec<&&str> = expected.iter().filter(|e| !got.contains(**e)).collect();
    assert!(
        missing.is_empty(),
        "genuinely unbound names no longer reported in {name}::{function}: {missing:?} (reported: {got:?})"
    );
}

const ELIXIR_NEGATIVE: &str = r#"defmodule Shapes do
  def helper(v), do: v

  def run(xs) do
    ys = Enum.map(xs, fn x -> x * 2 end)
    n = List.length(ys)
    m = helper(n)
    {a, b} = {n, m}
    f = fn {p, q} -> p + q end
    s = f.({a, b})
    case ys do
      [h | _] -> h + a + b + s
      other when is_list(other) -> length(other)
    end
  end
end
"#;

const ELIXIR_POSITIVE: &str = r#"defmodule Pos do
  def bad(xs) do
    total = xs
    total + nothere
  end

  def guarded(xs) do
    case xs do
      y when y > limit -> y
      _ -> 0
    end
  end

  def worse(xs) do
    cond do
      undefined_cond > 0 -> xs
      true -> missing_tail
    end
  end
end
"#;

const OCAML_NEGATIVE: &str = r#"let helper v = v

let run xs =
  let n = List.length xs in
  Printf.printf "%d" n;
  let m = helper n in
  let (a, b) = (n, m) in
  let f = fun (p, q) -> p + q in
  let s = f (a, b) in
  match xs with
  | h :: _ -> h + a + b + s
  | other -> List.length other
"#;

const OCAML_POSITIVE: &str = r#"let bad xs =
  let total = List.length xs in
  total + nothere

let guarded xs =
  match xs with
  | y when y > limit -> y
  | _ -> 0
"#;

#[test]
fn elixir_called_names_and_pattern_bindings_are_not_reported() {
    assert_nothing_reported("shapes.ex", ELIXIR_NEGATIVE, "run");
}

#[test]
fn elixir_unbound_names_are_still_reported() {
    assert_still_reported("pos.ex", ELIXIR_POSITIVE, "bad", &["nothere"]);
    assert_still_reported("pos.ex", ELIXIR_POSITIVE, "guarded", &["limit"]);
    assert_still_reported(
        "pos.ex",
        ELIXIR_POSITIVE,
        "worse",
        &["undefined_cond", "missing_tail"],
    );
}

#[test]
fn ocaml_called_names_and_pattern_bindings_are_not_reported() {
    assert_nothing_reported("shapes.ml", OCAML_NEGATIVE, "run");
}

#[test]
fn ocaml_unbound_names_are_still_reported() {
    assert_still_reported("pos.ml", OCAML_POSITIVE, "bad", &["nothere"]);
    assert_still_reported("pos.ml", OCAML_POSITIVE, "guarded", &["limit"]);
}
