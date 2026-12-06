//! context-file-func-cross-lang-and-cpp-qualified-v1 — regression tests
//! for the P14.AGG13-5 generalization and P14.AGG14-3 / AGG14-8 fixes.
//!
//! Bugs covered:
//!
//! - **P14.AGG13-5 (REGRESSED)**: `tldr context "<file>:<func>"` failed
//!   on real repos for OCaml (`opamStd.ml:concat_map`), C++
//!   (`tinyxml2.cpp:XMLDocument::Parse`), and TypeScript
//!   (`emitter.ts:emitWebIdl`). Two distinct root causes, both fixed:
//!     * The shorthand parser used `rfind(':')` which split inside
//!       `Class::method` for C++ qualified names. Now walks colons
//!       right-to-left until the file_part is an existing file.
//!     * The project tree-walker skipped vendored/build directories
//!       (`vendor/`, `build/`), so `scan_project_for_function` never
//!       saw OCaml `vendor/opam/...` and TS `src/build/emitter.ts`.
//!       `find_function_in_graph` now extracts the explicit
//!       `file_filter` directly, bypassing the walker when the user
//!       has pinned a single file.
//!
//! - **P14.AGG14-3**: 8 per-function commands (`reaching-defs`,
//!   `available`, `dead-stores`, `slice`, `taint`, `complexity`,
//!   `contracts`, `explain`) rejected C++ `XMLDocument::Parse`
//!   qualified names, even though bare `Parse` worked. Fix:
//!   `function_finder::find_function_node` and
//!   `commands/contracts::find_function_node` now accept the C++
//!   `Class::method` form by descending into the matching class
//!   scope, then falling back to the bare last segment.
//!
//! - **P14.AGG14-8**: `tldr context "<file.ts>:<fn>"` failed for the
//!   `ts-dom-gen` corpus (file under `src/build/` — a build-output
//!   sink in the walker's skip list). Fixed by the same direct-extract
//!   path as OCaml.
//!
//! Also covers multi-language non-regression: file:fn shorthand
//! continues to work for js / swift / lua / python / rust / go / java
//! / php / ruby / elixir / scala (relative-path bonus from the parser
//! generalization).
//!
//! TRDD-2U7D9PNS: these tests used to read real repositories under `/tmp/repos` and
//! silently RETURNED when the clone was missing, so a run counted them as passed.
//! Each now builds a small inline fixture in a temp folder and pins the same
//! behaviour; none depends on a clone.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Write `content` to `<dir>/<rel>` (creating folders) and return the path as a string.
fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

fn run_json(args: &[&str]) -> Value {
    let out = tldr_cmd().args(args).output().expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| {
            format!(
                "parse JSON for `tldr {}`: {}\nstdout: {}\nstderr: {}",
                args.join(" "),
                e,
                stdout,
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .expect("JSON output")
}

fn run_status(args: &[&str]) -> (i32, String, String) {
    let out = tldr_cmd().args(args).output().expect("spawn tldr");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    (code, stdout, stderr)
}

/// `tldr context <file>:<func>` as JSON; asserts the entry point is `entry` and
/// returns the report.
fn context_file_func(file: &str, func: &str, entry: &str) -> Value {
    let arg = format!("{file}:{func}");
    let report = run_json(&["context", &arg, "--format", "json"]);
    assert_eq!(report["entry_point"], entry, "{report}");
    report
}

// =============================================================================
// Fixtures
// =============================================================================

const OPAM_STD_ML: &str = "let concat_map f l =\n  let rec aux acc = function\n    | [] -> List.rev acc\n    | x :: tl -> aux (List.rev_append (f x) acc) tl\n  in\n  aux [] l\n\nlet flatten ll = concat_map (fun x -> x) ll\n";

const SDS_C: &str = "#include <stdlib.h>\n#include <string.h>\n\nchar *sdsnewlen(const void *init, size_t initlen) {\n    char *s = malloc(initlen + 1);\n    if (s == NULL) {\n        return NULL;\n    }\n    if (init) {\n        memcpy(s, init, initlen);\n    }\n    s[initlen] = 0;\n    return s;\n}\n\nchar *sdsnew(const char *init) {\n    size_t l = init == NULL ? 0 : strlen(init);\n    return sdsnewlen(init, l);\n}\n";

/// `XMLDocument::Parse` starts on line 14 of this file; line 22 is inside its body.
const TINYXML2_CPP: &str = "#include <cstring>\n\nclass XMLDocument {\npublic:\n    int Parse(const char* p, int len);\n    int SaveFile(const char* name, int compact);\n    int Clear();\n};\n\nint XMLDocument::Clear() {\n    return 0;\n}\n\nint XMLDocument::Parse(const char* p, int len) {\n    Clear();\n    int count = 0;\n    if (!p || !*p) {\n        return -1;\n    }\n    for (int i = 0; i < len; i++) {\n        if (p[i] == '<') {\n            count = count + 1;\n        }\n    }\n    int result = count * 2;\n    return result;\n}\n\nint XMLDocument::SaveFile(const char* name, int compact) {\n    int rc = 0;\n    if (name == nullptr) {\n        rc = -1;\n    } else if (compact) {\n        rc = 1;\n    }\n    return rc;\n}\n";

const EMITTER_TS: &str = "export function emitWebIdl(items: string[]): string {\n  let out = \"\";\n  for (const i of items) {\n    out += i + \"\\n\";\n  }\n  return out;\n}\n";

fn cpp_fixture() -> (TempDir, String) {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "tinyxml2.cpp", TINYXML2_CPP);
    (d, file)
}

// =============================================================================
// P14.AGG13-5 — REGRESSED langs now resolve via file:fn shorthand
// =============================================================================

/// OCaml `concat_map` lives under `vendor/` — the project tree-walker skips it, so the
/// legacy fallback scan never saw the file. The fix in `find_function_in_graph`
/// extracts the explicit file directly when `file_filter` is set.
#[test]
fn agg13_5_ocaml_context_file_func_finds_vendored_function() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "vendor/opam/src/core/opamStd.ml", OPAM_STD_ML);
    let report = context_file_func(&file, "concat_map", "concat_map");
    let funcs = report["functions"].as_array().expect("functions array");
    assert!(
        !funcs.is_empty(),
        "expected ≥1 function for concat_map, got 0: {report}"
    );
    // The first entry must be the entry point itself.
    assert_eq!(funcs[0]["name"], "concat_map");
}

/// C `sds.c:sdsnewlen` was reported as REGRESSED in the audit, but fixes for related
/// bugs incidentally restored this case. The test pins the working behaviour.
#[test]
fn agg13_5_c_context_file_func_finds_sdsnewlen() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "sds.c", SDS_C);
    let report = context_file_func(&file, "sdsnewlen", "sdsnewlen");
    let funcs = report["functions"].as_array().expect("functions array");
    assert!(
        !funcs.is_empty(),
        "expected ≥1 function for sdsnewlen, got 0"
    );
}

/// C++ `tinyxml2.cpp:XMLDocument::Parse` requires BOTH the smarter colon parser (the
/// legacy rfind(':') split inside `::`) AND the per-function lookup that accepts
/// `Class::method`.
#[test]
fn agg13_5_cpp_context_file_func_finds_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = context_file_func(&file, "XMLDocument::Parse", "XMLDocument::Parse");
    let funcs = report["functions"].as_array().expect("functions array");
    assert!(
        !funcs.is_empty(),
        "expected ≥1 function for XMLDocument::Parse, got 0: {report}"
    );
}

/// TypeScript `src/build/emitter.ts:emitWebIdl` failed because the walker skips `build/`
/// (build-sink). The direct-extract bypass fixes it.
#[test]
fn agg14_8_typescript_context_file_func_finds_emitwebidl() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "src/build/emitter.ts", EMITTER_TS);
    let report = context_file_func(&file, "emitWebIdl", "emitWebIdl");
    let funcs = report["functions"].as_array().expect("functions array");
    assert!(
        !funcs.is_empty(),
        "expected ≥1 function for emitWebIdl, got 0: {report}"
    );
    // The function file resolves to the actual emitter.ts (the walker would have
    // hidden it pre-fix).
    assert!(
        funcs[0]["file"]
            .as_str()
            .unwrap_or("")
            .ends_with("emitter.ts"),
        "expected function file ending in emitter.ts, got {}",
        funcs[0]["file"]
    );
}

// =============================================================================
// P14.AGG14-3 — C++ qualified-name lookup across the 8 per-function commands
// =============================================================================

/// Pin XMLDocument::Parse for each of the 8 commands. They all share the canonical
/// `find_function_node` + contracts-local `find_function_node` (now both accept
/// `Class::method` for C/C++).
#[test]
fn agg14_3_cpp_reaching_defs_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["reaching-defs", &file, "XMLDocument::Parse"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    let blocks = report["blocks"].as_array().expect("blocks array");
    assert!(!blocks.is_empty(), "expected ≥1 CFG block");
}

#[test]
fn agg14_3_cpp_available_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let (code, stdout, stderr) = run_status(&["available", &file, "XMLDocument::Parse"]);
    assert_eq!(
        code, 0,
        "available exit non-zero: stdout={stdout} stderr={stderr}"
    );
    let v: Value = serde_json::from_str(&stdout).expect("parse json");
    // `avail_in` and `avail_out` are the canonical schema keys.
    assert!(v.get("avail_in").is_some() || v.get("avail_out").is_some());
}

#[test]
fn agg14_3_cpp_dead_stores_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["dead-stores", &file, "XMLDocument::Parse"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    // canonical schema: `dead_stores_ssa` + `dead_stores_live_vars`.
    assert!(report.get("dead_stores_ssa").is_some());
    assert!(report.get("count").is_some());
}

#[test]
fn agg14_3_cpp_slice_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    // slice needs a line argument; line 22 is inside the function body.
    let report = run_json(&["slice", &file, "XMLDocument::Parse", "22"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    let lines = report["lines"].as_array().expect("lines array");
    assert!(!lines.is_empty(), "expected ≥1 sliced line");
}

#[test]
fn agg14_3_cpp_taint_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["taint", &file, "XMLDocument::Parse"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    // tainted_vars is always present (may be empty).
    assert!(report.get("tainted_vars").is_some());
}

#[test]
fn agg14_3_cpp_complexity_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["complexity", &file, "XMLDocument::Parse"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    let cyc = report["cyclomatic"].as_u64().expect("cyclomatic u64");
    assert!(cyc >= 1, "expected cyclomatic ≥1, got {cyc}");
}

#[test]
fn agg14_3_cpp_contracts_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["contracts", &file, "XMLDocument::Parse"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    assert!(report.get("preconditions").is_some());
    assert!(report.get("postconditions").is_some());
}

#[test]
fn agg14_3_cpp_explain_xmldocument_parse() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["explain", &file, "XMLDocument::Parse"]);
    assert_eq!(report["function"], "XMLDocument::Parse");
    let line = report["line_start"]
        .as_u64()
        .or_else(|| report["line"].as_u64());
    assert_eq!(
        line,
        Some(14),
        "explain must locate the definition: {report}"
    );
}

/// Bare `Parse` MUST still resolve for the same commands — no regression of the legacy
/// lookup. Smoke test: the canonical pair (complexity + explain) hits different code
/// paths.
#[test]
fn agg14_3_cpp_bare_parse_still_works_complexity() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["complexity", &file, "Parse"]);
    assert_eq!(report["function"], "Parse");
    let cyc = report["cyclomatic"].as_u64().expect("cyclomatic u64");
    assert!(cyc >= 1, "expected cyclomatic ≥1 for bare Parse");
}

#[test]
fn agg14_3_cpp_bare_parse_still_works_explain() {
    let (_d, file) = cpp_fixture();
    let report = run_json(&["explain", &file, "Parse"]);
    assert_eq!(report["function"], "Parse");
}

/// A SECOND qualified C++ method must also resolve: the fix was applied at the
/// resolver layer, not specialised to one method name.
#[test]
fn agg14_3_cpp_complexity_xmldocument_savefile() {
    let (_d, file) = cpp_fixture();
    let (code, stdout, stderr) = run_status(&["complexity", &file, "XMLDocument::SaveFile"]);
    assert_eq!(
        code, 0,
        "SaveFile must resolve: stdout={stdout} stderr={stderr}"
    );
    let v: Value = serde_json::from_str(&stdout).expect("parse");
    assert_eq!(v["function"], "XMLDocument::SaveFile");
}

// =============================================================================
// Multi-language non-regression: file:fn shorthand still works for langs
// previously HELD by AGG13-5
// =============================================================================

fn nonempty_functions(report: &Value, what: &str) {
    let funcs = report["functions"].as_array().expect("functions array");
    assert!(!funcs.is_empty(), "expected ≥1 function for {what}");
}

/// JS — `application.js:render` (the canonical AGG13-5 example) MUST still work.
#[test]
fn nonreg_js_context_file_func_render() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "lib/application.js",
        "var app = exports = module.exports = {};\n\napp.render = function render(name, options, callback) {\n  var done = callback;\n  if (typeof options === 'function') {\n    done = options;\n  }\n  return done;\n};\n",
    );
    let report = context_file_func(&file, "render", "render");
    nonempty_functions(&report, "render");
}

/// Swift — `Heap+UnsafeHandle.swift:_heapify` (the file where it is defined).
#[test]
fn nonreg_swift_context_file_func_heapify() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "Sources/HeapModule/Heap+UnsafeHandle.swift",
        "struct Heap {\n    var storage: [Int] = []\n\n    mutating func _heapify(_ n: Int) {\n        if n > 0 {\n            trickleDownMin(n)\n        } else {\n            trickleDownMax(n)\n        }\n    }\n\n    mutating func trickleDownMin(_ n: Int) {\n        storage.append(n)\n    }\n\n    mutating func trickleDownMax(_ n: Int) {\n        storage.append(-n)\n    }\n}\n",
    );
    let report = context_file_func(&file, "_heapify", "_heapify");
    nonempty_functions(&report, "_heapify");
}

/// Lua — `files.lua:m.open` dotted form MUST still work.
#[test]
fn nonreg_lua_context_file_func_m_open() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "script/files.lua",
        "local m = {}\n\nfunction m.reset()\n  return 1\nend\n\nfunction m.open()\n  m.reset()\nend\n\nreturn m\n",
    );
    let report = context_file_func(&file, "m.open", "m.open");
    nonempty_functions(&report, "m.open");
}

/// Python — `app.py:wsgi_app` continues to work.
#[test]
fn nonreg_python_context_file_func_wsgi_app() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "src/flask/app.py",
        "class Flask:\n    def wsgi_app(self, environ, start_response):\n        ctx = environ.get(\"ctx\")\n        if ctx:\n            return start_response(ctx)\n        return None\n",
    );
    let report = context_file_func(&file, "wsgi_app", "wsgi_app");
    nonempty_functions(&report, "wsgi_app");
}

/// Rust — `walk.rs:check_symlink_loop` continues to work.
#[test]
fn nonreg_rust_context_file_func_check_symlink_loop() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "crates/ignore/src/walk.rs",
        "use std::path::Path;\n\nfn check_symlink_loop(path: &Path, depth: usize) -> bool {\n    if depth > 40 {\n        return true;\n    }\n    path.exists()\n}\n",
    );
    let report = context_file_func(&file, "check_symlink_loop", "check_symlink_loop");
    nonempty_functions(&report, "check_symlink_loop");
}

/// Go — `router.go:ServeHTTP` continues to work.
#[test]
fn nonreg_go_context_file_func_servehttp() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "router.go",
        "package httprouter\n\ntype Router struct{ n int }\n\nfunc (r *Router) ServeHTTP(w string, req string) {\n\tif r.n > 0 {\n\t\treturn\n\t}\n}\n",
    );
    let report = context_file_func(&file, "ServeHTTP", "ServeHTTP");
    nonempty_functions(&report, "ServeHTTP");
}

/// Java — an OwnerController paginated method MUST still work.
#[test]
fn nonreg_java_context_file_func_findpaginated() {
    let d = TempDir::new().expect("tempdir");
    let file = write(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        "package demo;\n\npublic class OwnerController {\n    public String page(int p) {\n        return findPaginatedForOwnersLastName(p);\n    }\n\n    private String findPaginatedForOwnersLastName(int p) {\n        return p > 0 ? \"a\" : \"b\";\n    }\n}\n",
    );
    let report = context_file_func(
        &file,
        "findPaginatedForOwnersLastName",
        "findPaginatedForOwnersLastName",
    );
    nonempty_functions(&report, "findPaginatedForOwnersLastName");
}

// =============================================================================
// PARTIAL-fix bonus: relative-path file:fn now works for php / ruby / elixir (the
// audit reported these as PARTIAL: relative path failed, only absolute worked). The
// smarter parser + project-root inference make the relative form work too.
// =============================================================================

/// `tldr context <relative-file>:<func>` run with `dir` as the working folder.
fn context_relative(dir: &Path, arg: &str) -> Value {
    let out = tldr_cmd()
        .current_dir(dir)
        .args(["context", arg, "--format", "json"])
        .output()
        .expect("spawn");
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| {
            format!(
                "parse json: {}\nstdout: {}\nstderr: {}",
                e,
                stdout,
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .expect("JSON output")
}

/// PHP relative form — `context "ByteString.php:slice"` from the project folder.
#[test]
fn bonus_php_context_relative_file_func() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "ByteString.php",
        "<?php\nnamespace Symfony\\Component\\String;\n\nclass ByteString\n{\n    public function slice(int $start = 0, int $length = null): static\n    {\n        $str = clone $this;\n        return $str;\n    }\n}\n",
    );
    let report = context_relative(d.path(), "ByteString.php:slice");
    assert_eq!(report["entry_point"], "slice");
    nonempty_functions(&report, "slice");
}

/// Ruby relative form — `context "lib/rails/html/sanitizer.rb:sanitize"`.
#[test]
fn bonus_ruby_context_relative_file_func() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "lib/rails/html/sanitizer.rb",
        "module Rails\n  module Html\n    class Sanitizer\n      def sanitize(html, options = {})\n        html.to_s\n      end\n    end\n  end\nend\n",
    );
    let report = context_relative(d.path(), "lib/rails/html/sanitizer.rb:sanitize");
    assert_eq!(report["entry_point"], "sanitize");
    nonempty_functions(&report, "sanitize");
}

/// Elixir relative form — `context "lib/plug/conn.ex:request_url"`.
#[test]
fn bonus_elixir_context_relative_file_func() {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "lib/plug/conn.ex",
        "defmodule Plug.Conn do\n  def request_url(%{scheme: scheme, host: host} = conn) do\n    scheme <> \"://\" <> host <> conn.request_path\n  end\n\n  def host_of(conn), do: conn.host\nend\n",
    );
    let report = context_relative(d.path(), "lib/plug/conn.ex:request_url");
    assert_eq!(report["entry_point"], "request_url");
}
