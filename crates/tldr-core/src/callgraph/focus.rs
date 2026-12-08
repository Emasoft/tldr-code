//! Step 10 file selection for a focused call-graph build
//! (search-callgraph-scope-v1, TRDD-YH1U942P).
//!
//! `tldr search` only shows the callers and callees of its result cards. The V2
//! builder parses every file and builds the project-wide function, class and
//! module indices (alias slots are first-writer-wins and Go interface dispatch
//! reads the whole class index, so those stay whole), but resolving the calls of
//! every file (Step 10) is only needed for the files that can contribute an edge
//! that starts or ends at a result function:
//!
//! - a result file (its calls give the callees);
//! - a file that defines a function named like a result (`try_enrich_with_callgraph`
//!   falls back to a same-named function of another file, so its edges must exist);
//! - a file whose parsed calls name a result function, the class that holds one
//!   (constructor calls), or an alias of either, or whose imports bring such a
//!   name in.
//!
//! The test is by NAME, never by resolved target, so it is meant to include more
//! files than needed, not fewer. Renames it follows: `from m import f as g`
//! (`ImportDef::aliases`) and the local name of a default or namespace import of a
//! result file's module, both per importing file; and, project-wide, what a
//! re-export barrel (a file with no function and no call) hands on under another
//! name (`pkg/__init__.py`, `export { f as g } from`). Not followed: a rename by
//! assignment (`g = f`) or by `getattr`, and a default export re-exported by a
//! barrel under a name that is not in its import list.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::cross_file_types::{CallSite, FileIR, FuncDef, ImportDef};
use super::types::CallGraphFocus;

/// Which files Step 10 resolves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FocusSelection {
    /// Every file (no focus, or the focus cannot be applied safely).
    All,
    /// Only these files, sorted.
    Files(Vec<PathBuf>),
    /// The needed set has this many files, more than `max_files`: skip Step 10.
    TooMany(usize),
}

fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.strip_prefix("./").unwrap_or(&text).to_string()
}

/// Identifier-like pieces of a call target or name: `pkg.mod.f`, `Foo::new`, `a/b`.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|t| !t.is_empty())
}

/// True when any identifier of an import module path (`./f1`, `./lib.js`, `pkg.mod`,
/// `crate::a::b`, `..x`) is one of `stems`. Any token, not the last: `./lib.js` ends in `js`.
fn module_hits(module: &str, stems: &HashSet<String>) -> bool {
    tokens(module).any(|t| stems.contains(t))
}

/// The names a file answers to as an import target: its stem, and for
/// `__init__`, `index` and `mod` also its folder name.
fn file_stems(path: &Path) -> Vec<String> {
    let mut stems = Vec::new();
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        stems.push(stem.to_string());
        if matches!(stem, "__init__" | "index" | "mod") {
            if let Some(dir) = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
            {
                stems.push(dir.to_string());
            }
        }
    }
    stems
}

fn has_hit(file: &FileIR, names: &HashSet<String>, result_stems: &HashSet<String>) -> bool {
    has_hit_in(&file.imports, &file.calls, names, result_stems)
}

/// [`has_hit`] on the parts of a file it reads, so a file that is only parsed (not yet a
/// `FileIR`) can be tested. Growing `names` can only add hits, never remove one.
fn has_hit_in(
    imports: &[ImportDef],
    calls: &HashMap<String, Vec<CallSite>>,
    names: &HashSet<String>,
    result_stems: &HashSet<String>,
) -> bool {
    // Names bound only inside this file: `from m import f as g`, and the local name
    // of a default or namespace import of a result file's module. They stay local:
    // the same alias spelled in thousands of files must not pull in all of them.
    let mut local: HashSet<&str> = HashSet::new();
    for imp in imports {
        if let Some(aliases) = &imp.aliases {
            for (alias, orig) in aliases {
                if names.contains(orig) {
                    local.insert(alias);
                }
            }
        }
        if module_hits(&imp.module, result_stems) {
            local.extend(imp.alias.iter().map(String::as_str));
            if imp.is_default {
                local.extend(imp.names.iter().map(String::as_str));
            }
        }
    }
    let named = |t: &str| names.contains(t) || local.contains(t);
    calls
        .values()
        .flatten()
        .any(|call| tokens(&call.target).any(named))
        || imports.iter().any(|imp| {
            imp.names.iter().any(|n| names.contains(n))
                || imp
                    .aliases
                    .iter()
                    .flatten()
                    .any(|(_, orig)| names.contains(orig))
        })
}

/// What a focused build knows BEFORE it parses, to stop early when the graph will be
/// skipped anyway (search-callgraph-scope-v1, TRDD-YH1U942P).
///
/// `select_step10_files` needs every file parsed, but only to count the files that need
/// call resolution. A file that defines a function named like a result, or whose calls or
/// imports name one, is needed no matter what else is in the project, and this test uses
/// the result names alone: the full selection adds class names and re-export renames, so
/// it only ever grows (`has_hit_in` is monotone in `names`). So the number of files that
/// pass [`EarlySkip::is_needed`] is a lower bound of the selection, and once it is above
/// `max_files` the selection is `TooMany` however the rest of the project parses.
pub(crate) struct EarlySkip {
    names: HashSet<String>,
    stems: HashSet<String>,
    pub(crate) max_files: usize,
}

impl EarlySkip {
    /// `None` when the focus names no function or no file: `select_step10_files` then
    /// resolves every file and only the file count decides, after the parse.
    pub(crate) fn new(focus: &CallGraphFocus) -> Option<Self> {
        if focus.names.is_empty() || focus.files.is_empty() {
            return None;
        }
        let names: HashSet<String> = focus
            .names
            .iter()
            .flat_map(|n| tokens(n).map(str::to_string))
            .collect();
        let stems: HashSet<String> = focus.files.iter().flat_map(|f| file_stems(f)).collect();
        Some(Self {
            names,
            stems,
            max_files: focus.max_files,
        })
    }

    /// True when a parsed file is certain to be in the selection of `select_step10_files`.
    pub(crate) fn is_needed(
        &self,
        funcs: &[FuncDef],
        imports: &[ImportDef],
        calls: &HashMap<String, Vec<CallSite>>,
    ) -> bool {
        funcs.iter().any(|f| self.names.contains(&f.name))
            || has_hit_in(imports, calls, &self.names, &self.stems)
    }
}

/// Pick the files Step 10 must resolve for `focus` out of `files`.
pub(crate) fn select_step10_files(
    files: &HashMap<PathBuf, FileIR>,
    focus: &CallGraphFocus,
) -> FocusSelection {
    // "No narrowing" is still bounded by the cap: more files than `max_files` skip Step 10.
    let everything = || {
        if files.len() > focus.max_files {
            FocusSelection::TooMany(files.len())
        } else {
            FocusSelection::All
        }
    };
    let by_key: HashMap<String, &PathBuf> = files.keys().map(|p| (path_key(p), p)).collect();
    let mut result_files: Vec<&PathBuf> = Vec::with_capacity(focus.files.len());
    for f in &focus.files {
        match by_key.get(&path_key(f)) {
            Some(p) => result_files.push(p),
            // A result file the graph does not hold (unreadable, filtered, or spelled
            // differently): do not guess, resolve everything (still under the cap).
            None => return everything(),
        }
    }
    if focus.names.is_empty() || result_files.is_empty() {
        return everything();
    }

    let result_names: HashSet<String> = focus
        .names
        .iter()
        .flat_map(|n| tokens(n).map(str::to_string))
        .collect();
    let mut names = result_names.clone();

    // Constructor calls name the class, not `__init__`/`new`/`constructor`.
    for path in &result_files {
        if let Some(file) = files.get(*path) {
            for func in &file.funcs {
                if result_names.contains(&func.name) {
                    if let Some(class) = &func.class_name {
                        names.insert(class.clone());
                    }
                }
            }
        }
    }

    // The folder/file names an import can point at a result file by.
    let mut result_stems: HashSet<String> = HashSet::new();
    for path in &result_files {
        result_stems.extend(file_stems(path));
    }

    // A re-export barrel (`pkg/__init__.py`, `index.ts`: no function, no call) hands
    // a result on under another name. Follow its renames to a fixed point; they join
    // the project-wide `names`. Every other rename (`import f as g`) is local to the
    // importing file and is handled in `has_hit`.
    let barrels: Vec<&FileIR> = files
        .values()
        .filter(|f| f.funcs.is_empty() && f.calls.values().all(Vec::is_empty))
        .collect();
    loop {
        let before = names.len();
        for barrel in &barrels {
            for imp in &barrel.imports {
                let related = imp.names.iter().any(|n| names.contains(n))
                    || imp
                        .aliases
                        .iter()
                        .flatten()
                        .any(|(_, orig)| names.contains(orig))
                    || (imp.is_default && module_hits(&imp.module, &result_stems));
                if related {
                    names.extend(imp.names.iter().cloned());
                    names.extend(imp.alias.iter().cloned());
                    if let Some(aliases) = &imp.aliases {
                        names.extend(aliases.keys().cloned());
                    }
                }
            }
        }
        if names.len() == before {
            break;
        }
    }

    let mut selected: Vec<PathBuf> = files
        .iter()
        .filter(|(path, file)| {
            result_files.contains(path)
                || file.funcs.iter().any(|f| result_names.contains(&f.name))
                || has_hit(file, &names, &result_stems)
        })
        .map(|(path, _)| path.clone())
        .collect();
    selected.sort();

    if selected.len() > focus.max_files {
        FocusSelection::TooMany(selected.len())
    } else if selected.len() == files.len() {
        FocusSelection::All
    } else {
        FocusSelection::Files(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::callgraph::cross_file_types::{CallSite, FuncDef, ImportDef};

    fn file(path: &str, funcs: &[&str], calls: &[&str]) -> (PathBuf, FileIR) {
        let mut ir = FileIR::new(PathBuf::from(path));
        for name in funcs {
            ir.funcs.push(FuncDef::function(*name, 1, 2));
        }
        if !calls.is_empty() {
            let sites = calls
                .iter()
                .map(|t| CallSite::direct("caller", *t, Some(1)))
                .collect();
            ir.calls.insert("caller".to_string(), sites);
        }
        (PathBuf::from(path), ir)
    }

    fn focus(files: &[&str], names: &[&str], max_files: usize) -> CallGraphFocus {
        CallGraphFocus {
            files: files.iter().map(PathBuf::from).collect(),
            names: names.iter().map(|s| s.to_string()).collect(),
            max_files,
        }
    }

    #[test]
    fn keeps_result_callers_and_drops_unrelated_files() {
        let files: HashMap<_, _> = [
            file("a.py", &["target"], &[]),
            file("b.py", &["user"], &["mod.target"]),
            file("c.py", &["noise"], &["print"]),
        ]
        .into_iter()
        .collect();
        let got = select_step10_files(&files, &focus(&["a.py"], &["target"], 10));
        assert_eq!(
            got,
            FocusSelection::Files(vec![PathBuf::from("a.py"), PathBuf::from("b.py")])
        );
    }

    #[test]
    fn follows_an_import_alias_and_a_same_named_definition() {
        let mut files: HashMap<_, _> = [
            file("a.py", &["target"], &[]),
            file("b.py", &["user"], &["renamed"]),
            file("c.py", &["target"], &[]),
            file("d.py", &["noise"], &["print"]),
        ]
        .into_iter()
        .collect();
        let mut imp = ImportDef::from_import("a", vec!["target".to_string()]);
        imp.aliases = Some(HashMap::from([(
            "renamed".to_string(),
            "target".to_string(),
        )]));
        // ubs:ignore - unit-test fixture: "b.py" is one of the four files built above.
        files
            .get_mut(&PathBuf::from("b.py"))
            .expect("b.py is in the fixture")
            .imports
            .push(imp);
        let got = select_step10_files(&files, &focus(&["a.py"], &["target"], 10));
        assert_eq!(
            got,
            FocusSelection::Files(vec![
                PathBuf::from("a.py"),
                PathBuf::from("b.py"),
                PathBuf::from("c.py"),
            ])
        );
    }

    #[test]
    fn follows_a_rename_handed_on_by_a_reexport_barrel() {
        // pkg/__init__.py (no function, no call) renames `target`; user.py calls the
        // new name; noise.py does not.
        let mut files: HashMap<_, _> = [
            file("pkg/impl.py", &["target"], &[]),
            file("pkg/__init__.py", &[], &[]),
            file("user.py", &["user"], &["renamed_t"]),
            file("noise.py", &["noise"], &["print"]),
        ]
        .into_iter()
        .collect();
        let mut barrel = ImportDef::from_import("pkg.impl", vec!["target".to_string()]);
        barrel.aliases = Some(HashMap::from([(
            "renamed_t".to_string(),
            "target".to_string(),
        )]));
        // ubs:ignore - unit-test fixture lookup: the barrel is inserted above.
        files
            .get_mut(&PathBuf::from("pkg/__init__.py"))
            .expect("barrel is in the fixture")
            .imports
            .push(barrel);
        let got = select_step10_files(&files, &focus(&["pkg/impl.py"], &["target"], 10));
        assert_eq!(
            got,
            FocusSelection::Files(vec![
                PathBuf::from("pkg/__init__.py"),
                PathBuf::from("pkg/impl.py"),
                PathBuf::from("user.py"),
            ])
        );
    }

    #[test]
    fn reports_too_many_and_a_missing_result_file() {
        let files: HashMap<_, _> = [
            file("a.py", &["target"], &[]),
            file("b.py", &["user"], &["target"]),
            file("c.py", &["noise"], &["print"]),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            select_step10_files(&files, &focus(&["a.py"], &["target"], 1)),
            FocusSelection::TooMany(2)
        );
        assert_eq!(
            select_step10_files(&files, &focus(&["gone.py"], &["target"], 10)),
            FocusSelection::All
        );
        // The "cannot narrow" fallbacks obey the cap too: 3 files, cap 2.
        assert_eq!(
            select_step10_files(&files, &focus(&["gone.py"], &["target"], 2)),
            FocusSelection::TooMany(3)
        );
        assert_eq!(
            select_step10_files(&files, &focus(&["a.py"], &[], 2)),
            FocusSelection::TooMany(3)
        );
    }

    #[test]
    fn early_skip_counts_only_files_the_full_selection_also_keeps() {
        // search-callgraph-scope-v1 (TRDD-YH1U942P): `EarlySkip::is_needed` is a lower
        // bound of `select_step10_files`, so an early stop never skips a graph the
        // full selection would have built.
        let files: HashMap<_, _> = [
            file("a.py", &["target"], &[]),
            file("b.py", &["user"], &["mod.target"]),
            file("c.py", &["noise"], &["print"]),
            file("d.py", &["other"], &["target"]),
        ]
        .into_iter()
        .collect();
        let f = focus(&["a.py"], &["target"], 10);
        let early = EarlySkip::new(&f).expect("a focus with files and names");
        let needed: Vec<PathBuf> = {
            let mut v: Vec<PathBuf> = files
                .iter()
                .filter(|(_, ir)| early.is_needed(&ir.funcs, &ir.imports, &ir.calls))
                .map(|(p, _)| p.clone())
                .collect();
            v.sort();
            v
        };
        assert_eq!(
            needed,
            vec![
                PathBuf::from("a.py"),
                PathBuf::from("b.py"),
                PathBuf::from("d.py")
            ]
        );
        match select_step10_files(&files, &f) {
            FocusSelection::Files(sel) => assert!(needed.iter().all(|p| sel.contains(p))),
            other => panic!("unexpected selection: {other:?}"),
        }
        // No names or no files: no early decision.
        assert!(EarlySkip::new(&focus(&[], &["target"], 1)).is_none());
        assert!(EarlySkip::new(&focus(&["a.py"], &[], 1)).is_none());
    }
}
