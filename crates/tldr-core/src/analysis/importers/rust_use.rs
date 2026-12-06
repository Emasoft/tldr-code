//! Rust importers of a FILE target for [`super::find_importers_of_file`]
//! (whatbreaks-rust-v1, TRDD-PVG9CZPB).
//!
//! A Rust file is a module by layout: `x.rs` or `x/mod.rs`, whose child
//! modules sit in `x/` (the folder of the file for a `mod.rs`, `lib.rs`,
//! `main.rs` or a `src/bin/*.rs` crate root). A file imports the target when
//!
//! - it declares it: `mod x;` (the DECLARING file is the importer; an inline
//!   `mod x { .. }` is not), or
//! - a `use` path (groups, globs, `as`, `pub use` and `pub(crate) use`
//!   expanded) or an inline path (`crate::a::b()`, `super::a::B`) walks to
//!   it. A path is walked from `crate` (the importer's own crate: the nearest
//!   Cargo.toml above it), `self`, `super`, the library name of the target's
//!   crate (a binary using its library: `use my_app::cache::X`), or a child
//!   module of the importer's module (2018 relative `use cache::X`). The
//!   walk goes down module FILES as long as a segment names one; the deepest
//!   module file reached is what the path imports (the rest are items), so
//!   `use crate::cache::L1Cache` imports `cache.rs`, not a `L1Cache.rs`.
//!
//! Not supported, so a miss: `#[path = ".."]` modules, `[lib]`/`[[bin]]`
//! `path` keys, 2015-edition crate-relative `use`, `extern crate x as y`,
//! `$crate`, paths inside macro arguments, `mod` declarations under `cfg`
//! that name a different file, and modules declared in one file and placed
//! in another.
//!
//! The scan returns the first import found, in source order, like the
//! other languages. A file is never its own importer.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tree_sitter::Node;

use crate::ast::parser::parse_file_with_lang_threadlocal;
use crate::types::{ImporterInfo, Language};
use crate::TldrResult;

/// A crate (Cargo package) found by its Cargo.toml.
struct CrateInfo {
    dir: PathBuf,
    /// The name other crates use for its library (`[lib] name`, else the
    /// package name with `-` as `_`).
    lib_name: String,
}

/// A child module file and the folder ITS children live in.
#[derive(Clone)]
struct Child {
    file: PathBuf,
    dir: PathBuf,
}

/// The library of the target's crate, importable by name.
struct TargetLib {
    name: String,
    src_dir: PathBuf,
    root_file: PathBuf,
}

/// Where a file sits in its crate.
struct Layout {
    /// Folder of the crate root file; children of the root live here.
    root_dir: PathBuf,
    root_file: Option<PathBuf>,
    /// Module path of the file (`[]` for a crate root).
    module: Vec<String>,
    /// A `mod.rs` or a crate root: its children live next to it.
    mod_rs_style: bool,
}

pub(super) struct RustScan {
    target_lib: Option<TargetLib>,
    /// File name of the target: a cheap filter before any canonicalization.
    target_name: Option<OsString>,
    crates: Mutex<HashMap<PathBuf, Option<Arc<CrateInfo>>>>,
    children: Mutex<HashMap<(PathBuf, String), Option<Child>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl RustScan {
    /// `target` is the canonical absolute target file.
    pub(super) fn new(target: Option<&Path>) -> Self {
        let mut scan = Self {
            target_lib: None,
            target_name: target.and_then(|t| t.file_name()).map(OsString::from),
            crates: Mutex::new(HashMap::new()),
            children: Mutex::new(HashMap::new()),
        };
        let target_lib = target.and_then(|t| scan.target_lib_of(t));
        scan.target_lib = target_lib;
        scan
    }

    /// The library name the target can be imported by, when it is a module of
    /// its crate's library (under `src/`, not `src/bin/`, with a `src/lib.rs`).
    fn target_lib_of(&self, target: &Path) -> Option<TargetLib> {
        let krate = self.crate_of(target.parent()?)?;
        let src_dir = krate.dir.join("src");
        let root_file = src_dir.join("lib.rs");
        let rel = target.strip_prefix(&src_dir).ok()?;
        if rel.starts_with("bin") || !root_file.is_file() {
            return None;
        }
        Some(TargetLib {
            name: krate.lib_name.clone(),
            src_dir,
            root_file,
        })
    }

    /// The crate `dir` belongs to: the nearest Cargo.toml with a `[package]`.
    fn crate_of(&self, dir: &Path) -> Option<Arc<CrateInfo>> {
        if let Some(cached) = lock(&self.crates).get(dir) {
            return cached.clone();
        }
        let found = if dir.join("Cargo.toml").is_file() {
            parse_manifest(dir).map(Arc::new)
        } else {
            None
        };
        let found = match found {
            Some(krate) => Some(krate),
            None => dir.parent().and_then(|parent| self.crate_of(parent)),
        };
        lock(&self.crates).insert(dir.to_path_buf(), found.clone());
        found
    }

    /// The module file `name` under `dir` (`name.rs`, else `name/mod.rs`).
    fn child(&self, dir: &Path, name: &str) -> Option<Child> {
        let key = (dir.to_path_buf(), name.to_string());
        if let Some(cached) = lock(&self.children).get(&key) {
            return cached.clone();
        }
        let flat = dir.join(format!("{name}.rs"));
        let nested = dir.join(name).join("mod.rs");
        let found = if flat.is_file() {
            Some(Child {
                file: flat,
                dir: dir.join(name),
            })
        } else if nested.is_file() {
            Some(Child {
                file: nested,
                dir: dir.join(name),
            })
        } else {
            None
        };
        lock(&self.children).insert(key, found.clone());
        found
    }

    /// Walk `segments` down module files from the crate root; the deepest
    /// module file reached and how many segments were consumed.
    fn walk(
        &self,
        root_dir: &Path,
        root_file: Option<&Path>,
        segments: &[String],
    ) -> (Option<PathBuf>, usize) {
        let mut file = root_file.map(Path::to_path_buf);
        let mut dir = root_dir.to_path_buf();
        let mut consumed = 0;
        for segment in segments {
            let Some(child) = self.child(&dir, segment) else {
                break;
            };
            file = Some(child.file);
            dir = child.dir;
            consumed += 1;
        }
        (file, consumed)
    }

    /// The first import of the target in `file` (`reported` is the path the
    /// walk gave it, `file` its canonical-root-based absolute form), or
    /// `None`.
    pub(super) fn scan_file(
        &self,
        reported: &Path,
        file: &Path,
        is_target: &dyn Fn(&Path) -> bool,
    ) -> TldrResult<Option<ImporterInfo>> {
        if is_target(file) {
            return Ok(None);
        }
        let (tree, source, _) = parse_file_with_lang_threadlocal(file, Some(Language::Rust))?;
        let krate = file.parent().and_then(|dir| self.crate_of(dir));
        let layout = krate.as_ref().and_then(|krate| layout_of(&krate.dir, file));
        let ctx = Ctx {
            scan: self,
            file,
            is_target,
            layout,
        };
        let mut inline = Vec::new();
        let hit = ctx.find(&tree.root_node(), source.as_bytes(), &mut inline);
        Ok(hit.map(|row| {
            let statement = source.lines().nth(row).unwrap_or("").trim().to_string();
            ImporterInfo {
                file: reported.to_path_buf(),
                line: u32::try_from(row + 1).unwrap_or(u32::MAX),
                import_statement: statement,
            }
        }))
    }
}

struct Ctx<'a> {
    scan: &'a RustScan,
    file: &'a Path,
    is_target: &'a dyn Fn(&Path) -> bool,
    layout: Option<Layout>,
}

impl Ctx<'_> {
    /// Source row of the first import of the target below `node`.
    fn find(&self, node: &Node, source: &[u8], inline: &mut Vec<String>) -> Option<usize> {
        match node.kind() {
            "use_declaration" => {
                let argument = node.child_by_field_name("argument")?;
                let mut paths = Vec::new();
                collect_use_paths(&argument, source, &[], &mut paths);
                return paths
                    .iter()
                    .any(|path| self.path_hits(path, inline, true))
                    .then(|| node.start_position().row);
            }
            "mod_item" => {
                let name = text(&node.child_by_field_name("name")?, source);
                if node.child_by_field_name("body").is_some() {
                    inline.push(name);
                    let hit = self.find_in_children(node, source, inline);
                    inline.pop();
                    return hit;
                }
                return (!has_path_attribute(node, source) && self.declares(&name, inline))
                    .then(|| node.start_position().row);
            }
            "scoped_identifier" | "scoped_type_identifier" => {
                if let Some(segments) = flatten_path(node, source) {
                    // The whole path is judged; its prefixes add nothing.
                    return self
                        .path_hits(&segments, inline, false)
                        .then(|| node.start_position().row);
                }
                // why: a path with generics (`crate::a::B::<T>::new`) is not flat;
                // its parts, type arguments included, are judged one by one below.
            }
            _ => {}
        }
        self.find_in_children(node, source, inline)
    }

    fn find_in_children(
        &self,
        node: &Node,
        source: &[u8],
        inline: &mut Vec<String>,
    ) -> Option<usize> {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if let Some(row) = self.find(&child, source, inline) {
                return Some(row);
            }
        }
        None
    }

    /// Whether `mod name;` written in this file (inside the inline modules
    /// `inline`) declares the target.
    fn declares(&self, name: &str, inline: &[String]) -> bool {
        let Some(parent) = self.file.parent() else {
            return false;
        };
        let mod_rs_style = self.layout.as_ref().map_or_else(
            || {
                matches!(
                    self.file.file_name().and_then(|n| n.to_str()),
                    Some("mod.rs" | "lib.rs" | "main.rs")
                )
            },
            |layout| layout.mod_rs_style,
        );
        let mut dir = if mod_rs_style {
            parent.to_path_buf()
        } else {
            match self.file.file_stem() {
                Some(stem) => parent.join(stem),
                None => return false,
            }
        };
        for segment in inline {
            dir = dir.join(segment);
        }
        self.scan
            .child(&dir, name)
            .is_some_and(|child| self.names_target(&child.file))
    }

    /// Whether the module path `segments` (a `use` leaf or an inline path)
    /// imports the target. `use_path`: a bare first segment may be a child
    /// module in scope (only in `use`; an inline path needs an explicit
    /// `crate`, `self`, `super` or library name).
    fn path_hits(&self, segments: &[String], inline: &[String], use_path: bool) -> bool {
        let Some(first) = segments.first() else {
            return false;
        };
        let lib_name = self.scan.target_lib.as_ref().map(|lib| lib.name.as_str());
        // `::name::..` names a crate only.
        let (absolute, segments) = match first.as_str() {
            "" => (true, &segments[1..]),
            _ => (false, segments),
        };
        let Some(first) = segments.first() else {
            return false;
        };
        let current = |layout: &Layout| -> Vec<String> {
            layout.module.iter().chain(inline.iter()).cloned().collect()
        };
        let reached = if !absolute && first == "crate" {
            let Some(layout) = &self.layout else {
                return false;
            };
            self.scan
                .walk(
                    &layout.root_dir,
                    layout.root_file.as_deref(),
                    &segments[1..],
                )
                .0
        } else if !absolute && first == "self" {
            let Some(layout) = &self.layout else {
                return false;
            };
            let mut path = current(layout);
            path.extend_from_slice(&segments[1..]);
            self.scan
                .walk(&layout.root_dir, layout.root_file.as_deref(), &path)
                .0
        } else if !absolute && first == "super" {
            let Some(layout) = &self.layout else {
                return false;
            };
            let mut path = current(layout);
            let mut rest = segments;
            while rest.first().is_some_and(|s| s == "super") {
                if path.pop().is_none() {
                    return false;
                }
                rest = &rest[1..];
            }
            path.extend_from_slice(rest);
            self.scan
                .walk(&layout.root_dir, layout.root_file.as_deref(), &path)
                .0
        } else if Some(first.as_str()) == lib_name {
            let Some(lib) = &self.scan.target_lib else {
                return false;
            };
            self.scan
                .walk(&lib.src_dir, Some(&lib.root_file), &segments[1..])
                .0
        } else if use_path && !absolute {
            let Some(layout) = &self.layout else {
                return false;
            };
            let mut path = current(layout);
            let base = path.len();
            path.extend_from_slice(segments);
            let (file, consumed) =
                self.scan
                    .walk(&layout.root_dir, layout.root_file.as_deref(), &path);
            if consumed <= base {
                return false;
            }
            file
        } else {
            return false;
        };
        reached.is_some_and(|file| self.names_target(&file))
    }

    fn names_target(&self, file: &Path) -> bool {
        if let Some(name) = &self.scan.target_name {
            if file.file_name() != Some(name.as_os_str()) {
                return false;
            }
        }
        (self.is_target)(file)
            || file
                .canonicalize()
                .is_ok_and(|canonical| (self.is_target)(&canonical))
    }
}

/// The nearest manifest's package, `None` for a manifest without `[package]`.
fn parse_manifest(dir: &Path) -> Option<CrateInfo> {
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    let mut section = String::new();
    let (mut package, mut lib) = (None, None);
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        let Some(value) = line
            .strip_prefix("name")
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix('='))
            .map(str::trim)
            .and_then(|rest| rest.strip_prefix('"'))
            .and_then(|rest| rest.split('"').next())
        else {
            continue;
        };
        match section.as_str() {
            "package" => package = Some(value.to_string()),
            "lib" => lib = Some(value.to_string()),
            _ => {}
        }
    }
    let package = package?;
    Some(CrateInfo {
        dir: dir.to_path_buf(),
        lib_name: lib.unwrap_or(package).replace('-', "_"),
    })
}

/// Where `file` sits in the crate at `crate_dir`: `src/` (library and
/// `main.rs`), `src/bin/*.rs` and `src/bin/*/` (one crate each), and the
/// top-level files of `tests/`, `examples/`, `benches/`.
fn layout_of(crate_dir: &Path, file: &Path) -> Option<Layout> {
    let rel = file.strip_prefix(crate_dir).ok()?;
    let parts: Vec<&str> = rel
        .components()
        .map(|c| c.as_os_str().to_str())
        .collect::<Option<_>>()?;
    let own_root = |dir: PathBuf| Layout {
        root_dir: dir,
        root_file: Some(file.to_path_buf()),
        module: Vec::new(),
        mod_rs_style: true,
    };
    // A folder crate root (`src/bin/<dir>/`, `src/`) with the module path of
    // `rest` below it.
    let below = |root_dir: PathBuf, root_names: &[&str], rest: &[&str]| {
        let module = module_path(rest, root_names);
        let root_file = if module.is_empty() {
            Some(file.to_path_buf())
        } else {
            root_names
                .iter()
                .map(|name| root_dir.join(name))
                .find(|p| p.is_file())
        };
        Layout {
            mod_rs_style: module.is_empty() || rest.last() == Some(&"mod.rs"),
            root_dir,
            root_file,
            module,
        }
    };
    match parts.as_slice() {
        ["src", "bin", name] if name.ends_with(".rs") => Some(own_root(crate_dir.join("src/bin"))),
        ["src", "bin", dir, rest @ ..] if !rest.is_empty() => Some(below(
            crate_dir.join("src/bin").join(dir),
            &["main.rs"],
            rest,
        )),
        ["src", rest @ ..] if !rest.is_empty() => {
            Some(below(crate_dir.join("src"), &["lib.rs", "main.rs"], rest))
        }
        [top @ ("tests" | "examples" | "benches"), name] if name.ends_with(".rs") => {
            Some(own_root(crate_dir.join(top)))
        }
        _ => None,
    }
}

/// `a/b/c.rs` -> `[a, b, c]`; `a/b/mod.rs` -> `[a, b]`; `root_name` (the root
/// file inside a bin folder) -> `[]`.
fn module_path(parts: &[&str], root_names: &[&str]) -> Vec<String> {
    let mut module: Vec<String> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if i + 1 == parts.len() {
            if *part == "mod.rs" || (parts.len() == 1 && root_names.contains(part)) {
                break;
            }
            module.push(part.strip_suffix(".rs").unwrap_or(part).to_string());
        } else {
            module.push((*part).to_string());
        }
    }
    module
}

fn text(node: &Node, source: &[u8]) -> String {
    node.utf8_text(source).unwrap_or("").to_string()
}

fn is_ident(segment: &str) -> bool {
    !segment.is_empty() && segment.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// `a::b::c` as segments (a leading `::` is a leading empty segment); `None`
/// when a segment is not a plain identifier (generics, macros, `$crate`).
fn flatten_path(node: &Node, source: &[u8]) -> Option<Vec<String>> {
    let raw: String = text(node, source)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let segments: Vec<String> = raw.split("::").map(str::to_string).collect();
    let body = match segments.first() {
        Some(first) if first.is_empty() => &segments[1..],
        _ => &segments[..],
    };
    if body.is_empty() || !body.iter().all(|s| is_ident(s)) {
        return None;
    }
    Some(segments)
}

/// Every module path a use tree names, groups expanded (`use a::{b, c::d}` is
/// `a::b` and `a::c::d`); a glob and `self` name the prefix itself.
fn collect_use_paths(node: &Node, source: &[u8], prefix: &[String], out: &mut Vec<Vec<String>>) {
    let join = |tail: Vec<String>| -> Vec<String> {
        let mut path = prefix.to_vec();
        path.extend(tail);
        path
    };
    match node.kind() {
        "identifier" | "crate" | "super" => out.push(join(vec![text(node, source)])),
        "self" => out.push(if prefix.is_empty() {
            vec!["self".to_string()]
        } else {
            prefix.to_vec()
        }),
        "scoped_identifier" => {
            if let Some(segments) = flatten_path(node, source) {
                out.push(join(segments));
            }
        }
        "use_as_clause" => {
            if let Some(path) = node.child_by_field_name("path") {
                collect_use_paths(&path, source, prefix, out);
            }
        }
        "scoped_use_list" => {
            let mut new_prefix = prefix.to_vec();
            if let Some(path) = node.child_by_field_name("path") {
                match flatten_path(&path, source) {
                    Some(segments) => new_prefix.extend(segments),
                    None => return,
                }
            }
            if let Some(list) = node.child_by_field_name("list") {
                collect_use_paths(&list, source, &new_prefix, out);
            }
        }
        "use_list" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                collect_use_paths(&child, source, prefix, out);
            }
        }
        "use_wildcard" => {
            let mut new_prefix = prefix.to_vec();
            let mut cursor = node.walk();
            let path = node.named_children(&mut cursor).next();
            if let Some(path) = path {
                match flatten_path(&path, source) {
                    Some(segments) => new_prefix.extend(segments),
                    None => return,
                }
            }
            if !new_prefix.is_empty() {
                out.push(new_prefix);
            }
        }
        _ => {}
    }
}

/// Whether a `#[path = ".."]` attribute sits on the `mod` item.
fn has_path_attribute(node: &Node, source: &[u8]) -> bool {
    let mut sibling = node.prev_sibling();
    while let Some(previous) = sibling {
        match previous.kind() {
            "attribute_item" => {
                let attribute: String = text(&previous, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if attribute.starts_with("#[path=") {
                    return true;
                }
            }
            "line_comment" | "block_comment" => {}
            _ => return false,
        }
        sibling = previous.prev_sibling();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_paths_by_layout() {
        assert_eq!(module_path(&["a", "b.rs"], &["lib.rs"]), vec!["a", "b"]);
        assert_eq!(module_path(&["a", "mod.rs"], &["lib.rs"]), vec!["a"]);
        assert!(module_path(&["lib.rs"], &["lib.rs", "main.rs"]).is_empty());
        // a file named main.rs below a folder is a module, not a root
        assert_eq!(
            module_path(&["a", "main.rs"], &["main.rs"]),
            vec!["a", "main"]
        );
    }

    #[test]
    fn layouts_of_crate_files() {
        let top = tempfile::tempdir().expect("tempdir");
        let dir = top.path().canonicalize().expect("canonicalize");
        let touch = |rel: &str| {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(&path, "").expect("write");
            path
        };
        touch("src/lib.rs");
        let sub = layout_of(&dir, &touch("src/a/b.rs")).expect("module");
        assert_eq!(
            (sub.module, sub.mod_rs_style),
            (vec!["a".into(), "b".into()], false)
        );
        assert_eq!(sub.root_dir, dir.join("src"));
        assert_eq!(sub.root_file, Some(dir.join("src/lib.rs")));
        let modrs = layout_of(&dir, &touch("src/a/mod.rs")).expect("mod.rs");
        assert_eq!((modrs.module, modrs.mod_rs_style), (vec!["a".into()], true));
        let lib = layout_of(&dir, &dir.join("src/lib.rs")).expect("lib");
        assert!(lib.module.is_empty() && lib.mod_rs_style);
        let bin = layout_of(&dir, &touch("src/bin/tool.rs")).expect("bin");
        assert_eq!(bin.root_dir, dir.join("src/bin"));
        assert!(bin.module.is_empty());
        let folder = layout_of(&dir, &touch("src/bin/multi/helper.rs")).expect("bin dir");
        assert_eq!(folder.root_dir, dir.join("src/bin/multi"));
        assert_eq!(folder.module, vec!["helper".to_string()]);
        assert!(layout_of(&dir, &touch("build.rs")).is_none());
    }

    #[test]
    fn manifest_names() {
        let top = tempfile::tempdir().expect("tempdir");
        let dir = top.path();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"my-app\" # c\n[lib]\nname=\"core_lib\"\n[dependencies]\nname = \"x\"\n",
        )
        .expect("write");
        assert_eq!(parse_manifest(dir).expect("package").lib_name, "core_lib");
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"my-app\"\n").expect("write");
        assert_eq!(parse_manifest(dir).expect("package").lib_name, "my_app");
        std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("write");
        assert!(parse_manifest(dir).is_none());
    }
}
