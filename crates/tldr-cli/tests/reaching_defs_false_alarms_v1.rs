//! reaching-defs-false-alarms-v1 (TRDD-OWNND9E0, report-only rework): `tldr reaching-defs`
//! reported names that are not local variables as `severity: definite` / `possible`
//! uninitialized: imported modules, path segments, keyword-argument names, lambda and closure
//! parameters, loop, catch, `except as` and `if let` variables, destructured names. The
//! uninitialized rows are filtered at report time (`dfg/report_filter.rs`); the extractor, and so
//! slices, chops, SSA, taint and the dead-store report, are untouched.
//!
//! Per language: a NEGATIVE fixture (a function full of false-alarm shapes: the reported names
//! must be a subset of the few builtins the grammar cannot tell from an undefined name) and a
//! POSITIVE fixture (a genuinely unassigned local, a loop-carried use before its assignment, a
//! name assigned on one branch only, and a never-assigned `nothook()` / `nothook2.x()`: all must
//! still be reported; the never-assigned ones as `definite`, `y` and `lc` with any severity,
//! because HEAD reports the loop-carried use as `possible`). Every fixture is an inline temp-folder
//! file; every test runs the `tldr` binary cargo built for this run. All assertions are on
//! SETS: the order of the report rows varies between runs.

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

fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// `(variable, line, severity)` of every uninitialized use `reaching-defs` reports.
fn uninitialized(file: &str, function: &str) -> Vec<(String, u64, String)> {
    let v = run_json(&["reaching-defs", file, function]);
    let rows = v["uninitialized"].as_array().expect("uninitialized array");
    assert_eq!(
        v["stats"]["uninitialized_count"].as_u64(),
        Some(rows.len() as u64),
        "stats.uninitialized_count must equal the number of rows"
    );
    rows.iter()
        .map(|u| {
            (
                u["var"]
                    .as_str()
                    .unwrap_or("")
                    .trim_start_matches('$')
                    .to_string(),
                u["line"].as_u64().unwrap_or(0),
                u["severity"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn definite_for(name: &str, source: &str, function: &str) -> BTreeSet<String> {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), name, source);
    uninitialized(&file, function)
        .into_iter()
        .filter(|u| u.2 == "definite")
        .map(|u| u.0)
        .collect()
}

/// The names of the false-alarm fixture that are still reported (any severity) must all be in
/// `allowed`: the builtins and globals the grammar cannot tell from an undefined name.
fn assert_only_known_names_remain(name: &str, source: &str, function: &str, allowed: &[&str]) {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), name, source);
    let reported: BTreeSet<String> = uninitialized(&file, function)
        .into_iter()
        .map(|u| u.0)
        .collect();
    let allowed: BTreeSet<String> = allowed.iter().map(|s| s.to_string()).collect();
    let unexpected: Vec<&String> = reported.difference(&allowed).collect();
    assert!(
        unexpected.is_empty(),
        "false alarms still reported in {name}: {unexpected:?} (reported: {reported:?})"
    );
}

/// The genuinely unassigned names of the positive fixture must still be reported: `y` (one
/// branch) and `lc` (loop-carried use before its assignment) with severity `possible` or
/// `definite` (HEAD reports them as `possible`; which of the two is not asserted), and
/// `nothook` / `nothook2` (never assigned, only called or used as a member object) and
/// `never_assigned` as `definite`. `expected` lists `name=severity`; the severity of `y` and
/// `lc` in it is ignored.
fn assert_real_uninitialized_still_reported(
    name: &str,
    source: &str,
    function: &str,
    expected: &[&str],
) {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), name, source);
    let of_interest = ["y", "lc", "nothook", "nothook2", "never_assigned"];
    let any_severity = ["y", "lc"];
    let got: BTreeSet<String> = uninitialized(&file, function)
        .into_iter()
        .filter(|u| of_interest.contains(&u.0.as_str()))
        .map(|u| {
            if any_severity.contains(&u.0.as_str()) {
                assert!(
                    matches!(u.2.as_str(), "possible" | "definite"),
                    "severity of {} must be possible or definite, got {}",
                    u.0,
                    u.2
                );
                format!("{}=reported", u.0)
            } else {
                format!("{}={}", u.0, u.2)
            }
        })
        .collect();
    let expected: BTreeSet<String> = expected
        .iter()
        .map(|s| {
            let (n, sev) = s.split_once('=').expect("name=severity");
            if any_severity.contains(&n) {
                format!("{n}=reported")
            } else {
                format!("{n}={sev}")
            }
        })
        .collect();
    assert_eq!(got, expected, "real uninitialized uses in {name}");
}

macro_rules! language_tests {
    ($($module:ident: $neg_file:expr, $neg_fn:expr, $neg:expr, $allowed:expr, $pos_file:expr, $pos_fn:expr, $pos:expr, $expected:expr;)*) => {
        $(
            mod $module {
                use super::*;

                #[test]
                fn false_alarms_are_gone_and_only_known_builtins_remain() {
                    assert_only_known_names_remain($neg_file, $neg, $neg_fn, $allowed);
                }

                #[test]
                fn genuinely_unassigned_locals_are_still_reported() {
                    assert_real_uninitialized_still_reported($pos_file, $pos, $pos_fn, $expected);
                }
            }
        )*
    };
}

language_tests! {
    python: "neg.py", "f", r####"import os
import sys
from collections import OrderedDict
CONST = 3

def helper(x):
    return x

def f(a):
    p = os.path.join("a", "b")
    n = len(p)
    print(n, sys.argv)
    d = OrderedDict()
    k = helper(a)
    z = dict(key=1, other=CONST)
    for i in range(3):
        n += i
    try:
        pass
    except ValueError as e:
        print(e)
    g = lambda q: q + 1
    h = [w for w in range(3)]
    (m1, m2) = (1, 2)
    return g(k) + m1 + m2
"####, &["dict", "len", "print", "range"], "pos.py", "f", r####"def f(c, n):
    if c:
        y = 1
    for i in range(n):
        print(lc)
        lc = i
    nothook()
    nothook2.x()
    return y + never_assigned
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    rust: "neg.rs", "f", r####"use std::fs;
enum Kind { A, B }
const LIMIT: usize = 3;
fn helper(x: i32) -> i32 { x }
struct S { v: i32 }
impl S {
    fn f(&self, a: i32) -> i32 {
        let s = String::new();
        let d = std::fs::read("x");
        let k = Kind::A;
        let c = Self::g(a);
        let l = LIMIT;
        let h = helper(a);
        let cl = |q: i32| q + 1;
        let (m1, m2) = (1, 2);
        let t = fs::read("y");
        let n = self.v;
        match k { Kind::A => 1, Kind::B => 2 };
        let o = Some(3);
        if let Some(z) = o { println!("{}", z); }
        let v = vec![1];
        println!("{}", s.len() + n as usize + l);
        cl(h) + m1 + m2 + c
    }
    fn g(a: i32) -> i32 { a }
}
"####, &["Some"], "pos.rs", "f", r####"fn f(c: bool, n: i32) -> i32 {
    if c {
        y = 1;
    }
    let mut i = 0;
    while i < n {
        use_it(lc);
        lc = i;
        i += 1;
    }
    nothook();
    nothook2.x();
    y + never_assigned
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    go: "neg.go", "F", r####"package main

import "fmt"

type C struct { owners R }
type R struct{}
func (r R) Find() {}
const Limit = 3
func helper(x int) int { return x }

func (c *C) F(a int) int {
	c.owners.Find()
	fmt.Println(a)
	h := helper(a)
	n := len("abc")
	for i, v := range []int{1} {
		n += i + v
	}
	f := func(q int) int { return q + 1 }
	return f(h) + n + Limit
}
"####, &["len"], "pos.go", "G", r####"package main

func G(c bool, n int) int {
	if c {
		y = 1
	}
	for i := 0; i < n; i++ {
		use(lc)
		lc = i
	}
	nothook()
	nothook2.x()
	return y + never_assigned
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    javascript: "neg.js", "f", r####"const fs = require("fs");
import path from "path";
const LIMIT = 3;
function helper(x) { return x; }
class K {
  f(a) {
    const p = path.join("a", "b");
    const n = fs.readFileSync(p).length;
    console.log(n, LIMIT, this.v);
    for (let i = 0; i < n; i++) { n2 = i; }
    for (const k of [1,2]) { helper(k); }
    for (const k2 in {a:1}) { helper(k2); }
    try { helper(a); } catch (err) { console.log(err); }
    const g = (q) => q + 1;
    const h = function (r) { return r; };
    const { u, w: ww } = a;
    const [m1, m2] = a;
    const o = { key: 1, [a]: 2 };
    return g(helper(a)) + h(1) + u + ww + m1 + m2 + o.key + Math.max(1, 2) + parseInt("1");
  }
}
"####, &["Math", "console", "parseInt"], "pos.js", "f", r####"function f(c, n) {
  if (c) {
    y = 1;
  }
  for (let i = 0; i < n; i++) {
    use(lc);
    lc = i;
  }
  nothook();
  nothook2.x();
  return y + never_assigned;
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    typescript: "neg.ts", "f", r####"import * as fs from "fs";
import { join } from "path";
const LIMIT = 3;
function helper(x: number): number { return x; }
class K {
  v: number = 1;
  f(a: number): number {
    const p = join("a", "b");
    const n = fs.readFileSync(p).length;
    console.log(n, LIMIT, this.v);
    for (let i = 0; i < n; i++) { helper(i); }
    try { helper(a); } catch (err) { console.log(err); }
    const g = (q: number) => q + 1;
    const { u, w: ww } = { u: 1, w: 2 };
    const [m1, m2] = [1, 2];
    return g(helper(a)) + u + ww + m1 + m2 + Math.max(1, 2);
  }
}
"####, &["Math", "console"], "pos.ts", "f", r####"function f(c: boolean, n: number): number {
  if (c) {
    y = 1;
  }
  for (let i = 0; i < n; i++) {
    use(lc);
    lc = i;
  }
  nothook();
  nothook2.x();
  return y + never_assigned;
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    java: "neg.java", "f", r####"import java.util.List;
import java.util.ArrayList;
class K {
  private int v;
  static final int LIMIT = 3;
  int helper(int x) { return x; }
  int f(int a) {
    List<Integer> l = new ArrayList<>();
    int n = Math.max(a, 2);
    System.out.println(n + LIMIT + this.v + v);
    for (int i = 0; i < n; i++) { l.add(i); }
    for (int e : l) { helper(e); }
    try { helper(a); } catch (Exception ex) { System.out.println(ex); }
    java.util.function.Function<Integer,Integer> g = q -> q + 1;
    return g.apply(helper(a)) + Integer.parseInt("1");
  }
}
"####, &["Integer", "Math", "System"], "pos.java", "f", r####"class K {
  int f(boolean c, int n) {
    if (c) {
      y = 1;
    }
    for (int i = 0; i < n; i++) {
      use(lc);
      lc = i;
    }
    nothook2.x();
    return y + never_assigned;
  }
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "y=possible"];
    c: "neg.c", "f", r####"#include <stdio.h>
#define LIMIT 3
int helper(int x) { return x; }
int f(int a) {
  int n = helper(a);
  printf("%d", n + LIMIT);
  for (int i = 0; i < n; i++) { helper(i); }
  struct S { int v; } s;
  s.v = 1;
  return n + s.v + sizeof(int);
}
"####, &["printf"], "pos.c", "f", r####"int f(int c, int n) {
  if (c) {
    y = 1;
  }
  for (int i = 0; i < n; i++) {
    use(lc);
    lc = i;
  }
  nothook();
  return y + never_assigned;
}
"####, &["lc=possible", "never_assigned=definite", "nothook=definite", "y=possible"];
    cpp: "neg.cpp", "f", r####"#include <iostream>
#include <vector>
const int LIMIT = 3;
int helper(int x) { return x; }
int f(int a) {
  std::vector<int> l;
  int n = std::max(a, 2);
  std::cout << n + LIMIT << std::endl;
  for (int i = 0; i < n; i++) { l.push_back(i); }
  for (auto e : l) { helper(e); }
  auto g = [](int q) { return q + 1; };
  return g(helper(a)) + n;
}
"####, &[], "pos.cpp", "f", r####"int f(int c, int n) {
  if (c) {
    y = 1;
  }
  for (int i = 0; i < n; i++) {
    use(lc);
    lc = i;
  }
  nothook();
  return y + never_assigned;
}
"####, &["lc=possible", "never_assigned=definite", "nothook=definite", "y=possible"];
    csharp: "neg.cs", "F", r####"using System;
using System.Collections.Generic;
class K {
  int v;
  const int LIMIT = 3;
  int Helper(int x) { return x; }
  int F(int a) {
    var l = new List<int>();
    int n = Math.Max(a, 2);
    Console.WriteLine(n + LIMIT + this.v + v);
    for (int i = 0; i < n; i++) { l.Add(i); }
    foreach (var e in l) { Helper(e); }
    try { Helper(a); } catch (Exception ex) { Console.WriteLine(ex); }
    Func<int,int> g = q => q + 1;
    return g(Helper(a)) + int.Parse("1");
  }
}
"####, &["Console"], "pos.cs", "F", r####"class K {
  int F(bool c, int n) {
    if (c) {
      y = 1;
    }
    for (int i = 0; i < n; i++) {
      Use(lc);
      lc = i;
    }
    nothook();
    nothook2.X();
    return y + never_assigned;
  }
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    ruby: "neg.rb", "f", r####"require 'json'
LIMIT = 3
def helper(x)
  x
end
def f(a)
  n = JSON.parse("1")
  puts n
  [1, 2].each { |q| helper(q) }
  for i in 1..3 do helper(i) end
  begin
    helper(a)
  rescue StandardError => e
    puts e
  end
  m1, m2 = 1, 2
  helper(key: a, other: LIMIT)
  n + m1 + m2 + @v.to_i + self.class.name.size
end
"####, &[], "pos.rb", "f", r####"def f(c, n)
  if c
    y = 1
  end
  for i in 1..n do
    use(lc)
    lc = i
  end
  nothook2.x
  y + never_assigned
end
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite"];
    php: "neg.php", "f", r####"<?php
use Foo\Bar;
const LIMIT = 3;
function helper($x) { return $x; }
class K {
  public $v;
  function f($a) {
    $n = Bar::make($a);
    $m = strlen("x") + LIMIT + $this->v;
    foreach ([1,2] as $k => $val) { helper($val); }
    try { helper($a); } catch (Exception $e) { echo $e; }
    $g = function ($q) { return $q + 1; };
    [$m1, $m2] = [1, 2];
    return $g(helper($a)) + $n + $m + $m1 + $m2;
  }
}
"####, &[], "pos.php", "f", r####"<?php
function f($c, $n) {
  if ($c) {
    $y = 1;
  }
  for ($i = 0; $i < $n; $i++) {
    use($lc);
    $lc = $i;
  }
  $nothook();
  $nothook2->x();
  return $y + $never_assigned;
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    kotlin: "neg.kt", "f", r####"import kotlin.math.max
const val LIMIT = 3
fun helper(x: Int): Int = x
class K {
  val v = 1
  fun f(a: Int): Int {
    val n = max(a, 2)
    println(n + LIMIT + this.v + v)
    for (i in 0..n) { helper(i) }
    try { helper(a) } catch (e: Exception) { println(e) }
    val g = { q: Int -> q + 1 }
    val (m1, m2) = Pair(1, 2)
    return g(helper(a)) + m1 + m2 + Math.abs(1)
  }
}
"####, &["Math", "Pair", "println"], "pos.kt", "f", r####"fun f(c: Boolean, n: Int): Int {
    if (c) {
        y = 1
    }
    var i = 0
    while (i < n) {
        use(lc)
        lc = i
        i += 1
    }
    nothook()
    nothook2.x()
    return y + never_assigned
}
"####, &["lc=definite", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    swift: "neg.swift", "f", r####"import Foundation
let limit = 3
func helper(_ x: Int) -> Int { return x }
class K {
  var v = 1
  func f(a: Int) -> Int {
    let n = max(a, 2)
    print(n + limit + self.v + v)
    for i in 0..<n { _ = helper(i) }
    do { _ = try helper(a) } catch { print(error) }
    let g = { (q: Int) in q + 1 }
    let (m1, m2) = (1, 2)
    let d = Date()
    return g(helper(a)) + m1 + m2
  }
}
"####, &["Date", "max", "print"], "pos.swift", "f", r####"func f(c: Bool, n: Int) -> Int {
    if c {
        y = 1
    }
    var i = 0
    while i < n {
        use(lc)
        lc = i
        i += 1
    }
    nothook()
    nothook2.x()
    return y + never_assigned
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite"];
    lua: "neg.lua", "f", r####"local json = require("json")
local LIMIT = 3
local function helper(x) return x end
function f(a)
  local n = json.decode("1")
  print(n, LIMIT, string.len("x"))
  for i = 1, n do helper(i) end
  for k, v in pairs({}) do helper(v) end
  local g = function(q) return q + 1 end
  return g(helper(a)) + #tostring(n)
end
"####, &["print", "string", "tostring"], "pos.lua", "f", r####"function f(c, n)
  if c then
    y = 1
  end
  for i = 1, n do
    use(lc)
    lc = i
  end
  nothook()
  nothook2.x()
  return y + never_assigned
end
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "nothook=definite", "y=possible"];
    scala: "neg.scala", "f", r####"import scala.math.max
object K {
  val Limit = 3
  def helper(x: Int): Int = x
  def f(a: Int): Int = {
    val n = max(a, 2)
    println(n + Limit)
    for (i <- 0 to n) { helper(i) }
    val g = (q: Int) => q + 1
    val (m1, m2) = (1, 2)
    try { helper(a) } catch { case e: Exception => println(e) }
    g(helper(a)) + m1 + m2 + math.abs(1)
  }
}
"####, &["math"], "pos.scala", "f", r####"object K {
  def f(c: Boolean, n: Int): Int = {
    if (c) {
      y = 1
    }
    var i = 0
    while (i < n) {
      use(lc)
      lc = i
      i += 1
    }
    nothook2.x()
    y + never_assigned
  }
}
"####, &["lc=possible", "never_assigned=definite", "nothook2=definite", "y=possible"];
}

// A name bound at file level (an import) AND assigned on one branch of the function is a
// real local: it must still be reported, not dropped as "an import".
#[test]
fn python_import_shadowed_on_one_branch_is_still_reported() {
    let source = "import os\n\n\ndef f(cond):\n    if cond:\n        os = 1\n    return os\n";
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "shadow.py", source);
    let all = uninitialized(&file, "f");
    assert!(
        all.iter().any(|u| u.0 == "os" && u.1 == 7),
        "the shadowed `os` must still be reported: {all:?}"
    );
}

// An unrelated name used as a plain operand is never dropped.
#[test]
fn python_unbound_operand_is_still_reported() {
    let source = "def f(a):\n    return a + missing\n";
    let expected: BTreeSet<String> = ["missing".to_string()].into_iter().collect();
    assert_eq!(definite_for("m.py", source, "f"), expected);
}

// A name that IS a local, assigned on one branch only and then CALLED (`hook()`) or used as a
// MEMBER OBJECT (`hook.x()`), must still be reported (checked equal to HEAD). Swift `hook()`
// is not reported at HEAD either (not tested). One row per language and slot:
// (file, source, function); the name is `hook`.
const ONE_BRANCH_THEN_USED: &[(&str, &str, &str)] = &[
    ("callee.py", "def f(c):\n    if c:\n        hook = len\n    return hook()", "f"),
    ("member.py", "def f(c):\n    if c:\n        hook = len\n    return hook.x()", "f"),
    ("callee.rs", "fn f(c: bool) {\n    if c {\n        hook = 1;\n    }\n    hook();\n}", "f"),
    ("callee.go", "package main\n\nfunc G(c bool) {\n	if c {\n		hook = 1\n	}\n	hook()\n}", "G"),
    ("callee.js", "function f(c) {\n  if (c) {\n    hook = g;\n  }\n  return hook();\n}", "f"),
    ("member.js", "function f(c) {\n  if (c) {\n    hook = g;\n  }\n  return hook.x();\n}", "f"),
    ("callee.ts", "function f(c: boolean) {\n  if (c) {\n    hook = g;\n  }\n  return hook();\n}", "f"),
    ("member.ts", "function f(c: boolean) {\n  if (c) {\n    hook = g;\n  }\n  return hook.x();\n}", "f"),
    ("member.java", "class K {\n  void f(boolean c) {\n    if (c) {\n      hook = 1;\n    }\n    hook.run();\n  }\n}", "f"),
    ("callee.c", "int f(int c) {\n  if (c) {\n    hook = 1;\n  }\n  return hook();\n}", "f"),
    ("callee.cpp", "int f(int c) {\n  if (c) {\n    hook = 1;\n  }\n  return hook();\n}", "f"),
    ("callee.cs", "class K {\n  void F(bool c) {\n    if (c) {\n      hook = 1;\n    }\n    hook();\n  }\n}", "F"),
    ("member.cs", "class K {\n  void F(bool c) {\n    if (c) {\n      hook = 1;\n    }\n    hook.Run();\n  }\n}", "F"),
    ("callee.kt", "fun f(c: Boolean) {\n    if (c) {\n        hook = 1\n    }\n    hook()\n}", "f"),
    ("member.kt", "fun f(c: Boolean) {\n    if (c) {\n        hook = 1\n    }\n    hook.run()\n}", "f"),
    ("callee.lua", "function f(c)\n  if c then\n    hook = 1\n  end\n  return hook()\nend", "f"),
    ("member.lua", "function f(c)\n  if c then\n    hook = 1\n  end\n  return hook.x()\nend", "f"),
    ("member.scala", "object K {\n  def f(c: Boolean): Int = {\n    if (c) {\n      hook = 1\n    }\n    hook.x()\n  }\n}", "f"),
];

#[test]
fn one_branch_local_called_or_used_as_member_object_is_still_reported() {
    let mut missing = Vec::new();
    for (name, source, function) in ONE_BRANCH_THEN_USED {
        let d = TempDir::new().expect("tempdir");
        let file = write(d.path(), name, source);
        let reported = uninitialized(&file, function);
        if !reported.iter().any(|u| u.0 == "hook") {
            missing.push(format!("{name}: {reported:?}"));
        }
    }
    assert!(
        missing.is_empty(),
        "`hook` (assigned on one branch only) must stay reported: {missing:?}"
    );
}

const GO_KEYED_LITERAL: &str = "package p

type Req struct{ Model string }
type Names map[string]int

func F(model string) (Req, Names) {
	r := Req{Model: model}
	n := Names{key: 1}
	return r, n
}
";

fn names(set: &BTreeSet<String>, wanted: &[&str]) -> BTreeSet<String> {
    set.iter()
        .filter(|n| wanted.contains(&n.as_str()))
        .cloned()
        .collect()
}

fn set_of(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn go_struct_literal_field_name_is_not_reported() {
    let got = definite_for("keyed.go", GO_KEYED_LITERAL, "F");
    assert!(
        !got.contains("Model"),
        "struct field name reported: {got:?}"
    );
}

#[test]
fn go_named_map_literal_key_that_is_never_assigned_is_still_reported() {
    let got = definite_for("keyed.go", GO_KEYED_LITERAL, "F");
    assert_eq!(names(&got, &["key"]), set_of(&["key"]), "{got:?}");
}

const JAVA_TRY_WITH_RESOURCES: &str = "class A {
    int f(Opener o) throws Exception {
        try (Res r = o.open()) {
            return r.size() + missing.size();
        }
    }
}
";

#[test]
fn java_try_with_resources_variable_is_not_reported() {
    let got = definite_for("A.java", JAVA_TRY_WITH_RESOURCES, "f");
    assert!(!got.contains("r"), "resource variable reported: {got:?}");
}

#[test]
fn java_name_next_to_a_try_with_resources_variable_that_is_never_assigned_is_still_reported() {
    let got = definite_for("A.java", JAVA_TRY_WITH_RESOURCES, "f");
    assert_eq!(
        names(&got, &["r", "missing"]),
        set_of(&["missing"]),
        "{got:?}"
    );
}

const C_PARAMETERS: &str = "int f(unsigned char ivec[16], int n) {
  g(ivec, n);
  return missing;
}
";

#[test]
fn c_array_parameter_is_not_reported() {
    let got = definite_for("p.c", C_PARAMETERS, "f");
    assert!(
        !got.contains("ivec") && !got.contains("n"),
        "parameter reported: {got:?}"
    );
}

#[test]
fn c_name_that_is_not_a_parameter_and_never_assigned_is_still_reported() {
    let got = definite_for("p.c", C_PARAMETERS, "f");
    assert_eq!(
        names(&got, &["ivec", "n", "missing"]),
        set_of(&["missing"]),
        "{got:?}"
    );
}
