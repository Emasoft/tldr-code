use crate::types::DefinitionInfo;

use super::{def, lines};

const PROTO: &[&str] = &["message", "enum", "service", "rpc"];
const GRAPHQL: &[&str] = &[
    "type",
    "interface",
    "enum",
    "input",
    "union",
    "scalar",
    "query",
    "mutation",
    "subscription",
    "fragment",
];
const TF: &[&str] = &[
    "resource",
    "data",
    "module",
    "variable",
    "output",
    "provider",
    "locals",
    "terraform",
];
const DART: &[&str] = &["class", "enum", "mixin", "extension"];
const NGINX: &[&str] = &["server", "location", "upstream", "http"];

/// Block-structured sources without a tree-sitter grammar; the dialect is chosen by extension.
pub(super) fn scan(file_name: &str, source: &str) -> Vec<DefinitionInfo> {
    let ext = file_name.rsplit_once('.').map_or("", |(_, e)| e);
    let mut out = Vec::new();
    for line in lines(source) {
        let t = line.text.trim();
        if t.starts_with("//") || t.starts_with('#') || t.starts_with("--") {
            continue;
        }
        if let Some((kind, name)) = match_line(ext, line.text) {
            out.push(def(kind, &name, &line));
        }
    }
    out
}

fn match_line(ext: &str, raw: &str) -> Option<(&'static str, String)> {
    let t = raw.trim();
    match ext {
        "proto" => head(t, PROTO),
        "graphql" | "gql" => head(t, GRAPHQL),
        "tf" | "hcl" | "tfvars" => tf(raw),
        "r" => r(t),
        "jl" => jl(t),
        "dart" => head(t, DART),
        "zig" => zig(t),
        "ps1" | "psm1" => ps(t),
        "vue" | "svelte" => vue(t),
        "gradle" => gradle(raw, t),
        "nginx" => nginx(t),
        _ => None,
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || "_.-!?".contains(c)
}

fn ident(s: &str) -> &str {
    let end = s
        .char_indices()
        .find(|&(_, c)| !is_ident(c))
        .map_or(s.len(), |(i, _)| i);
    &s[..end]
}

fn named(s: &str) -> Option<&str> {
    let name = ident(s);
    (!name.is_empty()).then_some(name)
}

fn keyword<'a>(s: &'a str, words: &[&'static str]) -> Option<(&'static str, &'a str)> {
    let word = ident(s);
    let kw = *words.iter().find(|w| **w == word)?;
    Some((kw, s[word.len()..].trim_start()))
}

fn head(s: &str, words: &[&'static str]) -> Option<(&'static str, String)> {
    let (kw, rest) = keyword(s, words)?;
    Some((kw, named(rest)?.to_string()))
}

fn tf(raw: &str) -> Option<(&'static str, String)> {
    let (kw, rest) = keyword(raw, TF)?;
    if rest.starts_with('=') {
        return None;
    }
    let body = match rest.find('{') {
        Some(i) => &rest[..i],
        None => rest,
    };
    let mut labels: Vec<&str> = Vec::new();
    let mut s = body;
    while let Some(open) = s.find('"') {
        let after = &s[open + 1..];
        let Some(close) = after.find('"') else {
            break;
        };
        labels.push(&after[..close]);
        s = &after[close + 1..];
    }
    let name = if labels.is_empty() {
        kw.to_string()
    } else {
        labels.join(".")
    };
    Some((kw, name))
}

fn r(t: &str) -> Option<(&'static str, String)> {
    let name = named(t)?;
    let rest = t[name.len()..].trim_start();
    let rest = rest.strip_prefix("<-").or_else(|| rest.strip_prefix('='))?;
    keyword(rest.trim_start(), &["function"])?;
    Some(("function", name.to_string()))
}

fn jl(t: &str) -> Option<(&'static str, String)> {
    match keyword(t, &["mutable"]) {
        Some((_, rest)) => head(rest, &["struct"]),
        None => head(t, &["function", "struct", "module", "macro"]),
    }
}

fn zig(t: &str) -> Option<(&'static str, String)> {
    let rest = match t.strip_prefix("pub ") {
        Some(r) => r.trim_start(),
        None => t,
    };
    if let Some((_, after)) = keyword(rest, &["fn"]) {
        return Some(("function", named(after)?.to_string()));
    }
    let (_, after) = keyword(rest, &["const"])?;
    let name = named(after)?;
    let value = after[name.len()..].trim_start().strip_prefix('=')?;
    keyword(value.trim_start(), &["struct"])?;
    Some(("struct", name.to_string()))
}

fn ps(t: &str) -> Option<(&'static str, String)> {
    let word = ident(t);
    let kw = ["function", "class", "filter"]
        .iter()
        .copied()
        .find(|k| word.eq_ignore_ascii_case(k))?;
    Some((kw, named(t[word.len()..].trim_start())?.to_string()))
}

fn vue(t: &str) -> Option<(&'static str, String)> {
    let (tag, _) = keyword(t.strip_prefix('<')?, &["template", "script", "style"])?;
    Some(("block", tag.to_string()))
}

fn gradle(raw: &str, t: &str) -> Option<(&'static str, String)> {
    if let Some(found) = head(t, &["task"]) {
        return Some(found);
    }
    let name = ident(raw);
    if !name.is_empty() && raw[name.len()..].trim_start().starts_with('{') {
        return Some(("block", name.to_string()));
    }
    None
}

fn nginx(t: &str) -> Option<(&'static str, String)> {
    keyword(t, NGINX)?;
    let brace = t.find('{')?;
    Some(("block", t[..brace].trim_end().to_string()))
}

#[cfg(test)]
mod tests {
    use super::scan;

    fn got(file: &str, src: &str) -> Vec<(String, String, u32)> {
        scan(file, src)
            .into_iter()
            .map(|d| (d.kind, d.name, d.line_start))
            .collect()
    }

    #[test]
    fn proto_message_enum_service_rpc() {
        let src = "syntax = \"proto3\";\n// message Ignored {}\nmessage User {\n  string id = 1;\n}\nenum Role {\n  ADMIN = 0;\n}\nservice Api {\n  rpc Get (Req) returns (Res);\n}\n";
        assert_eq!(
            got("api.proto", src),
            vec![
                ("message".to_string(), "User".to_string(), 3),
                ("enum".to_string(), "Role".to_string(), 6),
                ("service".to_string(), "Api".to_string(), 9),
                ("rpc".to_string(), "Get".to_string(), 10),
            ]
        );
    }

    #[test]
    fn tf_column_zero_blocks_with_labels() {
        let src = "terraform {\n  required_version = \">= 1.5\"\n}\n\nresource \"aws_s3_bucket\" \"logs\" {\n  bucket = \"x\"\n}\n\n  resource \"indented\" \"x\" {\n}\n\nmodule \"vpc\" {\n  source = \"./vpc\"\n}\n";
        assert_eq!(
            got("main.tf", src),
            vec![
                ("terraform".to_string(), "terraform".to_string(), 1),
                ("resource".to_string(), "aws_s3_bucket.logs".to_string(), 5),
                ("module".to_string(), "vpc".to_string(), 12),
            ]
        );
    }

    #[test]
    fn r_function_assignments() {
        let src =
            "# helper\nsum_sq <- function(x) {\n  x^2\n}\nmake.adder = function(n) n + 1\ny <- 3\n";
        assert_eq!(
            got("util.r", src),
            vec![
                ("function".to_string(), "sum_sq".to_string(), 2),
                ("function".to_string(), "make.adder".to_string(), 5),
            ]
        );
    }

    #[test]
    fn tf_column_zero_assignment_gives_no_block() {
        let src = "data = {\n  x = 1\n}\n";
        assert!(got("main.tf", src).is_empty());
    }

    #[test]
    fn one_line_block_names_never_carry_values() {
        let tf = scan("main.tf", "locals { token = \"fake-value\" }\n");
        let gradle = scan("build.gradle", "signing { password \"fake-value\" }\n");
        let nginx = scan("site.nginx", "location / { set $token fake-value; }\n");
        let url = scan(
            "site.nginx",
            "location https://user:fake-value@host/ {\n}\n",
        );
        let got: Vec<(String, String)> = tf
            .iter()
            .chain(gradle.iter())
            .chain(nginx.iter())
            .chain(url.iter())
            .map(|d| (d.name.clone(), d.signature.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("locals".to_string(), "locals".to_string()),
                ("signing".to_string(), "signing".to_string()),
                ("location /".to_string(), "location /".to_string()),
                (
                    "location https://host/".to_string(),
                    "location https://host/".to_string()
                ),
            ]
        );
    }

    #[test]
    fn nginx_location_keeps_its_equals_sign() {
        let defs = scan("site.nginx", "location = /x {\n}\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("block", "location = /x")]);
    }
}
