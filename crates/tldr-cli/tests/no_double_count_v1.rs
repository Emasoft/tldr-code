//! no-double-count-v1 (TRDD-G5J0E86R): `dead`, `smells`, `health` and `coupling` counted
//! each Java method, and each call, twice.
//!
//!   1. **Methods.** The Java extractor listed every method in `ModuleInfo.functions` AND in
//!      `ClassInfo.methods` (and a nested class method under its outer class as well), so
//!      every reader that chains the two lists counted it twice or three times. The C# and
//!      Elixir extractors did the same. `functions` now holds only what is outside a class;
//!      each method sits under its own class, once.
//!   2. **Calls.** `tldr coupling A B` found a call in the file under bare names and the
//!      call graph found it again under qualified names (line 0); the duplicate check
//!      compared the exact pair of names, so it never matched. A call both sources find is
//!      now one row and keeps the line number of the file walk.
//!
//! Every assertion is an exact count worked out by hand from the fixture text.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn tldr_bin() -> std::path::PathBuf {
    assert_cmd::cargo::cargo_bin!("tldr").to_path_buf()
}

fn run_tldr(args: &[&str]) -> (i32, String) {
    let out = Command::new(tldr_bin())
        .args(args)
        .output()
        .expect("failed to run tldr binary");
    let exit = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (exit, stdout)
}

fn run_json(args: &[&str]) -> serde_json::Value {
    let (exit, out) = run_tldr(args);
    assert_eq!(exit, 0, "tldr {:?} exited {}; stdout: {}", args, exit, out);
    serde_json::from_str(&out)
        .map_err(|e| format!("tldr output is not JSON: {}\nstdout: {}", e, out))
        .expect("JSON output")
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

/// Last segment of a possibly qualified name (`Owner.a`, `Owner::a`, `a`).
fn bare(name: &str) -> String {
    name.rsplit(['.', ':']).next().unwrap_or(name).to_string()
}

/// `(caller, callee, line)` rows of one direction of a `coupling` report.
fn rows(v: &serde_json::Value, key: &str) -> Vec<(String, String, u64)> {
    v[key]["calls"]
        .as_array()
        .expect("calls array")
        .iter()
        .map(|c| {
            (
                c["caller"].as_str().unwrap_or("").to_string(),
                c["callee"].as_str().unwrap_or("").to_string(),
                c["line"].as_u64().unwrap_or(u64::MAX),
            )
        })
        .collect()
}

/// `class name -> method names` and the names left in `functions`, from `tldr extract`.
fn shape(file: &str) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let v = run_json(&["extract", file, "--format", "json"]);
    let fns: Vec<String> = v["functions"]
        .as_array()
        .expect("functions array")
        .iter()
        .map(|f| f["name"].as_str().unwrap_or("").to_string())
        .collect();
    let mut classes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in v["classes"].as_array().expect("classes array") {
        let mut ms: Vec<String> = c["methods"]
            .as_array()
            .expect("methods array")
            .iter()
            .map(|m| m["name"].as_str().unwrap_or("").to_string())
            .collect();
        ms.sort();
        classes.insert(c["name"].as_str().unwrap_or("").to_string(), ms);
    }
    (fns, classes)
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

const JAVA_OWNER: &str = r#"public class Owner {
    public String a() { return "a"; }
    public int b(int p1, int p2, int p3, int p4, int p5, int p6) { return p1; }
    public void unused() { }
    public static class Inner {
        public void m() { }
    }
}
"#;

const JAVA_CALLER: &str = r#"public class Caller {
    private Owner owner = new Owner();
    public void run() {
        owner.a();
        owner.b(1, 2, 3, 4, 5, 6);
    }
}
"#;

const JAVA_SHAPES: &str = r#"public class Shapes {
    public int area() { return 1; }
    public enum Kind {
        SQUARE, ROUND;
        public String label() { return "k"; }
    }
    public interface Drawable {
        void draw();
        default void erase() { }
    }
    public record Pt(int x, int y) {
        public int sum() { return x + y; }
    }
    public void local() {
        class Loc {
            void inLoc() { }
        }
        Runnable r = new Runnable() {
            public void run() { }
        };
    }
}
"#;

const CS_OWNER: &str = r#"public class Owner {
    public string A() { return "a"; }
    public int B(int p1, int p2, int p3, int p4, int p5, int p6) { return p1; }
    public void Unused() { }
    public class Inner {
        public void M() { }
    }
}
"#;

const CS_CALLER: &str = r#"public class Caller {
    private Owner owner = new Owner();
    public void Run() {
        owner.A();
        owner.B(1, 2, 3, 4, 5, 6);
    }
}
"#;

const CS_SHAPES: &str = r#"public class Shapes {
    public int Area() { return 1; }
    public class Nested {
        public void M() { }
        public class Deep {
            public void N() { }
        }
    }
    public struct Pt {
        public int Sum() { return 1; }
    }
    public interface IDrawable {
        void Draw();
    }
}
public record Rec(int X) {
    public int Twice() { return X * 2; }
}
"#;

const EX_OWNER: &str = r#"defmodule Owner do
  def a(), do: "a"
  def b(p1, p2, p3, p4, p5, p6), do: p1
  def unused(), do: nil
end
"#;

const EX_CALLER: &str = r#"defmodule Caller do
  def run() do
    Owner.a()
    Owner.b(1, 2, 3, 4, 5, 6)
  end
end
"#;

const EX_SHAPES: &str = r#"defmodule Shapes do
  def area(), do: 1
  defmodule Nested do
    def m(), do: 2
  end
  defp hidden(), do: 3
end
"#;

// ============================================================================
// 1. Java methods: dead, smells, health, extract
// ============================================================================

fn java_dir() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "j/Owner.java", JAVA_OWNER);
    put(d.path(), "j/Caller.java", JAVA_CALLER);
    d
}

#[test]
fn java_extract_lists_each_method_under_its_own_class_only() {
    let d = java_dir();
    let (fns, classes) = shape(&format!("{}/j/Owner.java", d.path().display()));
    assert!(
        fns.is_empty(),
        "java has no function outside a class; got {:?}",
        fns
    );
    assert_eq!(classes["Owner"], names(&["a", "b", "unused"]));
    assert_eq!(classes["Inner"], names(&["m"]));
    assert_eq!(classes.len(), 2);
}

#[test]
fn java_enum_interface_record_local_and_anonymous_methods_are_listed_once() {
    let d = TempDir::new().expect("tempdir");
    let f = put(d.path(), "Shapes.java", JAVA_SHAPES);
    let (fns, classes) = shape(&f);
    assert!(fns.is_empty(), "got {:?}", fns);
    // `run` belongs to an anonymous class, which has no name: it stays with the class around it.
    assert_eq!(classes["Shapes"], names(&["area", "local", "run"]));
    assert_eq!(classes["Kind"], names(&["label"]));
    assert_eq!(classes["Drawable"], names(&["draw", "erase"]));
    assert_eq!(classes["Pt"], names(&["sum"]));
    assert_eq!(classes["Loc"], names(&["inLoc"]));
    assert_eq!(classes.len(), 5);
}

#[test]
fn java_dead_counts_each_method_once() {
    let d = java_dir();
    let v = run_json(&[
        "dead",
        &format!("{}/j", d.path().display()),
        "--format",
        "json",
    ]);
    // Owner.a, Owner.b, Owner.unused, Inner.m, Caller.run
    assert_eq!(v["functions_analyzed"].as_u64(), Some(5));
    let mut listed: Vec<String> = Vec::new();
    for key in ["dead_functions", "possibly_dead"] {
        for f in v[key].as_array().expect("array") {
            listed.push(f["name"].as_str().unwrap_or("").to_string());
        }
    }
    let mut sorted = listed.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        listed.len(),
        "a method is listed twice: {:?}",
        listed
    );
    assert!(
        listed.iter().all(|n| n.contains(".")),
        "bare method name listed: {:?}",
        listed
    );
    assert!(
        !listed.contains(&"Owner.m".to_string()),
        "nested method under outer class: {:?}",
        listed
    );
    assert_eq!(
        listed
            .iter()
            .filter(|n| n.as_str() == "Owner.unused")
            .count(),
        1
    );
}

#[test]
fn java_smells_lists_the_long_parameter_list_once() {
    let d = java_dir();
    let v = run_json(&[
        "smells",
        &format!("{}/j", d.path().display()),
        "--format",
        "json",
    ]);
    let lpl: Vec<&serde_json::Value> = v["smells"]
        .as_array()
        .expect("smells array")
        .iter()
        .filter(|s| s["smell_type"].as_str() == Some("long_parameter_list"))
        .collect();
    assert_eq!(lpl.len(), 1, "one method has 6 parameters; got {:?}", lpl);
    assert_eq!(lpl[0]["name"].as_str(), Some("b"));
    // The doubled row also doubled the total.
    let total = v["total_smells"].as_u64().expect("total_smells");
    assert_eq!(
        total as usize,
        v["smells"].as_array().expect("smells").len()
    );
}

#[test]
fn java_health_counts_each_method_once() {
    let d = java_dir();
    let v = run_json(&[
        "health",
        &format!("{}/j", d.path().display()),
        "--format",
        "json",
    ]);
    assert_eq!(v["summary"]["functions_analyzed"].as_u64(), Some(5));
    assert_eq!(v["summary"]["classes_analyzed"].as_u64(), Some(3));
}

// ============================================================================
// 2. C# and Elixir: same cause, same fix
// ============================================================================

#[test]
fn csharp_nested_classes_keep_their_methods_once_each() {
    let d = TempDir::new().expect("tempdir");
    let f = put(d.path(), "Shapes.cs", CS_SHAPES);
    let (fns, classes) = shape(&f);
    assert_eq!(classes["Shapes"], names(&["Area"]));
    assert_eq!(classes["Nested"], names(&["M"]));
    assert_eq!(classes["Deep"], names(&["N"]));
    assert_eq!(classes["Pt"], names(&["Sum"]));
    assert_eq!(classes["IDrawable"], names(&["Draw"]));
    // A record is not listed as a class by the extractor, so its method stays in `functions`.
    assert_eq!(fns, names(&["Twice"]));
}

#[test]
fn csharp_dead_counts_each_method_once() {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "c/Owner.cs", CS_OWNER);
    put(d.path(), "c/Caller.cs", CS_CALLER);
    let v = run_json(&[
        "dead",
        &format!("{}/c", d.path().display()),
        "--format",
        "json",
    ]);
    // Owner.A, Owner.B, Owner.Unused, Inner.M, Caller.Run
    assert_eq!(v["functions_analyzed"].as_u64(), Some(5));
}

#[test]
fn elixir_modules_hold_their_functions_once() {
    let d = TempDir::new().expect("tempdir");
    let f = put(d.path(), "shapes.ex", EX_SHAPES);
    let (fns, classes) = shape(&f);
    assert!(
        fns.is_empty(),
        "every def is inside a module; got {:?}",
        fns
    );
    assert_eq!(classes["Shapes"], names(&["area", "hidden"]));
    assert_eq!(classes["Nested"], names(&["m"]));
}

#[test]
fn elixir_dead_counts_each_function_once() {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "e/owner.ex", EX_OWNER);
    put(d.path(), "e/caller.ex", EX_CALLER);
    let v = run_json(&[
        "dead",
        &format!("{}/e", d.path().display()),
        "--format",
        "json",
    ]);
    // Owner.a, Owner.b, Owner.unused, Caller.run
    assert_eq!(v["functions_analyzed"].as_u64(), Some(4));
}

// ============================================================================
// 3. Every language with classes: no name is both a function and a method
// ============================================================================

#[test]
fn no_language_lists_a_method_in_functions_and_in_its_class() {
    let d = TempDir::new().expect("tempdir");
    let files: Vec<(&str, &str, &str)> = vec![
        ("java", "Owner.java", "public class Owner {\n    public int a() { return 1; }\n    public int b() { return 2; }\n}\n"),
        ("csharp", "Owner.cs", "public class Owner {\n    public int A() { return 1; }\n    public int B() { return 2; }\n}\n"),
        ("elixir", "owner.ex", "defmodule Owner do\n  def a(), do: 1\n  def b(), do: 2\nend\n"),
        ("python", "owner.py", "class Owner:\n    def a(self):\n        return 1\n    def b(self):\n        return 2\n"),
        ("typescript", "owner.ts", "export class Owner {\n  a(): number { return 1; }\n  b(): number { return 2; }\n}\n"),
        ("javascript", "owner.js", "class Owner {\n  a() { return 1; }\n  b() { return 2; }\n}\n"),
        ("kotlin", "Owner.kt", "class Owner {\n    fun a(): Int { return 1 }\n    fun b(): Int { return 2 }\n}\n"),
        ("scala", "Owner.scala", "class Owner {\n  def a(): Int = 1\n  def b(): Int = 2\n}\n"),
        ("php", "Owner.php", "<?php\nclass Owner {\n    public function a() { return 1; }\n    public function b() { return 2; }\n}\n"),
        ("ruby", "owner.rb", "class Owner\n  def a\n    1\n  end\n  def b\n    2\n  end\nend\n"),
        ("swift", "Owner.swift", "class Owner {\n    func a() -> Int { return 1 }\n    func b() -> Int { return 2 }\n}\n"),
        ("cpp", "owner.cpp", "class Owner {\npublic:\n    int a() { return 1; }\n    int b() { return 2; }\n};\n"),
        ("rust", "owner.rs", "pub struct Owner;\nimpl Owner {\n    pub fn a(&self) -> i32 { 1 }\n    pub fn b(&self) -> i32 { 2 }\n}\n"),
        ("go", "owner.go", "package main\n\ntype Owner struct{}\n\nfunc (o *Owner) A() int { return 1 }\nfunc (o *Owner) B() int { return 2 }\n"),
    ];
    for (lang, name, src) in files {
        let f = put(d.path(), &format!("{}/{}", lang, name), src);
        let (fns, classes) = shape(&f);
        let methods: usize = classes.values().map(|m| m.len()).sum();
        assert_eq!(
            methods, 2,
            "{}: the class holds a and b once each: {:?}",
            lang, classes
        );
        for func in &fns {
            let twice = classes.values().any(|m| m.iter().any(|x| x == func));
            assert!(
                !twice,
                "{}: `{}` is in functions and in a class",
                lang, func
            );
        }
    }
}

// ============================================================================
// 4. coupling: a call found by the file and by the call graph is one call
// ============================================================================

#[test]
fn java_coupling_counts_each_call_once_and_keeps_the_line() {
    let d = java_dir();
    let o = format!("{}/j/Owner.java", d.path().display());
    let c = format!("{}/j/Caller.java", d.path().display());
    let v = run_json(&["coupling", &o, &c, "--format", "json"]);
    assert_eq!(v["a_to_b"]["count"].as_u64(), Some(0));
    // run -> a (line 4), run -> b (line 5), and the constructor call `new Owner()` (found
    // only by the call graph, so line 0).
    assert_eq!(v["b_to_a"]["count"].as_u64(), Some(3));
    assert_eq!(v["total_calls"].as_u64(), Some(3));
    let r = rows(&v, "b_to_a");
    assert_eq!(r.len(), 3, "rows: {:?}", r);
    let call_a: Vec<_> = r
        .iter()
        .filter(|x| bare(&x.0) == "run" && bare(&x.1) == "a")
        .collect();
    let call_b: Vec<_> = r
        .iter()
        .filter(|x| bare(&x.0) == "run" && bare(&x.1) == "b")
        .collect();
    assert_eq!(call_a.len(), 1, "rows: {:?}", r);
    assert_eq!(call_b.len(), 1, "rows: {:?}", r);
    assert_eq!(call_a[0].2, 4);
    assert_eq!(call_b[0].2, 5);
    // 3 calls over 2 x (3 + 2) methods in the two files would be 0.3; the score uses the
    // single count.
    let score = v["coupling_score"].as_f64().expect("score");
    assert!(
        score < 0.45,
        "score computed from a doubled count: {}",
        score
    );
}

#[test]
fn java_coupling_same_call_on_two_lines_is_two_calls() {
    let d = TempDir::new().expect("tempdir");
    let o = put(d.path(), "j/Owner.java", JAVA_OWNER);
    let c = put(
        d.path(),
        "j/Caller.java",
        "public class Caller {\n    private Owner owner = new Owner();\n    public void run() {\n        owner.a();\n        owner.a();\n    }\n}\n",
    );
    let v = run_json(&["coupling", &o, &c, "--format", "json"]);
    let r = rows(&v, "b_to_a");
    let a_rows: Vec<_> = r.iter().filter(|x| bare(&x.1) == "a").collect();
    let mut lines: Vec<u64> = a_rows.iter().map(|x| x.2).collect();
    lines.sort();
    assert_eq!(lines, vec![4, 5], "rows: {:?}", r);
}

#[test]
fn java_coupling_same_method_name_on_two_classes_is_two_calls() {
    let d = TempDir::new().expect("tempdir");
    let lib = put(
        d.path(),
        "j/Lib.java",
        "public class Foo {\n    public int get() { return 1; }\n}\nclass Bar {\n    public int get() { return 2; }\n}\n",
    );
    let c = put(
        d.path(),
        "j/Caller.java",
        "public class Caller {\n    public int run(Foo f, Bar b) {\n        int x = f.get();\n        int y = b.get();\n        return x + y;\n    }\n}\n",
    );
    let v = run_json(&["coupling", &c, &lib, "--format", "json"]);
    let r = rows(&v, "a_to_b");
    let gets: Vec<_> = r.iter().filter(|x| bare(&x.1) == "get").collect();
    assert_eq!(gets.len(), 2, "rows: {:?}", r);
    let mut lines: Vec<u64> = gets.iter().map(|x| x.2).collect();
    lines.sort();
    assert_eq!(lines, vec![3, 4], "rows: {:?}", r);
    // Each row keeps its own line, and a row never carries the other class's name: the
    // call at line 3 is on Foo, the call at line 4 is on Bar. (A row that stays bare is
    // fine; a qualified name must agree with its line.)
    for g in &gets {
        if g.1.contains(".") {
            let want = if g.2 == 3 { "Foo.get" } else { "Bar.get" };
            assert_eq!(g.1, want, "line {} got the wrong class; rows: {:?}", g.2, r);
        }
    }
}

#[test]
fn java_coupling_same_method_name_on_two_classes_in_other_order_keeps_each_line() {
    let d = TempDir::new().expect("tempdir");
    let lib = put(
        d.path(),
        "j/Lib.java",
        "public class Owner {\n    public int a() { return 1; }\n}\nclass Other {\n    public int a() { return 2; }\n}\n",
    );
    let c = put(
        d.path(),
        "j/Caller.java",
        "public class Caller {\n    public int run(Owner o, Other t) {\n        int x = o.a();\n        int pad = 0;\n        int y = t.a();\n        return x + y + pad;\n    }\n}\n",
    );
    let v = run_json(&["coupling", &c, &lib, "--format", "json"]);
    let r = rows(&v, "a_to_b");
    let calls: Vec<_> = r.iter().filter(|x| bare(&x.1) == "a").collect();
    assert_eq!(calls.len(), 2, "rows: {:?}", r);
    let mut lines: Vec<u64> = calls.iter().map(|x| x.2).collect();
    lines.sort();
    assert_eq!(lines, vec![3, 5], "rows: {:?}", r);
    for g in &calls {
        if g.1.contains(".") {
            let want = if g.2 == 3 { "Owner.a" } else { "Other.a" };
            assert_eq!(g.1, want, "line {} got the wrong class; rows: {:?}", g.2, r);
        }
    }
}

/// C#, Scala, PHP and Go were doubled the same way as Java.
#[test]
fn coupling_counts_each_call_once_in_csharp_scala_php_and_go() {
    let d = TempDir::new().expect("tempdir");
    // (folder, owner file, owner source, caller file, caller source, expected total calls)
    let cases: Vec<(&str, &str, &str, &str, &str, u64)> = vec![
        ("cs", "Owner.cs", CS_OWNER, "Caller.cs", CS_CALLER, 3),
        (
            "scala",
            "Owner.scala",
            "class Owner {\n  def a(): String = \"a\"\n  def b(p1: Int): Int = p1\n}\n",
            "Caller.scala",
            "class Caller {\n  val owner = new Owner()\n  def run(): Unit = {\n    owner.a()\n    owner.b(1)\n  }\n}\n",
            3,
        ),
        (
            "php",
            "Owner.php",
            "<?php\nclass Owner {\n    public function a() { return 1; }\n    public function b($p1) { return $p1; }\n}\n",
            "Caller.php",
            "<?php\nclass Caller {\n    private $owner;\n    public function __construct() { $this->owner = new Owner(); }\n    public function run() {\n        $this->owner->a();\n        $this->owner->b(1);\n    }\n}\n",
            3,
        ),
        (
            "go",
            "owner.go",
            "package main\n\ntype Owner struct{}\n\nfunc (o *Owner) A() string { return \"a\" }\nfunc (o *Owner) B(p1 int) int { return p1 }\n",
            "caller.go",
            "package main\n\ntype Caller struct{ owner Owner }\n\nfunc (c *Caller) Run() {\n\tc.owner.A()\n\tc.owner.B(1)\n}\n",
            2,
        ),
    ];
    for (dir, of, os, cf, cs, total) in cases {
        let o = put(d.path(), &format!("{}/{}", dir, of), os);
        let c = put(d.path(), &format!("{}/{}", dir, cf), cs);
        let v = run_json(&["coupling", &o, &c, "--format", "json"]);
        let r = rows(&v, "b_to_a");
        assert_eq!(
            v["total_calls"].as_u64(),
            Some(total),
            "{}: rows {:?}",
            dir,
            r
        );
        assert_eq!(r.len() as u64, total, "{}: rows {:?}", dir, r);
        for callee in ["a", "b"] {
            let n = r
                .iter()
                .filter(|x| {
                    bare(&x.0).eq_ignore_ascii_case("run")
                        && bare(&x.1).eq_ignore_ascii_case(callee)
                })
                .count();
            assert_eq!(
                n, 1,
                "{}: run -> {} must be one row; rows {:?}",
                dir, callee, r
            );
        }
    }
}
