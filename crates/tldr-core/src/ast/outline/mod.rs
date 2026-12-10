//! Native outline scanners for textual formats that have no tree-sitter grammar.

use std::path::Path;

use crate::types::DefinitionInfo;

mod blocks;
mod build;
mod config;
mod diff;
mod tex;

// used by the family scanners
#[allow(dead_code)]
pub(crate) struct Line<'a> {
    pub no: u32,
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
}

// used by the family scanners
#[allow(dead_code)]
pub(crate) fn lines(source: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    for (idx, physical) in source.split_inclusive('\n').enumerate() {
        let mut content_len = physical.len();
        if physical.ends_with('\n') {
            content_len -= 1;
        }
        if content_len > 0 && physical.as_bytes()[content_len - 1] == b'\r' {
            content_len -= 1;
        }
        out.push(Line {
            no: (idx + 1) as u32,
            start: offset,
            end: offset + content_len,
            text: &physical[..content_len],
        });
        offset += physical.len();
    }
    out
}

// used by the family scanners
#[allow(dead_code)]
pub(crate) fn def(kind: &str, name: &str, line: &Line<'_>) -> DefinitionInfo {
    DefinitionInfo {
        name: name.to_string(),
        kind: kind.to_string(),
        line_start: line.no,
        line_end: line.no,
        definition_line: Some(line.no),
        byte_start: Some(line.start as u64),
        byte_end: Some(line.end as u64),
        signature: line.text.trim().chars().take(80).collect(),
        container: None,
        depth: None,
    }
}

/// Scan a textual file by its name and extension into outline definitions; None when no family matches.
pub fn scan(path: &Path, source: &str) -> Option<Vec<DefinitionInfo>> {
    let file_name = path.file_name()?.to_string_lossy().to_lowercase();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let ext = ext.as_str();
    let name = file_name.as_str();
    if matches!(
        ext,
        "ini" | "cfg" | "conf" | "properties" | "editorconfig" | "service" | "desktop" | "reg"
    ) || matches!(
        name,
        ".editorconfig" | ".gitconfig" | ".npmrc" | "setup.cfg"
    ) {
        return Some(config::scan(name, source));
    }
    if matches!(ext, "mk" | "mak" | "cmake" | "dockerfile")
        || matches!(
            name,
            "makefile"
                | "gnumakefile"
                | "dockerfile"
                | "containerfile"
                | "cmakelists.txt"
                | "justfile"
        )
    {
        return Some(build::scan(name, source));
    }
    if matches!(
        ext,
        "proto"
            | "graphql"
            | "gql"
            | "tf"
            | "hcl"
            | "tfvars"
            | "r"
            | "jl"
            | "dart"
            | "zig"
            | "ps1"
            | "psm1"
            | "vue"
            | "svelte"
            | "gradle"
            | "nginx"
    ) {
        return Some(blocks::scan(name, source));
    }
    if matches!(ext, "bib" | "bst" | "aux" | "def" | "fd" | "clo")
        || matches!(name, "latexmkrc" | ".latexmkrc")
    {
        return Some(tex::scan(name, source));
    }
    if matches!(ext, "diff" | "patch") {
        return Some(diff::scan(name, source));
    }
    None
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn scan_dispatches_by_name() {
        for name in [
            "x.def",
            "x.fd",
            "x.clo",
            "x.bib",
            "x.ini",
            "x.diff",
            "x.proto",
            "Makefile",
            "Dockerfile",
        ] {
            assert!(
                super::scan(Path::new(name), "").is_some(),
                "{name} should dispatch"
            );
        }
        for name in ["x.unknownext", "x.txt"] {
            assert!(
                super::scan(Path::new(name), "").is_none(),
                "{name} should not dispatch"
            );
        }
    }
}
