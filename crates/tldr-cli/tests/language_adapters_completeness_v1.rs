//! language-adapters-completeness-v1 — regression suite for four
//! Phase-12 audit findings (P12.AGG12-4, AGG12-7, AGG12-8, AGG12-9) that exposed gaps
//! in language-adapter coverage of CommonJS-style JS, OCaml functor bodies, OCaml
//! module-wrapper interface naming, and Elixir mix-project deps + PDG slicing.
//!
//! # Fixtures (TRDD-2U7D9PNS)
//!
//! These tests used to be gated on upstream checkouts under `/tmp/repos` and either
//! returned silently when the path was missing (a run counted them as passed) or were
//! `#[ignore]`d with a silent early return. Now:
//!
//! - AGG12-4 (OCaml functor call graph), AGG12-7 (CommonJS impact/explain) and
//!   AGG12-8 (Elixir deps/slice) run on small inline fixtures that carry the AST
//!   shapes the bugs depend on (functor body with many lets, `app.method = function
//!   name() {}`, `alias`/`import`/`use`/`require` modules).
//! - AGG12-9 (OCaml `interface` class names) is not reproduced by any small fixture
//!   tried (`interface` returned no classes for functor and record-type modules), so
//!   those two tests stay `#[ignore]` with the checkout named, and now FAIL LOUDLY
//!   when run with `--ignored` and the checkout is missing instead of returning.
//!
//! Recipe to run the two ignored audits locally:
//!
//! ```sh
//! mkdir -p /tmp/repos
//! git clone --depth 1 https://github.com/ocaml/dune /tmp/repos/ocaml-dune
//! cargo test -p tldr-cli --test language_adapters_completeness_v1 -- --ignored
//! ```

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Run tldr with `--format json`; a failing command or non-JSON output is a test
/// failure.
fn run_tldr_json(args: &[&str]) -> Value {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    cmd.args(args).arg("--format").arg("json");
    let output = cmd.output().expect("failed to execute tldr");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "`tldr {}` failed: stdout={stdout} stderr={}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_str(&stdout)
        .map_err(|e| format!("not JSON ({e}): {stdout}"))
        .expect("JSON output")
}

/// Precondition of an `#[ignore]`d audit: the upstream checkout must exist. A missing
/// checkout is a FAILURE, never a silent pass.
fn require_checkout(path: &str) {
    assert!(
        Path::new(path).exists(),
        "needs a clone of the upstream repository: {path} is missing \
         (see the recipe in this file's header)"
    );
}

/// Write `content` to `<dir>/<rel>` (creating folders) and return the path as a string.
fn write(dir: &Path, rel: &str, content: &str) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

// =============================================================================
// BUG-AGG12-4: OCaml call graph severely under-resolves let-bindings inside
//              functor bodies (`module Make (V) = struct ... end`).
// =============================================================================

/// dune's `src/dag/dag.ml` wraps every helper in a `module Make (Value) () = struct
/// ... end` functor. Phase 12 reported `tldr calls src/dag` returning nodes=2 even
/// though `tldr structure` enumerates 24 functions in the same file. The fix: include
/// every defined function as a node in the call-graph output, not only ones that
/// participate in resolved edges.
const DAG_ML: &str = "module Make (Value : sig type t end) () = struct\n  type value = Value.t\n\n  let table : (int, value list) Hashtbl.t = Hashtbl.create 16\n\n  let add_node id = Hashtbl.replace table id []\n\n  let find id = try Hashtbl.find table id with Not_found -> []\n\n  let add_edge a b =\n    let l = find a in\n    Hashtbl.replace table a l\n\n  let size () = Hashtbl.length table\n\n  let mem id = Hashtbl.mem table id\n\n  let remove id = Hashtbl.remove table id\n\n  let clear () = Hashtbl.reset table\n\n  let nodes () = Hashtbl.fold (fun k _ acc -> k :: acc) table []\n\n  let edges () = List.length (nodes ())\n\n  let degree id = List.length (find id)\n\n  let is_empty () = size () = 0\n\n  let build ids =\n    List.iter add_node ids;\n    size ()\nend\n";

#[test]
fn test_calls_ocaml_functor_body_resolved() {
    let d = TempDir::new().expect("tempdir");
    write(d.path(), "src/dag/dag.ml", DAG_ML);
    let repo = d.path().join("src/dag").display().to_string();

    let v = run_tldr_json(&["calls", &repo]);
    let nodes = v
        .get("nodes")
        .and_then(Value::as_array)
        .expect("calls.nodes array present");
    assert!(
        nodes.len() >= 10,
        "ocaml functor body callgraph should expose at least 10 nodes; \
         got {} on {}: {:?}",
        nodes.len(),
        repo,
        nodes,
    );
}

/// Multi-language consistency: callgraph node count for a given file must agree with
/// `tldr structure` function count. Pre-fix dag.ml reported nodes=2 vs
/// structure_funcs=24 — the call graph was lying about which functions exist.
#[test]
fn test_calls_ocaml_functor_baseline_consistent() {
    let d = TempDir::new().expect("tempdir");
    let file = write(d.path(), "src/dag/dag.ml", DAG_ML);
    let dir = d.path().join("src/dag").display().to_string();

    let calls = run_tldr_json(&["calls", &dir]);
    let calls_nodes = calls
        .get("nodes")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);

    let structure = run_tldr_json(&["structure", &file]);
    let structure_fns = structure
        .get("files")
        .and_then(Value::as_array)
        .and_then(|files| files.first())
        .and_then(|f| f.get("definitions"))
        .and_then(Value::as_array)
        .map(|defs| {
            defs.iter()
                .filter(|d| d.get("kind").and_then(Value::as_str) == Some("function"))
                .count()
        })
        .unwrap_or(0);

    assert!(
        structure_fns > 0,
        "structure must report at least one function for {}",
        file,
    );
    assert!(
        calls_nodes >= structure_fns,
        "calls.nodes ({}) should cover every structure-defined function ({}) \
         on {} — pre-fix dag.ml reported 2 nodes for 24 structure functions",
        calls_nodes,
        structure_fns,
        file,
    );
}

// =============================================================================
// BUG-AGG12-7: JS CommonJS `obj.method = function name()` pattern defeats
//              call-graph resolution.
// =============================================================================

/// Express ships every method as `app.method = function name() { ... }`.
/// `lib/express.js` calls `app.init()`, where `app.init` is defined in
/// `lib/application.js` via the CommonJS pattern. Phase-12 `tldr impact init`
/// reported zero callers because the TS handler's `extract_definitions` skipped
/// `assignment_expression > function_expression` and the resolver's global fuzzy
/// fallback rejected non-method funcs.
fn express_fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "lib/application.js",
        "var app = exports = module.exports = {};\n\napp.init = function init() {\n  if (this.settings) {\n    return 1;\n  }\n  return 0;\n};\n\napp.use = function use(fn) {\n  for (var i = 0; i < 3; i++) {\n    if (fn) {\n      return fn;\n    }\n  }\n  return null;\n};\n\napp.render = function render(name, options, callback) {\n  var done = callback;\n  if (typeof options === 'function') {\n    done = options;\n  }\n  return done;\n};\n",
    );
    write(
        d.path(),
        "lib/express.js",
        "var proto = require('./application');\n\nfunction createApplication() {\n  var app = function (req, res, next) {\n    app.handle(req, res, next);\n  };\n  app.init();\n  return app;\n}\n\nexports = module.exports = createApplication;\n",
    );
    d
}

#[test]
fn test_impact_js_commonjs_method_assignment() {
    let d = express_fixture();
    let repo = d.path().display().to_string();
    // `init` is defined by `app.init = function init()` and called from
    // createApplication in another file.
    let v = run_tldr_json(&["impact", "init", &repo]);
    let targets = v
        .get("targets")
        .and_then(Value::as_object)
        .expect("targets object");
    let total_callers: usize = targets
        .values()
        .filter_map(|t| t.get("callers").and_then(Value::as_array))
        .map(|callers| callers.len())
        .sum();
    assert!(
        total_callers >= 1,
        "CommonJS method `init` should have at least 1 caller; got total={} \
         (pre-fix: 0): {v}",
        total_callers,
    );
}

/// Cross-command consistency: `tldr explain` on the same target should also see the
/// CommonJS callers. Both `impact` and `explain` feed off the same call-graph IR; a
/// divergence means one path failed to recognize a CommonJS-method definition.
#[test]
fn test_explain_js_commonjs_callers() {
    let d = express_fixture();
    let app_file = d.path().join("lib/application.js").display().to_string();
    let v = run_tldr_json(&["explain", &app_file, "init"]);
    // explain's caller info lives under change_impact (V2) or callers (V1) — accept
    // either.
    let caller_count = v
        .get("change_impact")
        .and_then(|ci| ci.get("callers"))
        .and_then(Value::as_array)
        .map(|a| a.len())
        .or_else(|| v.get("callers").and_then(Value::as_array).map(|a| a.len()))
        .unwrap_or(0);
    assert!(
        caller_count >= 1,
        "tldr explain on lib/application.js must report ≥1 caller for init — \
         BUG-AGG12-7 cross-command regression check: {v}",
    );
}

// =============================================================================
// BUG-AGG12-8: Elixir `deps` reports 0 internal dependencies; slice
//              returns 0 lines for known function bodies.
// =============================================================================

/// A small Plug-like mix project: modules use `alias`, `import`, `use` and `require` of
/// each other.
fn elixir_fixture() -> TempDir {
    let d = TempDir::new().expect("tempdir");
    write(
        d.path(),
        "lib/plug.ex",
        "defmodule Plug do\n  alias Plug.Conn\n\n  def init(opts), do: opts\n\n  def call(conn, _opts) do\n    Conn.assign(conn, :a, 1)\n  end\nend\n",
    );
    write(
        d.path(),
        "lib/plug/conn.ex",
        "defmodule Plug.Conn do\n  alias Plug.Conn.Utils\n  import Plug.Router.Utils\n\n  def assign(%Plug.Conn{assigns: assigns} = conn, key, value) when is_atom(key) do\n    %{conn | assigns: Map.put(assigns, key, value)}\n  end\n\n  def put_status(conn, status), do: %{conn | status: Utils.normalize(status)}\nend\n",
    );
    write(
        d.path(),
        "lib/plug/conn/utils.ex",
        "defmodule Plug.Conn.Utils do\n  def normalize(s), do: s\nend\n",
    );
    write(
        d.path(),
        "lib/plug/router/utils.ex",
        "defmodule Plug.Router.Utils do\n  def split(path), do: String.split(path, \"/\")\nend\n",
    );
    write(
        d.path(),
        "lib/plug/builder.ex",
        "defmodule Plug.Builder do\n  use Plug.Router\n  alias Plug.Conn\n  alias Plug.Conn.Utils\n  require Plug.Router.Utils\n\n  def build(conn), do: Conn.assign(conn, :b, Utils.normalize(1))\nend\n",
    );
    write(
        d.path(),
        "lib/plug/router.ex",
        "defmodule Plug.Router do\n  alias Plug.Builder\n  alias Plug.Conn\n\n  defmacro __using__(_), do: :ok\n  def route(conn), do: Conn.assign(conn, :r, Builder.build(conn))\nend\n",
    );
    d
}

/// Plug uses `alias`, `import`, `use`, and `require` extensively. Phase-12 reported
/// `tldr deps lib` returning `total_internal_deps: 0` because `index_elixir_module`
/// only emitted the canonical `Plug.Conn` module name when the relative path began
/// with `lib/` or `test/` — and `tldr deps lib` strips that prefix.
#[test]
fn test_deps_elixir_resolves_alias() {
    let d = elixir_fixture();
    let repo = d.path().join("lib").display().to_string();

    let v = run_tldr_json(&["deps", &repo]);
    let total = v
        .get("stats")
        .and_then(|s| s.get("total_internal_deps"))
        .and_then(Value::as_u64)
        .expect("deps.stats.total_internal_deps present");
    assert!(
        total >= 5,
        "elixir alias resolution should produce ≥5 internal deps for the fixture; \
         got {} (pre-fix: 0)",
        total,
    );
}

/// Slice on a single-clause Elixir function body must return at least the criterion
/// line plus its dependents. `Plug.Conn.assign/3` at line 6 is a one-line-body map
/// update that exercises the elixir DFG extractor.
#[test]
fn test_slice_elixir_returns_lines() {
    let d = elixir_fixture();
    let file = d.path().join("lib/plug/conn.ex").display().to_string();

    let v = run_tldr_json(&["slice", &file, "assign", "6"]);
    let line_count = v
        .get("line_count")
        .and_then(Value::as_u64)
        .expect("slice.line_count present");
    assert!(
        line_count >= 1,
        "elixir slice on assign/6 should return at least 1 line; got {}",
        line_count,
    );
}

// =============================================================================
// BUG-AGG12-9: OCaml interface emits empty class name for
//              module/functor wrapper.
// =============================================================================

/// dune's `dag.ml` wraps everything in `module Make (V) = struct ... end`. Phase-12
/// reported `interface.classes[0].name = ""` because P11's BUG-AGG-8 fix only touched
/// `value_definition` / `let_binding`, missing the `module_definition >
/// module_binding > module_name` path.
#[test]
#[ignore = "needs a clone of ocaml/dune at /tmp/repos/ocaml-dune; see BUG-AGG12-9 (recipe: module header)"]
fn test_interface_ocaml_module_name_populated() {
    let file = "/tmp/repos/ocaml-dune/src/dag/dag.ml";
    require_checkout(file);

    let v = run_tldr_json(&["interface", file]);
    let classes = v
        .get("classes")
        .and_then(Value::as_array)
        .expect("interface.classes array present");
    assert!(
        !classes.is_empty(),
        "interface must report at least one class for dag.ml",
    );
    let first_name = classes[0]
        .get("name")
        .and_then(Value::as_str)
        .expect("classes[0].name present");
    assert!(
        !first_name.is_empty(),
        "OCaml functor module wrapper class name must be non-empty for dag.ml; \
         pre-fix Phase-12 reported \"\". Got \"{}\"",
        first_name,
    );
    // The functor in dag.ml is named `Make` — assert that exact value for a strong
    // consistency signal.
    assert_eq!(
        first_name, "Make",
        "expected dag.ml module wrapper class name to be `Make`; got `{}`",
        first_name,
    );
}

/// Regression check: P11's `io_buffer.ml` fix must still hold. The file's synthetic
/// class is a `type_definition` (`type t = { ... }`), which P11 fixed via the
/// `value_definition` / `let_binding` branch. Our BUG-AGG12-9 fix added handling for
/// `module_definition` and `type_definition`; verify io_buffer.ml continues to
/// populate a non-empty class name.
#[test]
#[ignore = "needs a clone of ocaml/dune at /tmp/repos/ocaml-dune; see BUG-AGG12-9 / P11 BUG-AGG-8 (recipe: module header)"]
fn test_interface_ocaml_io_buffer_unchanged() {
    let file = "/tmp/repos/ocaml-dune/src/rpc/io_buffer.ml";
    require_checkout(file);

    let v = run_tldr_json(&["interface", file]);
    let classes = v
        .get("classes")
        .and_then(Value::as_array)
        .expect("interface.classes array present");
    assert!(
        !classes.is_empty(),
        "io_buffer.ml must report at least one class (P11 regression check)",
    );
    let first_name = classes[0]
        .get("name")
        .and_then(Value::as_str)
        .expect("classes[0].name present");
    assert!(
        !first_name.is_empty(),
        "io_buffer.ml first class name must be non-empty (P11 BUG-AGG-8 \
         regression check); got \"{}\"",
        first_name,
    );
}
