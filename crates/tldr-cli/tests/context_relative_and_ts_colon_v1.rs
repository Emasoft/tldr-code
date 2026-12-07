//! context-relative-and-ts-colon-v1 (P15.AGG15-2): regression where
//! `tldr context "<file>:<func>"` collapsed the BFS callee traversal
//! to a single function (the entry point) when the call graph stored
//! its keys with a different shape than the file_filter early-return
//! produced. Two specific symptoms motivated the fix:
//!
//!   - **csharp** (BUG-2 in P15 audit): the call graph stores
//!     `BsonBinaryWriter.WriteToken` (class-prefixed) with a
//!     project-relative file path, but
//!     `find_function_in_graph`'s direct-extract early-return produced
//!     `(rel, "WriteToken")` (bare name). BFS lookup on
//!     `(rel, "WriteToken")` found zero outgoing edges, dropping the
//!     result from 9 functions to 1.
//!   - **js** (express): same shape but caused by file-path divergence
//!     between the call graph's stored relative path and the
//!     direct-extract path. BFS lookup missed all outgoing edges,
//!     dropping 6 → 1.
//!
//! The fix adds `find_call_graph_key`, which is consulted in the
//! `file_filter` early-return path of `find_function_in_graph`. When
//! the call graph contains an edge whose file canonicalises to
//! `file_filter` and whose function is `func_name` or
//! `<Class>.{func_name}`, we return the graph's own key so BFS finds
//! the outgoing edges. Falls back to the direct-extract key when no
//! graph edge matches (preserving correct behaviour for leaf
//! functions and single-file projects).
//!
//! TRDD-2U7D9PNS: these tests used to read upstream clones under `/tmp/repos` and silently
//! RETURNED when a clone was missing. Each now builds a small inline fixture in a temp folder
//! (numeric thresholds scaled to the fixture) and exercises the exact `<file>:<func>`
//! invocation surface that regressed, with the binary cargo built.

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn tldr_bin() -> std::path::PathBuf {
    // why: hardcoding target/release/tldr made every test in this file
    // fail under a plain `cargo test` (debug profile, no release binary
    // built) even when the gated /tmp/repos fixtures were present.
    // cargo_bin! resolves via the CARGO_BIN_EXE_<name> env var cargo
    // test sets for the profile actually being run, matching the other
    // CLI test files in this crate.
    std::path::PathBuf::from(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Run tldr with explicit working directory so we can pass relative
/// file paths from inside the target repo (the exact invocation
/// pattern AGG15-2 regressed for).
fn run_tldr_in(cwd: &str, args: &[&str]) -> (i32, String) {
    let out = Command::new(tldr_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to run tldr binary");
    let exit = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (exit, stdout)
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

fn parse_json(out: &str) -> serde_json::Value {
    serde_json::from_str(out)
        .map_err(|e| format!("tldr output is not JSON: {}\nstdout: {}", e, out))
        .expect("JSON output")
}

fn func_count(v: &serde_json::Value) -> usize {
    v["functions"].as_array().map(|a| a.len()).unwrap_or(0)
}

fn entry_point(v: &serde_json::Value) -> &str {
    v["entry_point"].as_str().unwrap_or("")
}

/// Write `content` to `<root>/<rel>` (creating folders).
fn put(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
}

/// A temp folder holding one fixture file; returns (folder, absolute folder string).
fn one_file(rel: &str, content: &str) -> (TempDir, String) {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), rel, content);
    let root = d.path().display().to_string();
    (d, root)
}

const CS_REL: &str = "Src/Newtonsoft.Json.Bson/BsonBinaryWriter.cs";
// WriteToken calls EnsureBuffer, WriteValue, WriteLength, Flush: 5 functions with it.
const CS_SRC: &str = "namespace Demo\n{\n    public class BsonBinaryWriter\n    {\n        private int _depth;\n\n        public void WriteToken(string token)\n        {\n            EnsureBuffer();\n            WriteValue(token);\n            WriteLength(token.Length);\n            Flush();\n        }\n\n        private void EnsureBuffer()\n        {\n            _depth++;\n        }\n\n        private void WriteValue(string v)\n        {\n            _depth += v.Length;\n        }\n\n        private void WriteLength(int n)\n        {\n            _depth += n;\n        }\n\n        private void Flush()\n        {\n            _depth = 0;\n        }\n    }\n}\n";

const JS_REL: &str = "lib/application.js";
// render calls merge, lookupView, tryRender, logRender: 5 functions with it.
const JS_SRC: &str = "var app = exports = module.exports = {};\n\napp.render = function render(name, options, callback) {\n  var opts = merge(options, this.locals);\n  var view = lookupView(name, opts);\n  tryRender(view, opts, callback);\n  logRender(name);\n};\n\nfunction merge(a, b) {\n  return Object.assign({}, a, b);\n}\n\nfunction lookupView(name, opts) {\n  return { name: name, opts: opts };\n}\n\nfunction tryRender(view, opts, callback) {\n  try {\n    callback(null, view);\n  } catch (err) {\n    callback(err);\n  }\n}\n\nfunction logRender(name) {\n  return name;\n}\n";

const TS_REL: &str = "src/build/emitter.ts";
// emitWebIdl calls emitHeader and emitInterface: 3 functions with it.
const TS_SRC: &str = "export function emitWebIdl(names: string[]): string {\n    const header = emitHeader();\n    const body = names.map((n) => emitInterface(n)).join(\"\\n\");\n    return header + body;\n}\n\nfunction emitHeader(): string {\n    return \"// generated\";\n}\n\nfunction emitInterface(name: string): string {\n    return \"interface \" + name + \" {}\";\n}\n";

// ============================================================================
// Bug 3 (primary AGG15-2): callee traversal recovered for csharp + js
// ============================================================================

/// **csharp ABS form** — `tldr context "/abs/path/file.cs:WriteToken"` must
/// return ≥ 5 functions (callees expanded). P15 returned 1 because the call
/// graph key was `BsonBinaryWriter.WriteToken` while find_function_in_graph
/// returned `WriteToken`.
#[test]
fn csharp_context_file_func_absolute_returns_callees() {
    let (_d, root) = one_file(CS_REL, CS_SRC);
    let file = format!("{}/{}", root, CS_REL);
    let arg = format!("{}:WriteToken", file);
    let (rc, out) = run_tldr(&["context", &arg, "--format", "json"]);
    assert_eq!(rc, 0, "tldr context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "WriteToken");
    let n = func_count(&v);
    assert_eq!(
        n, 5,
        "csharp context absolute file:fn returned {} functions; expected all 5 \
         (WriteToken + its 4 callees; P15 regression collapsed to 1 because BFS could not match graph key \
         `BsonBinaryWriter.WriteToken` against direct-extract key `WriteToken`)",
        n
    );
}

/// **csharp REL form** — same probe but with cwd inside the repo and a
/// project-relative path. Both forms must produce identical results.
#[test]
fn csharp_context_file_func_relative_returns_callees() {
    let (_d, repo) = one_file(CS_REL, CS_SRC);
    let (rc, out) = run_tldr_in(
        &repo,
        &[
            "context",
            "Src/Newtonsoft.Json.Bson/BsonBinaryWriter.cs:WriteToken",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "tldr context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "WriteToken");
    let n = func_count(&v);
    assert_eq!(
        n, 5,
        "csharp context relative file:fn returned {} functions; expected 5",
        n
    );
}

/// **js ABS form** — `tldr context "/abs/path/lib/application.js:render"`
/// must return ≥ 5 functions. P15 collapsed to 1.
#[test]
fn js_context_file_func_absolute_returns_callees() {
    let (_d, root) = one_file(JS_REL, JS_SRC);
    let arg = format!("{}/{}:render", root, JS_REL);
    let (rc, out) = run_tldr(&["context", &arg, "--format", "json"]);
    assert_eq!(rc, 0, "tldr context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "render");
    let n = func_count(&v);
    assert_eq!(
        n, 5,
        "js context absolute file:fn returned {} functions; expected 5 \
         (was 6 in P14, collapsed to 1 in P15)",
        n
    );
}

/// **js REL form** — same probe with cwd inside the repo.
#[test]
fn js_context_file_func_relative_returns_callees() {
    let (_d, repo) = one_file(JS_REL, JS_SRC);
    let (rc, out) = run_tldr_in(
        &repo,
        &["context", "lib/application.js:render", "--format", "json"],
    );
    assert_eq!(rc, 0, "tldr context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "render");
    let n = func_count(&v);
    assert_eq!(
        n, 5,
        "js context relative file:fn returned {} functions; expected 5",
        n
    );
}

// ============================================================================
// Bug 2 (AGG14-8 verification): typescript file:fn must NOT mangle name
// ============================================================================

/// The pre-P14-A symptom was that `tldr context emitter.ts:emitWebIdl`
/// would parse the name as `tsmitWebIdl` (the parser split on the wrong
/// colon position when the file extension contained `.ts:`). P14-A's
/// "smart colon parser" walks colons right-to-left and picks the
/// leftmost split whose file_part is a real file. This test pins that
/// behaviour to prevent re-regression.
#[test]
fn typescript_context_file_func_does_not_mangle_name() {
    let (_d, root) = one_file(TS_REL, TS_SRC);
    let arg = format!("{}/{}:emitWebIdl", root, TS_REL);
    let (rc, out) = run_tldr(&["context", &arg, "--format", "json"]);
    assert_eq!(rc, 0, "tldr context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let entry = entry_point(&v);
    assert_eq!(
        entry, "emitWebIdl",
        "typescript context file:fn mangled the function name: got `{}`, \
         expected `emitWebIdl`. AGG14-8 regression — the colon-form parser \
         split on the wrong position when the input contained `.ts:`",
        entry
    );
    assert_ne!(
        entry, "tsmitWebIdl",
        "typescript context file:fn produced the legacy mangled name `tsmitWebIdl`",
    );
    let n = func_count(&v);
    assert_eq!(
        n, 3,
        "typescript context file:fn returned {} functions; expected 3 (emitWebIdl + 2 callees)",
        n
    );
}

/// **typescript REL form** — same probe via cwd-relative path.
#[test]
fn typescript_context_file_func_relative_does_not_mangle_name() {
    let (_d, repo) = one_file(TS_REL, TS_SRC);
    let (rc, out) = run_tldr_in(
        &repo,
        &[
            "context",
            "src/build/emitter.ts:emitWebIdl",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "tldr context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "emitWebIdl");
    assert_eq!(func_count(&v), 3, "emitWebIdl + 2 callees; stdout={}", out);
}

// ============================================================================
// Bug 1 (AGG13-5 relative-path 8 langs): relative-path file:fn resolves
// across the major language adapters that P14-A's relative-form fix had
// to cover. These guard against AGG13-5 oscillation.
// ============================================================================

/// **php** — relative-path file:fn from inside symfony-string repo.
#[test]
fn php_context_relative_file_func_slice() {
    let (_d, repo) = one_file(
        "AbstractString.php",
        "<?php\nabstract class AbstractString\n{\n    public function slice(int $start, int $length): string\n    {\n        return $this->normalize(substr($this->value(), $start, $length));\n    }\n\n    protected function normalize(string $s): string\n    {\n        return trim($s);\n    }\n\n    protected function value(): string\n    {\n        return \"abc\";\n    }\n}\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &["context", "AbstractString.php:slice", "--format", "json"],
    );
    assert_eq!(rc, 0, "php context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "slice");
    assert_eq!(
        func_count(&v),
        3,
        "slice + normalize + value; stdout={}",
        out
    );
}

/// **scala** — deeply-nested relative path.
#[test]
fn scala_context_relative_file_func_flatmap() {
    let (_d, repo) = one_file(
        "core/shared/src/main/scala/cats/effect/IO.scala",
        "package cats.effect\n\nsealed abstract class IO[+A] {\n  def flatMap[B](f: A => IO[B]): IO[B] = IO.bind(this, f)\n  def map[B](f: A => B): IO[B] = flatMap(a => IO.pure(f(a)))\n}\n\nobject IO {\n  def pure[A](a: A): IO[A] = null\n  def bind[A, B](io: IO[A], f: A => IO[B]): IO[B] = null\n}\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &[
            "context",
            "core/shared/src/main/scala/cats/effect/IO.scala:flatMap",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "scala context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "flatMap");
    assert_eq!(func_count(&v), 2, "flatMap + bind; stdout={}", out);
}

/// **rust** — relative-path file:fn from inside ripgrep.
#[test]
fn rust_context_relative_file_func_glob_new() {
    let (_d, repo) = one_file(
        "crates/globset/src/glob.rs",
        "pub struct Glob { pat: String }\n\nimpl Glob {\n    pub fn new(pat: &str) -> Glob {\n        let norm = normalize(pat);\n        Glob { pat: norm }\n    }\n\n    pub fn glob(&self) -> &str { &self.pat }\n}\n\nfn normalize(p: &str) -> String { p.trim().to_string() }\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &[
            "context",
            "crates/globset/src/glob.rs:new",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "rust context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "new");
    assert_eq!(func_count(&v), 2, "new + normalize; stdout={}", out);
}

/// **kotlin** — relative-path with the file that actually exists in the
/// kotlin-datetime repo (`DeprecatedInstant.kt`, not `Instant.kt` —
/// auditor used a stale filename).
#[test]
fn kotlin_context_relative_file_func_plus() {
    let (_d, repo) = one_file(
        "core/common/src/DeprecatedInstant.kt",
        "package demo\n\nclass Instant(val seconds: Long) {\n    operator fun plus(d: Long): Instant = Instant(addSeconds(seconds, d))\n}\n\nfun addSeconds(a: Long, b: Long): Long = a + b\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &[
            "context",
            "core/common/src/DeprecatedInstant.kt:plus",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "kotlin context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "plus");
    assert_eq!(func_count(&v), 2, "plus + addSeconds; stdout={}", out);
}

/// **lua** — `m.reset` (table-method form) via relative path.
#[test]
fn lua_context_relative_file_func_m_reset() {
    let (_d, repo) = one_file(
        "script/files.lua",
        "local m = {}\nlocal files = {}\n\nfunction m.open(uri)\n    files[uri] = { text = '', version = 0 }\n    return files[uri]\nend\n\nfunction m.reset()\n    files = {}\nend\n\nfunction m.count()\n    local n = 0\n    for _ in pairs(files) do\n        n = n + 1\n    end\n    return n\nend\n\nreturn m\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &["context", "script/files.lua:m.reset", "--format", "json"],
    );
    assert_eq!(rc, 0, "lua context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "m.reset");
    // `m.reset` is a leaf: the entry point itself is the one function.
    assert_eq!(func_count(&v), 1, "m.reset is a leaf; stdout={}", out);
}

/// **elixir** — relative-path file:fn from inside plug.
#[test]
fn elixir_context_relative_file_func_assign() {
    let (_d, repo) = one_file(
        "lib/plug/conn.ex",
        "defmodule Plug.Conn do\n  def assign(conn, key, value) do\n    put_assign(conn, key, value)\n  end\n\n  defp put_assign(conn, key, value) do\n    Map.put(conn, key, value)\n  end\nend\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &["context", "lib/plug/conn.ex:assign", "--format", "json"],
    );
    assert_eq!(rc, 0, "elixir context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "assign");
    assert_eq!(func_count(&v), 2, "assign + put_assign; stdout={}", out);
}

/// **ruby** — relative-path file:fn from inside rails-html-sanitizer.
#[test]
fn ruby_context_relative_file_func_sanitize() {
    let (_d, repo) = one_file(
        "lib/rails/html/sanitizer.rb",
        "module Rails\n  module Html\n    class Sanitizer\n      def sanitize(html)\n        scrub(html)\n      end\n\n      def scrub(html)\n        html.strip\n      end\n    end\n  end\nend\n",
    );
    let (rc, out) = run_tldr_in(
        &repo,
        &[
            "context",
            "lib/rails/html/sanitizer.rb:sanitize",
            "--format",
            "json",
        ],
    );
    assert_eq!(rc, 0, "ruby context rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(entry_point(&v), "sanitize");
    assert_eq!(func_count(&v), 2, "sanitize + scrub; stdout={}", out);
}

// ============================================================================
// Non-regression: the `--project` form (the long-standing canonical
// invocation) must keep returning the same callee counts. AGG15-2's
// fix is targeted at the file_filter early-return path; this test
// guards against the change accidentally diverting `--project`-form
// inputs into a different code path.
// ============================================================================

#[test]
fn nonreg_csharp_context_writetoken_via_project_returns_full_traversal() {
    let (_d, repo) = one_file(CS_REL, CS_SRC);
    let (rc, out) = run_tldr(&[
        "context",
        "WriteToken",
        "--project",
        &repo,
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "csharp --project rc != 0; stdout={}", out);
    let v = parse_json(&out);
    assert_eq!(
        func_count(&v),
        5,
        "csharp --project WriteToken: expected 5 functions, got {}",
        func_count(&v)
    );
}

#[test]
fn nonreg_js_context_render_via_project_with_file_filter_returns_full_traversal() {
    let (_d, repo) = one_file(JS_REL, JS_SRC);
    // Pin the file filter so the resolver picks `lib/application.js`
    // (Application.render with 6-function fan-out in express, 5 functions in this fixture) deterministically.
    // Without `--file`, `render` is non-deterministically resolved
    // across the express tree (which has examples/view-constructor and
    // multiple integration tests defining the same name) — that
    // pre-existing edge case is orthogonal to AGG15-2 and tracked
    // elsewhere.
    let (rc, out) = run_tldr(&[
        "context",
        "render",
        "--project",
        &repo,
        "--file",
        "lib/application.js",
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "js --project rc != 0; stdout={}", out);
    let v = parse_json(&out);
    let n = func_count(&v);
    assert_eq!(
        n, 5,
        "js --project --file lib/application.js render: expected 5 functions, got {}; stdout={}",
        n, out
    );
}
