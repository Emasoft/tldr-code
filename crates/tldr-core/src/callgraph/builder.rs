//! Call graph builder (spec Section 2.2.1)
//!
//! This module is a thin wrapper around the V2 builder (Phase 14),
//! which implements the full cross-file call graph pipeline.

use std::path::Path;
use std::time::Instant;

use crate::types::{CallEdge, FunctionInfo, Language, ProjectCallGraph, WorkspaceConfig};
use crate::TldrResult;

use super::builder_v2::{
    build_project_call_graph_v2, BuildConfig, BuildError, CallGraphFocus, FOCUS_SKIP_PREFIX,
};
use super::cross_file_types::CallGraphIR;

/// Build project-wide call graph.
///
/// # Arguments
/// * `root` - Project root directory
/// * `language` - Programming language
/// * `workspace_config` - Optional workspace configuration for multi-root projects
/// * `respect_ignore` - Whether to respect .gitignore/.tldrignore patterns
///
/// # Returns
/// * `Ok(ProjectCallGraph)` - The constructed call graph
/// * `Err(TldrError)` - On file system or parse errors
///
/// # Performance
/// - Target: <5s for 10K LOC
/// - Target: <30s for 100K LOC
pub fn build_project_call_graph(
    root: &Path,
    language: Language,
    workspace_config: Option<&WorkspaceConfig>,
    respect_ignore: bool,
) -> TldrResult<ProjectCallGraph> {
    build_project_call_graph_with_deadline(root, language, workspace_config, respect_ignore, None)
}

/// Build the project-wide call graph, stopping once `deadline` has passed.
///
/// coupling-deadline-v1 (TRDD-YOM9FCHM): `tldr coupling --timeout` could not
/// stop a call graph build that ran for minutes, because the build had no way
/// to be told the budget. Same build as [`build_project_call_graph`] (it shares
/// `build_ir`, so the edges are the same as `tldr calls`); with `deadline` set,
/// the build returns `TldrError::Timeout` once that instant passes. `None` never
/// stops the build.
pub fn build_project_call_graph_with_deadline(
    root: &Path,
    language: Language,
    workspace_config: Option<&WorkspaceConfig>,
    respect_ignore: bool,
    deadline: Option<Instant>,
) -> TldrResult<ProjectCallGraph> {
    let ir = build_ir(
        root,
        language,
        workspace_config,
        respect_ignore,
        None,
        deadline,
    )?;
    Ok(project_graph_from_ir(ir))
}

/// A call graph built for the result cards of a search (see [`CallGraphFocus`]).
pub struct FocusedGraph {
    /// Edges that start or end at a function of a result card are complete; edges
    /// between other files may be missing.
    pub graph: ProjectCallGraph,
    /// The reason the call resolution was skipped (the graph then has no edges).
    pub skipped: Option<String>,
}

/// Build the call graph for a search: parse and index the whole project, but resolve
/// calls only for the files `focus` selects (search-callgraph-scope-v1,
/// TRDD-YH1U942P). Same workspace discovery and type resolution as
/// [`build_project_call_graph`].
pub fn build_project_call_graph_focused(
    root: &Path,
    language: Language,
    respect_ignore: bool,
    focus: CallGraphFocus,
) -> TldrResult<FocusedGraph> {
    let mut ir = build_ir(root, language, None, respect_ignore, Some(focus), None)?;
    let skipped = ir
        .warnings
        .iter()
        .position(|w| w.starts_with(FOCUS_SKIP_PREFIX))
        .map(|at| ir.warnings.swap_remove(at));
    Ok(FocusedGraph {
        graph: project_graph_from_ir(ir),
        skipped,
    })
}

fn build_ir(
    root: &Path,
    language: Language,
    workspace_config: Option<&WorkspaceConfig>,
    respect_ignore: bool,
    focus: Option<CallGraphFocus>,
    deadline: Option<Instant>,
) -> TldrResult<CallGraphIR> {
    let mut config = BuildConfig {
        language: language.as_str().to_string(),
        respect_ignore,
        focus,
        deadline,
        ..Default::default()
    };
    config.use_type_resolution = true;

    // VAL-007: when the caller did not supply an explicit WorkspaceConfig,
    // auto-discover one from filesystem markers (pnpm-workspace.yaml,
    // package.json workspaces, Cargo.toml [workspace], go.work). This lets
    // callers like `tldr impact <func>` resolve imports across a monorepo
    // without having to hand-author a config.
    //
    // Note: passing `Some(&empty)` preserves the current behavior (no
    // workspace expansion) — only `None` triggers discovery.
    let discovered = if workspace_config.is_none() {
        WorkspaceConfig::discover(root)
    } else {
        None
    };
    let effective_config = workspace_config.or(discovered.as_ref());

    if let Some(config_roots) = effective_config {
        if !config_roots.roots.is_empty() {
            config.use_workspace_config = true;
            config.workspace_roots = config_roots.roots.clone();
        }
    }

    build_project_call_graph_v2(root, config).map_err(map_build_error)
}

fn project_graph_from_ir(ir: CallGraphIR) -> ProjectCallGraph {
    let mut graph = ProjectCallGraph::new();
    for edge in ir.edges {
        graph.add_edge(CallEdge {
            src_file: edge.src_file,
            src_func: edge.src_func,
            dst_file: edge.dst_file,
            dst_func: edge.dst_func,
        });
    }
    graph
}

/// Convert a `CallGraphIR` reference to `ProjectCallGraph` without consuming the IR.
///
/// This is useful when the IR needs to be shared between multiple consumers
/// (e.g., coupling analysis needs `ProjectCallGraph` while Tier-2 smell
/// detectors need `CallGraphIR`).
pub fn project_graph_from_ir_ref(ir: &CallGraphIR) -> ProjectCallGraph {
    let mut graph = ProjectCallGraph::new();
    for edge in &ir.edges {
        graph.add_edge(CallEdge {
            src_file: edge.src_file.clone(),
            src_func: edge.src_func.clone(),
            dst_file: edge.dst_file.clone(),
            dst_func: edge.dst_func.clone(),
        });
    }
    graph
}

fn map_build_error(err: BuildError) -> crate::error::TldrError {
    use crate::error::TldrError;
    match err {
        BuildError::RootNotFound(path) => TldrError::PathNotFound(path),
        BuildError::UnsupportedLanguage(lang) => TldrError::UnsupportedLanguage(lang),
        BuildError::WorkspaceConfig(message) => TldrError::InvalidArgs {
            arg: "workspace_config".to_string(),
            message,
            suggestion: None,
        },
        BuildError::Io(err) => TldrError::IoError(err),
        BuildError::ParseError { file, message } => TldrError::ParseError {
            file,
            line: None,
            message,
        },
        BuildError::ThreadPool(message) => TldrError::InvalidArgs {
            arg: "thread_pool".to_string(),
            message,
            suggestion: None,
        },
        BuildError::FeatureNotEnabled { feature, message } => TldrError::InvalidArgs {
            arg: feature,
            message,
            suggestion: None,
        },
        // coupling-deadline-v1 (TRDD-YOM9FCHM): the build passed its deadline.
        // Map it to the existing Timeout error (exit 32) so a caller can tell a
        // timeout apart from a parse or IO failure.
        BuildError::Timeout => {
            TldrError::Timeout("call graph build passed its deadline".to_string())
        }
    }
}

/// Check if a function is likely an entry point based on name/decorators (M23)
pub fn is_entry_point(func: &FunctionInfo) -> bool {
    let name = &func.name;

    // Standard entry point names
    if matches!(
        name.as_str(),
        "main" | "__main__" | "cli" | "app" | "run" | "start" | "setup" | "teardown"
    ) {
        return true;
    }

    // Test functions
    if name.starts_with("test_") || name.starts_with("pytest_") {
        return true;
    }

    // Dunder methods (likely called by Python runtime)
    if name.starts_with("__") && name.ends_with("__") {
        return true;
    }

    // Check decorators for framework entry points
    for decorator in &func.decorators {
        // Flask/FastAPI routes
        if decorator.contains("route")
            || decorator.contains("get")
            || decorator.contains("post")
            || decorator.contains("put")
            || decorator.contains("delete")
            || decorator.contains("patch")
        {
            return true;
        }

        // pytest fixtures
        if decorator.contains("fixture")
            || decorator.contains("pytest")
            || decorator.contains("parametrize")
        {
            return true;
        }

        // Click CLI
        if decorator.contains("command") || decorator.contains("option") {
            return true;
        }

        // Property/staticmethod/classmethod (called by Python)
        if decorator == "property"
            || decorator == "staticmethod"
            || decorator == "classmethod"
            || decorator == "abstractmethod"
        {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_entry_point() {
        let main_func = FunctionInfo {
            name: "main".to_string(),
            params: vec![],
            return_type: None,
            docstring: None,
            is_method: false,
            is_async: false,
            decorators: vec![],
            line_number: 1,
            line_end: 1,
        };
        assert!(is_entry_point(&main_func));

        let test_func = FunctionInfo {
            name: "test_something".to_string(),
            params: vec![],
            return_type: None,
            docstring: None,
            is_method: false,
            is_async: false,
            decorators: vec![],
            line_number: 1,
            line_end: 1,
        };
        assert!(is_entry_point(&test_func));

        let route_func = FunctionInfo {
            name: "get_user".to_string(),
            params: vec![],
            return_type: None,
            docstring: None,
            is_method: false,
            is_async: false,
            decorators: vec!["app.route(\"/user\")".to_string()],
            line_number: 1,
            line_end: 1,
        };
        assert!(is_entry_point(&route_func));

        let normal_func = FunctionInfo {
            name: "helper".to_string(),
            params: vec![],
            return_type: None,
            docstring: None,
            is_method: false,
            is_async: false,
            decorators: vec![],
            line_number: 1,
            line_end: 1,
        };
        assert!(!is_entry_point(&normal_func));
    }

    #[test]
    fn test_project_graph_from_ir_ref_empty() {
        use crate::callgraph::cross_file_types::CallGraphIR;
        use std::path::PathBuf;

        let ir = CallGraphIR::new(PathBuf::from("/tmp"), "python");
        let graph = project_graph_from_ir_ref(&ir);
        assert_eq!(graph.edges().count(), 0);
        // Verify the IR is not consumed - we can still access it
        assert_eq!(ir.language, "python");
    }

    #[test]
    fn test_project_graph_from_ir_ref_preserves_edges() {
        use crate::callgraph::cross_file_types::{CallGraphIR, CallType, CrossFileCallEdge};
        use std::path::PathBuf;

        let mut ir = CallGraphIR::new(PathBuf::from("/tmp"), "python");
        ir.edges.push(CrossFileCallEdge {
            src_file: PathBuf::from("src/a.py"),
            src_func: "func_a".to_string(),
            dst_file: PathBuf::from("src/b.py"),
            dst_func: "func_b".to_string(),
            call_type: CallType::Direct,
            via_import: None,
        });
        ir.edges.push(CrossFileCallEdge {
            src_file: PathBuf::from("src/b.py"),
            src_func: "func_b".to_string(),
            dst_file: PathBuf::from("src/c.py"),
            dst_func: "func_c".to_string(),
            call_type: CallType::Method,
            via_import: Some("c".to_string()),
        });

        let graph = project_graph_from_ir_ref(&ir);

        // Verify edges are converted
        let edges: Vec<_> = graph.edges().collect();
        assert_eq!(edges.len(), 2);

        // Verify IR is still available (not consumed)
        assert_eq!(ir.edges.len(), 2);
        assert_eq!(ir.edges[0].src_func, "func_a");
        assert_eq!(ir.edges[1].dst_func, "func_c");
    }

    #[test]
    fn test_project_graph_from_ir_ref_matches_consuming_version() {
        use crate::callgraph::cross_file_types::{CallGraphIR, CallType, CrossFileCallEdge};
        use std::path::PathBuf;

        // Build two identical IRs
        let make_ir = || {
            let mut ir = CallGraphIR::new(PathBuf::from("/tmp"), "python");
            ir.edges.push(CrossFileCallEdge {
                src_file: PathBuf::from("src/a.py"),
                src_func: "foo".to_string(),
                dst_file: PathBuf::from("src/b.py"),
                dst_func: "bar".to_string(),
                call_type: CallType::Direct,
                via_import: None,
            });
            ir
        };

        let ir1 = make_ir();
        let ir2 = make_ir();

        // Compare borrowing vs consuming
        let graph_ref = project_graph_from_ir_ref(&ir1);
        let graph_own = project_graph_from_ir(ir2);

        let edges_ref: Vec<_> = graph_ref.edges().collect();
        let edges_own: Vec<_> = graph_own.edges().collect();
        assert_eq!(edges_ref.len(), edges_own.len());

        // Both should have the same edge data
        assert_eq!(edges_ref[0].src_file, edges_own[0].src_file);
        assert_eq!(edges_ref[0].src_func, edges_own[0].src_func);
        assert_eq!(edges_ref[0].dst_file, edges_own[0].dst_file);
        assert_eq!(edges_ref[0].dst_func, edges_own[0].dst_func);
    }

    /// TRDD-YU2NWIRK: `.tldrignore` holding the directory pattern `ign/` keeps
    /// `ign/y.py` out of the call graph (it used to take `ign/**` to drop it).
    /// The `a.py -> b.py` edge is the control that the edge paths are spelled
    /// as asserted.
    #[test]
    fn test_tldrignore_directory_pattern_drops_nested_edges() {
        use std::path::PathBuf;

        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("ign")).unwrap();
        std::fs::write(root.join("a.py"), "from b import b\n\ndef a():\n    b()\n").unwrap();
        std::fs::write(root.join("b.py"), "def b():\n    pass\n").unwrap();
        std::fs::write(
            root.join("ign").join("y.py"),
            "from b import b\n\ndef y():\n    b()\n",
        )
        .unwrap();
        std::fs::write(root.join(".tldrignore"), "ign/\n").unwrap();

        let graph = build_project_call_graph(root, Language::Python, None, true).unwrap();
        let edges: Vec<(PathBuf, String)> = graph
            .edges()
            .map(|e| (e.src_file.clone(), e.src_func.clone()))
            .collect();

        assert!(
            edges.contains(&(PathBuf::from("a.py"), "a".to_string())),
            "a.py:a -> b.py:b must be in the graph: {:?}",
            edges
        );
        assert!(
            !edges.iter().any(|(file, _)| file.starts_with("ign")),
            "no edge may start under the ignored directory ign/: {:?}",
            edges
        );
    }

    /// coupling-deadline-v1 (TRDD-YOM9FCHM): two Python files with one
    /// cross-file call, so Step 10 has files to visit and the graph has an edge.
    fn deadline_fixture() -> tempfile::TempDir {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("a.py"),
            "from b import b\n\ndef a():\n    b()\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("b.py"), "def b():\n    pass\n").unwrap();
        dir
    }

    /// coupling-deadline-v1 (TRDD-YOM9FCHM): a deadline that has already passed
    /// stops the build in Step 10 with `BuildError::Timeout`, so the caller gets
    /// no IR and no edges; the public wrapper maps it to `TldrError::Timeout`,
    /// which `tldr coupling` matches. `Instant::now()` is used (not `now - d`,
    /// which can panic): the check is `now >= deadline`, which a later `now()`
    /// always meets.
    #[test]
    fn test_expired_deadline_returns_timeout() {
        let dir = deadline_fixture();
        let config = BuildConfig {
            language: "python".to_string(),
            deadline: Some(Instant::now()),
            ..Default::default()
        };

        let result = build_project_call_graph_v2(dir.path(), config);
        assert!(
            matches!(result, Err(BuildError::Timeout)),
            "an expired deadline must return BuildError::Timeout, not an IR with edges"
        );

        let wrapped = build_project_call_graph_with_deadline(
            dir.path(),
            Language::Python,
            None,
            true,
            Some(Instant::now()),
        );
        assert!(
            matches!(wrapped, Err(crate::TldrError::Timeout(_))),
            "the wrapper must return TldrError::Timeout and no graph"
        );
    }

    /// coupling-deadline-v1 (TRDD-YOM9FCHM): with no deadline (the default,
    /// `None`) the build is unchanged, and a deadline that does not pass during
    /// the build gives the same edges as the default, so the per-file check does
    /// not alter the output (edges compared as sets). The last check pins that
    /// `build_project_call_graph` keeps delegating to the wrapper with `None`
    /// (on its own it would not test the deadline check, which `None` skips).
    #[test]
    fn test_no_deadline_matches_default_build() {
        use std::collections::HashSet;

        let dir = deadline_fixture();
        let default_config = BuildConfig {
            language: "python".to_string(),
            ..Default::default()
        };
        assert!(
            default_config.deadline.is_none(),
            "the default must be no deadline"
        );
        let far_config = BuildConfig {
            language: "python".to_string(),
            deadline: Instant::now().checked_add(std::time::Duration::from_secs(3600)),
            ..Default::default()
        };
        assert!(far_config.deadline.is_some());

        let default_ir = build_project_call_graph_v2(dir.path(), default_config).unwrap();
        let far_ir = build_project_call_graph_v2(dir.path(), far_config).unwrap();

        let default_edges: HashSet<_> = default_ir.edges.iter().cloned().collect();
        let far_edges: HashSet<_> = far_ir.edges.iter().cloned().collect();
        assert!(
            !default_edges.is_empty(),
            "the fixture must produce edges, or the comparison proves nothing"
        );
        assert_eq!(default_edges, far_edges);

        // The old entry point must keep delegating with `None`: its edges equal
        // the wrapper called with `None`.
        let old_graph = build_project_call_graph(dir.path(), Language::Python, None, true).unwrap();
        let none_graph =
            build_project_call_graph_with_deadline(dir.path(), Language::Python, None, true, None)
                .unwrap();
        let old_edges: HashSet<_> = old_graph.edges().cloned().collect();
        let none_edges: HashSet<_> = none_graph.edges().cloned().collect();
        assert!(!old_edges.is_empty());
        assert_eq!(old_edges, none_edges);
    }
}
