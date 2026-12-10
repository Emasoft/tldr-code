//! Native outline scanners for textual formats that have no tree-sitter grammar.

use std::path::Path;

use crate::types::DefinitionInfo;

mod blocks;
mod build;
mod config;
mod diff;
mod tex;

pub(crate) struct Line<'a> {
    pub no: u32,
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
}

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

pub(crate) fn def(kind: &str, name: &str, line: &Line<'_>) -> DefinitionInfo {
    // credentials go first, so a `=` or `{` inside a password cannot hide the secret from the redaction
    let redacted = redact_url_credentials(name);
    // a file path keeps every character; a block name keeps its `=` (nginx `location = /x {`)
    let name = if kind == "file" {
        redacted
    } else {
        name_head(&redacted, kind != "block").trim_end().to_string() // ubs:ignore - compares a row kind, not a secret
    };
    DefinitionInfo {
        name: name.clone(),
        kind: kind.to_string(),
        line_start: line.no,
        line_end: line.no,
        definition_line: Some(line.no),
        byte_start: Some(line.start as u64),
        byte_end: Some(line.end as u64),
        signature: name,
        container: None,
        depth: None,
    }
}

/// The part of a name before its first `{` (a `${` variable keeps it), before `;`, and before `=` when `cut_eq` is set.
fn name_head(name: &str, cut_eq: bool) -> &str {
    let mut prev: Option<char> = None;
    for (idx, c) in name.char_indices() {
        let brace = "{".contains(c) && !prev.is_some_and(|p| "$".contains(p));
        if brace || ";".contains(c) || (cut_eq && "=".contains(c)) {
            return &name[..idx];
        }
        prev = Some(c);
    }
    name
}

/// Removes URL credentials: `scheme://user:secret@host/` becomes `scheme://host/`, dropping the authority up to its last `@`.
pub(crate) fn redact_url_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("://") {
        let (head, tail) = rest.split_at(pos + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| "\"]}>".contains(c) || c.is_whitespace())
            .unwrap_or(tail.len());
        let (authority, after) = tail.split_at(end);
        out.push_str(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        rest = after;
    }
    out.push_str(rest);
    out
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
        "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "editorconfig"
            | "service"
            | "desktop"
            | "reg"
            | "gitconfig"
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
            "x.gitconfig",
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
