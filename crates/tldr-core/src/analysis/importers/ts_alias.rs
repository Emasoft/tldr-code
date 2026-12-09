//! TypeScript / JavaScript non-relative import resolution for
//! [`super::find_importers_of_file`] (whatbreaks-aliases-v1, TRDD-EC868AMY).
//!
//! Two things a relative-specifier resolver cannot see:
//!
//! 1. tsconfig / jsconfig `baseUrl` and `paths` aliases (`@/lib`,
//!    `~/util/x`), found from the nearest config above the importing file,
//!    with relative `extends` chains.
//! 2. workspace packages: a package whose package.json `name` is found INSIDE
//!    the scanned root, resolved through `exports` (string, `.` and subpaths,
//!    conditions `import` / `require` / `default` / `types`, one `*`), else
//!    `module` / `main`.
//!
//! [`TsResolver::resolve`] returns the existing files a specifier resolves to
//! (empty = unresolved, the caller keeps the old name match). Never read:
//! `node_modules`. Never left: the scanned root (a config, an `extends`, a
//! `baseUrl`, a `paths` target or a package target outside it is a miss).
//! Every config file and every package.json is read at most once per
//! resolver, whichever rayon worker asks first.
//!
//! Not supported, so a miss (the import stays uncounted): package-style
//! `extends`, `${configDir}`, `exports` arrays, `null` targets and conditions
//! other than the four above, package.json `imports` (`#name`), two `*` in a
//! pattern, `rootDirs`, and a package whose `exports` point only at build
//! output that does not exist.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde_json::Value;

use super::{normalize_lexical, with_suffix, TS_IMPORT_EXTENSIONS, TS_JS_SPECIFIER_SOURCES};

/// `extends` chains deeper than this are cut (cycles are cut by path too).
const MAX_EXTENDS_DEPTH: usize = 8;

/// The `baseUrl` / `paths` a tsconfig resolves to after its `extends` chain.
#[derive(Default)]
struct TsConfig {
    /// Absolute, lexically normalized.
    base_url: Option<PathBuf>,
    paths: Option<PathsTable>,
}

struct PathsTable {
    /// Folder of the config that declared `paths`: the anchor of its targets
    /// when no `baseUrl` is set.
    dir: PathBuf,
    /// Pattern and its targets, in declaration order.
    entries: Vec<(String, Vec<String>)>,
}

struct Package {
    dir: PathBuf,
    json: Value,
}

pub(super) struct TsResolver {
    /// Canonical scanned root; every path handed in or out lies under it.
    root: PathBuf,
    /// Parsed config file (None: unreadable or not JSON), keyed by path.
    raw: Mutex<HashMap<PathBuf, Option<Arc<Value>>>>,
    /// Effective config of the folder an importer sits in.
    dirs: Mutex<HashMap<PathBuf, Option<Arc<TsConfig>>>>,
    /// package.json `name` -> packages with that name, built by one walk the
    /// first time a specifier is looked up.
    packages: OnceLock<HashMap<String, Vec<Package>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl TsResolver {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            raw: Mutex::new(HashMap::new()),
            dirs: Mutex::new(HashMap::new()),
            packages: OnceLock::new(),
        }
    }

    /// The existing files the NON-relative `spec`, imported from a file in
    /// `importer_dir` (canonical-root based), resolves to. tsconfig `paths`
    /// and `baseUrl` first, then workspace packages, as the compiler does.
    pub(super) fn resolve(&self, importer_dir: &Path, spec: &str) -> Vec<PathBuf> {
        if spec.is_empty()
            || spec.starts_with(['.', '/', '#'])
            || spec.starts_with("node:")
            || spec.contains("://")
        {
            return Vec::new();
        }
        if let Some(config) = self.config_for_dir(importer_dir) {
            if let Some(file) = self.resolve_alias(&config, spec) {
                return vec![file];
            }
        }
        self.resolve_package(spec)
    }

    // ---------------------------------------------------------- tsconfig

    /// The effective config of the nearest tsconfig.json / jsconfig.json at or
    /// above `dir`, inside the root. Cached per folder.
    fn config_for_dir(&self, dir: &Path) -> Option<Arc<TsConfig>> {
        if !dir.starts_with(&self.root) {
            return None;
        }
        if let Some(cached) = lock(&self.dirs).get(dir) {
            return cached.clone();
        }
        let own = ["tsconfig.json", "jsconfig.json"]
            .iter()
            .map(|name| dir.join(name))
            .find(|path| path.is_file())
            .and_then(|path| self.load_config(&path, 0, &mut Vec::new()));
        let found = match own {
            Some(config) => Some(Arc::new(config)),
            None if dir == self.root => None,
            None => dir.parent().and_then(|parent| self.config_for_dir(parent)),
        };
        lock(&self.dirs).insert(dir.to_path_buf(), found.clone());
        found
    }

    fn load_config(&self, path: &Path, depth: usize, stack: &mut Vec<PathBuf>) -> Option<TsConfig> {
        if depth > MAX_EXTENDS_DEPTH || stack.iter().any(|seen| seen == path) {
            return None;
        }
        if !path.starts_with(&self.root) {
            return None;
        }
        let json = self.read_json(path)?;
        let dir = path.parent()?;
        stack.push(path.to_path_buf());
        let mut merged = TsConfig::default();
        let extends: Vec<&str> = match json.get("extends") {
            Some(Value::String(one)) => vec![one.as_str()],
            Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for spec in extends {
            let Some(parent_path) = extends_path(dir, spec) else {
                continue;
            };
            if let Some(parent) = self.load_config(&parent_path, depth + 1, stack) {
                if parent.base_url.is_some() {
                    merged.base_url = parent.base_url;
                }
                if parent.paths.is_some() {
                    merged.paths = parent.paths;
                }
            }
        }
        stack.pop();
        let options = json.get("compilerOptions");
        if let Some(base) = options
            .and_then(|o| o.get("baseUrl"))
            .and_then(Value::as_str)
        {
            merged.base_url = Some(normalize_lexical(&dir.join(base)));
        }
        if let Some(paths) = options
            .and_then(|o| o.get("paths"))
            .and_then(Value::as_object)
        {
            let entries = paths
                .iter()
                .filter_map(|(pattern, targets)| {
                    let targets: Vec<String> = targets
                        .as_array()?
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    Some((pattern.clone(), targets))
                })
                .collect();
            merged.paths = Some(PathsTable {
                dir: dir.to_path_buf(),
                entries,
            });
        }
        Some(merged)
    }

    /// Parsed JSON / JSONC file, read once per resolver.
    fn read_json(&self, path: &Path) -> Option<Arc<Value>> {
        let mut cache = lock(&self.raw);
        if let Some(cached) = cache.get(path) {
            return cached.clone();
        }
        let parsed = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&jsonc_to_json(&text)).ok())
            .map(Arc::new);
        cache.insert(path.to_path_buf(), parsed.clone());
        parsed
    }

    /// `paths` (exact pattern, else longest prefix; targets in order), then
    /// `baseUrl`. The first existing file wins.
    fn resolve_alias(&self, config: &TsConfig, spec: &str) -> Option<PathBuf> {
        if let Some(table) = &config.paths {
            let anchor = config.base_url.as_deref().unwrap_or(&table.dir);
            if let Some((targets, captured)) = best_paths_match(&table.entries, spec) {
                for target in targets {
                    let Some(target) = substitute_star(target, captured) else {
                        continue;
                    };
                    if let Some(file) = self.resolve_under(anchor, &target) {
                        return Some(file);
                    }
                }
            }
        }
        config
            .base_url
            .as_deref()
            .and_then(|base| self.resolve_under(base, spec))
    }

    /// `rel` under `anchor` as a TypeScript module path: exact file, omitted
    /// extension, `.js` naming the `.ts` source, or a folder index. `None`
    /// when it would leave the root or names no file.
    fn resolve_under(&self, anchor: &Path, rel: &str) -> Option<PathBuf> {
        if Path::new(rel).is_absolute() {
            return None;
        }
        let candidate = normalize_lexical(&anchor.join(rel));
        if !candidate.starts_with(&self.root) || under_node_modules(&self.root, &candidate) {
            return None;
        }
        resolve_file(&candidate)
    }

    // ---------------------------------------------------------- packages

    fn packages(&self) -> &HashMap<String, Vec<Package>> {
        self.packages.get_or_init(|| {
            let mut out: HashMap<String, Vec<Package>> = HashMap::new();
            let mut pending = vec![self.root.clone()];
            while let Some(dir) = pending.pop() {
                // TRDD-8C9BR81A: an unreadable folder (a package hidden in it) is
                // named in the walk record, not skipped in silence.
                let Some(entries) = crate::walker::read_dir_or_record(&dir) else {
                    continue;
                };
                let mut entries: Vec<_> = entries.flatten().collect();
                entries.sort_by_key(|entry| entry.file_name());
                for entry in entries {
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    let name = entry.file_name();
                    if kind.is_dir() {
                        if name != "node_modules" && name != ".git" {
                            pending.push(entry.path());
                        }
                    } else if kind.is_file() && name == "package.json" {
                        let json = std::fs::read_to_string(entry.path())
                            .ok()
                            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
                        if let Some(json) = json {
                            if let Some(package) = json.get("name").and_then(Value::as_str) {
                                out.entry(package.to_string()).or_default().push(Package {
                                    dir: dir.clone(),
                                    json,
                                });
                            }
                        }
                    }
                }
            }
            out
        })
    }

    fn resolve_package(&self, spec: &str) -> Vec<PathBuf> {
        let Some((name, subpath)) = split_package(spec) else {
            return Vec::new();
        };
        let Some(candidates) = self.packages().get(name) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = Vec::new();
        for package in candidates {
            for file in self.resolve_in_package(package, subpath) {
                if !out.contains(&file) {
                    out.push(file);
                }
            }
        }
        out
    }

    /// `exports` when present (then `main` and unlisted subpaths are
    /// unreachable), else `module` and `main` for the package itself or the
    /// file under the package folder for a deep import. Every existing file
    /// any supported condition reaches is returned, in key order.
    fn resolve_in_package(&self, package: &Package, subpath: Option<&str>) -> Vec<PathBuf> {
        if let Some(exports) = package.json.get("exports") {
            let key = subpath.map_or_else(|| ".".to_string(), |s| format!("./{s}"));
            return exports_targets(exports, &key)
                .iter()
                .filter_map(|target| self.exported_file(&package.dir, target))
                .collect();
        }
        if let Some(sub) = subpath {
            return self.resolve_under(&package.dir, sub).into_iter().collect();
        }
        let mut out: Vec<PathBuf> = Vec::new();
        for field in ["module", "main"] {
            let Some(entry) = package.json.get(field).and_then(Value::as_str) else {
                continue;
            };
            if let Some(file) = self.resolve_under(&package.dir, entry) {
                if !out.contains(&file) {
                    out.push(file);
                }
            }
        }
        if out.is_empty() {
            out.extend(self.resolve_under(&package.dir, "index"));
        }
        out
    }

    /// An `exports` target: `./`-relative, an exact existing file.
    fn exported_file(&self, package_dir: &Path, target: &str) -> Option<PathBuf> {
        if !target.starts_with("./") {
            return None;
        }
        let candidate = normalize_lexical(&package_dir.join(target));
        (candidate.starts_with(&self.root)
            && !under_node_modules(&self.root, &candidate)
            && candidate.is_file())
        .then_some(candidate)
    }
}

/// The path an `extends` entry names: relative only (a package name needs
/// node_modules), `.json` added when missing.
fn extends_path(dir: &Path, spec: &str) -> Option<PathBuf> {
    let spec = spec.trim();
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return None;
    }
    let path = normalize_lexical(&dir.join(spec));
    if path.extension().and_then(|e| e.to_str()) == Some("json") {
        Some(path)
    } else {
        Some(with_suffix(&path, ".json"))
    }
}

/// The `paths` entry for `spec`: an exact pattern, else the wildcard pattern
/// with the longest prefix. The second item is what `*` captured.
fn best_paths_match<'a>(
    entries: &'a [(String, Vec<String>)],
    spec: &'a str,
) -> Option<(&'a [String], Option<&'a str>)> {
    let mut best: Option<(usize, &'a [String], &'a str)> = None;
    for (pattern, targets) in entries {
        match pattern.split_once('*') {
            None => {
                if pattern == spec {
                    return Some((targets, None));
                }
            }
            Some((prefix, suffix)) => {
                if suffix.contains('*')
                    || spec.len() < prefix.len() + suffix.len()
                    || !spec.starts_with(prefix)
                    || !spec.ends_with(suffix)
                {
                    continue;
                }
                if best.is_none_or(|(len, _, _)| prefix.len() > len) {
                    let captured = &spec[prefix.len()..spec.len() - suffix.len()];
                    best = Some((prefix.len(), targets, captured));
                }
            }
        }
    }
    best.map(|(_, targets, captured)| (targets, Some(captured)))
}

/// A `paths` target with its one `*` replaced; `None` when it has several or
/// has one for an exact pattern.
fn substitute_star(target: &str, captured: Option<&str>) -> Option<String> {
    match (target.matches('*').count(), captured) {
        (0, _) => Some(target.to_string()),
        (1, Some(captured)) => Some(target.replacen('*', captured, 1)),
        _ => None,
    }
}

/// Whether `path` passes through a `node_modules` folder BELOW `root` (a root
/// that itself sits inside one is the user's choice).
fn under_node_modules(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|rel| rel.components().any(|c| c.as_os_str() == "node_modules"))
}

/// `base` as TypeScript resolves a module path: the file itself, an omitted
/// extension, a `.js`-style name for its `.ts` source, then a folder index.
fn resolve_file(base: &Path) -> Option<PathBuf> {
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    for ext in TS_IMPORT_EXTENSIONS {
        let candidate = with_suffix(base, ext);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(name) = base.file_name().and_then(|n| n.to_str()) {
        for (from, sources) in TS_JS_SPECIFIER_SOURCES {
            if let Some(stem) = name.strip_suffix(from) {
                let stem_path = base.with_file_name(stem);
                for source in sources {
                    let candidate = with_suffix(&stem_path, source);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    for ext in TS_IMPORT_EXTENSIONS {
        let candidate = base.join(format!("index{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// `@scope/name/sub` -> (`@scope/name`, Some(`sub`)); `name` -> (`name`, None).
fn split_package(spec: &str) -> Option<(&str, Option<&str>)> {
    let name_end = if spec.starts_with('@') {
        let scope_end = spec.find('/')?;
        let rest = &spec[scope_end + 1..];
        scope_end + 1 + rest.find('/').unwrap_or(rest.len())
    } else {
        spec.find('/').unwrap_or(spec.len())
    };
    let name = &spec[..name_end];
    if name.is_empty() || name.starts_with('~') {
        return None;
    }
    let subpath = spec.get(name_end + 1..).filter(|s| !s.is_empty());
    Some((name, subpath))
}

/// The target strings `exports` gives for `key` (`.` or `./sub`), in order.
fn exports_targets(exports: &Value, key: &str) -> Vec<String> {
    match exports {
        Value::String(only) => {
            if key == "." {
                vec![only.clone()]
            } else {
                Vec::new()
            }
        }
        Value::Object(map) => {
            if !map.keys().any(|k| k.starts_with('.')) {
                // Conditions at the top level are sugar for the `.` entry.
                return if key == "." {
                    condition_targets(exports)
                } else {
                    Vec::new()
                };
            }
            if let Some(value) = map.get(key) {
                return condition_targets(value);
            }
            let mut best: Option<(usize, &Value, &str)> = None;
            for (pattern, value) in map {
                let Some((prefix, suffix)) = pattern.split_once('*') else {
                    continue;
                };
                if suffix.contains('*')
                    || key.len() < prefix.len() + suffix.len()
                    || !key.starts_with(prefix)
                    || !key.ends_with(suffix)
                {
                    continue;
                }
                if best.is_none_or(|(len, _, _)| prefix.len() > len) {
                    best = Some((
                        prefix.len(),
                        value,
                        &key[prefix.len()..key.len() - suffix.len()],
                    ));
                }
            }
            best.map(|(_, value, captured)| {
                condition_targets(value)
                    .into_iter()
                    .map(|target| target.replace('*', captured))
                    .collect()
            })
            .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// Target strings of one `exports` value: a string, or the supported
/// conditions of an object in key order (nested objects included).
fn condition_targets(value: &Value) -> Vec<String> {
    match value {
        Value::String(target) => vec![target.clone()],
        Value::Object(map) => map
            .iter()
            .filter(|(condition, _)| {
                matches!(
                    condition.as_str(),
                    "import" | "require" | "default" | "types"
                )
            })
            .flat_map(|(_, inner)| condition_targets(inner))
            .collect(),
        _ => Vec::new(),
    }
}

/// JSONC (comments, trailing commas, a BOM) to plain JSON, string-aware: a
/// `//` or `,` inside a string is data.
fn jsonc_to_json(input: &str) -> String {
    let chars: Vec<char> = input
        .strip_prefix('\u{feff}')
        .unwrap_or(input)
        .chars()
        .collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.get(i + 1) {
                    out.push(*next);
                    i += 1;
                }
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                i = skip_line_comment(&chars, i);
                continue;
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i = skip_block_comment(&chars, i);
                out.push(' ');
                continue;
            }
            ',' if closes_next(&chars, i + 1) => {}
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

/// Index of the newline ending the `//` comment at `i` (or the end).
fn skip_line_comment(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    i
}

/// Index just past the `/* ... */` comment at `i` (or the end).
fn skip_block_comment(chars: &[char], mut i: usize) -> usize {
    i += 2;
    while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
        i += 1;
    }
    (i + 2).min(chars.len())
}

/// Whether the next significant character (past whitespace and comments)
/// closes an object or array.
fn closes_next(chars: &[char], mut i: usize) -> bool {
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            '/' if chars.get(i + 1) == Some(&'/') => i = skip_line_comment(chars, i),
            '/' if chars.get(i + 1) == Some(&'*') => i = skip_block_comment(chars, i),
            c => return c == '}' || c == ']',
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Value {
        serde_json::from_str(&jsonc_to_json(text)).expect("valid JSON after stripping")
    }

    #[test]
    fn jsonc_comments_trailing_commas_bom_and_strings() {
        let value = parse(
            "\u{feff}// c\n{ /* b */ \"a\": [1, 2,], \"u\": \"http://x/*y*/,]\", \"q\": \"a\\\"//b\",\n}\n",
        );
        assert_eq!(value["a"], serde_json::json!([1, 2]));
        assert_eq!(value["u"], "http://x/*y*/,]");
        assert_eq!(value["q"], "a\"//b");
        assert_eq!(parse("{\"a\": 1 , // c\n /* d */ }")["a"], 1);
    }

    #[test]
    fn split_package_scoped_and_plain() {
        assert_eq!(split_package("@a/b"), Some(("@a/b", None)));
        assert_eq!(split_package("@a/b/c/d"), Some(("@a/b", Some("c/d"))));
        assert_eq!(split_package("pkg"), Some(("pkg", None)));
        assert_eq!(split_package("pkg/sub"), Some(("pkg", Some("sub"))));
        assert_eq!(split_package("pkg/"), Some(("pkg", None)));
        assert_eq!(split_package("@scope"), None);
        assert_eq!(split_package("~/x"), None);
    }

    #[test]
    fn paths_match_prefers_exact_then_longest_prefix() {
        let entries = vec![
            ("@a/*".to_string(), vec!["one/*".to_string()]),
            ("@a/b/*".to_string(), vec!["two/*".to_string()]),
            ("@a/b/c".to_string(), vec!["three".to_string()]),
            ("*.svg".to_string(), vec!["icons/*".to_string()]),
        ];
        let (targets, captured) = best_paths_match(&entries, "@a/b/c").expect("exact");
        assert_eq!((targets[0].as_str(), captured), ("three", None));
        let (targets, captured) = best_paths_match(&entries, "@a/b/x").expect("longest");
        assert_eq!((targets[0].as_str(), captured), ("two/*", Some("x")));
        let (targets, captured) = best_paths_match(&entries, "@a/z").expect("short");
        assert_eq!((targets[0].as_str(), captured), ("one/*", Some("z")));
        let (_, captured) = best_paths_match(&entries, "logo.svg").expect("suffix");
        assert_eq!(captured, Some("logo"));
        assert!(best_paths_match(&entries, "@b/x").is_none());
        assert_eq!(substitute_star("a/*/b/*", Some("x")), None);
        assert_eq!(substitute_star("a/*", None), None);
        assert_eq!(substitute_star("a/b", None).as_deref(), Some("a/b"));
    }

    #[test]
    fn each_config_file_is_read_once_across_importer_folders() {
        let top = tempfile::tempdir().expect("tempdir");
        let root = top.path().canonicalize().expect("canonicalize");
        std::fs::write(
            root.join("tsconfig.base.json"),
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] } } }"#,
        )
        .expect("write base");
        for sub in ["a", "b", "c"] {
            std::fs::create_dir_all(root.join(sub)).expect("mkdir");
            std::fs::write(
                root.join(sub).join("tsconfig.json"),
                r#"{ "extends": "../tsconfig.base" }"#,
            )
            .expect("write config");
        }
        std::fs::create_dir_all(root.join("src")).expect("mkdir src");
        std::fs::write(root.join("src/lib.ts"), "export const lib = 1;\n").expect("write lib");
        let resolver = TsResolver::new(root.clone());
        for _ in 0..3 {
            for sub in ["a", "b", "c", "a/deep"] {
                let found = resolver.resolve(&root.join(sub), "@/lib");
                assert_eq!(found, vec![root.join("src/lib.ts")], "{sub}");
            }
        }
        // base + a, b, c = 4 files, each parsed once; folders cached.
        assert_eq!(lock(&resolver.raw).len(), 4);
    }
}
