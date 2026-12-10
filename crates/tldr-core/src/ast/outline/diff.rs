use crate::types::DefinitionInfo;

use super::{def, lines};

pub(super) fn scan(file_name: &str, source: &str) -> Vec<DefinitionInfo> {
    let _ = file_name;
    let all = lines(source);
    let mut out = Vec::new();
    // Lines still expected in the open hunk (old side, new side); inside a hunk "+++ " and "@@" are body text.
    let mut old_left = 0usize;
    let mut new_left = 0usize;
    for (idx, line) in all.iter().enumerate() {
        let text = line.text;
        // a diff or hunk header line is never hunk body text: it ends a hunk whose counts ran long
        if text.starts_with("diff ") || text.starts_with("@@ ") {
            (old_left, new_left) = (0, 0);
        }
        if old_left > 0 || new_left > 0 {
            match text.bytes().next() {
                Some(b'-') => old_left = old_left.saturating_sub(1),
                Some(b'+') => new_left = new_left.saturating_sub(1),
                Some(b' ') | None => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                }
                _ => {}
            }
        } else if text.starts_with("@@") {
            out.push(def("hunk", hunk_header(text), line));
            // a combined header (`@@@`) has one count per parent: it opens no single-side body
            (old_left, new_left) = if text.starts_with("@@@") {
                (0, 0)
            } else {
                hunk_counts(text)
            };
        } else if let Some(new) = text.strip_prefix("+++ ") {
            let prev = idx.checked_sub(1).map(|p| all[p].text);
            let Some(old) = prev.and_then(|t| t.strip_prefix("--- ")) else {
                continue;
            };
            let name = match header_path(new) {
                Some(path) => path.strip_prefix("b/").unwrap_or(path),
                None => match header_path(old) {
                    Some(path) => path.strip_prefix("a/").unwrap_or(path),
                    None => continue,
                },
            };
            out.push(def("file", name, line));
        }
    }
    out
}

/// Old and new line counts of a hunk header `@@ -a,b +c,d @@`; a missing `,n` means 1.
fn hunk_counts(header: &str) -> (usize, usize) {
    let mut ranges = header.split_whitespace().skip(1);
    let old = ranges.next().map_or(0, range_count);
    let new = ranges.next().map_or(0, range_count);
    (old, new)
}

/// A hunk name: its header up to and including the closing `@@` (or `@@@`), without any source text after it.
fn hunk_header(text: &str) -> &str {
    let t = text.trim();
    let (open, close) = if t.starts_with("@@@") {
        (3, "@@@")
    } else {
        (2, "@@")
    };
    match t.get(open..).and_then(|rest| rest.find(close)) {
        Some(p) => &t[..open + p + close.len()],
        None => &t[..open],
    }
}

fn range_count(range: &str) -> usize {
    range
        .split_once(',')
        .map_or(1, |(_, n)| n.parse::<usize>().unwrap_or(0))
}

/// Path of a `---` or `+++` header: text before any tab, trimmed; None for /dev/null or empty.
fn header_path(raw: &str) -> Option<&str> {
    let path = raw.split('\t').next()?.trim();
    (!path.is_empty() && path != "/dev/null").then_some(path)
}

#[cfg(test)]
mod tests {
    use super::scan;

    #[test]
    fn diff_file_and_hunk_headers() {
        let src = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,4 @@\n-old\n+new\n+++ x\n++ y\n ctx\n--- a/gone.rs\n+++ /dev/null\n";
        let got: Vec<(String, String, u32)> = scan("x.diff", src)
            .into_iter()
            .map(|d| (d.kind, d.name, d.line_start))
            .collect();
        assert_eq!(
            got,
            vec![
                ("file".to_string(), "src/lib.rs".to_string(), 2),
                ("hunk".to_string(), "@@ -1,2 +1,4 @@".to_string(), 3),
                ("file".to_string(), "gone.rs".to_string(), 10),
            ]
        );
    }

    #[test]
    fn combined_hunk_counts_do_not_swallow_later_file_headers() {
        let src = "--- a/m.c\n+++ b/m.c\n@@@ -1,2 -1,2 +1,3 @@@\n  ctx\n--- a/n.c\n+++ b/n.c\n";
        let got: Vec<(String, String, u32)> = scan("x.diff", src)
            .into_iter()
            .map(|d| (d.kind, d.name, d.line_start))
            .collect();
        assert_eq!(
            got,
            vec![
                ("file".to_string(), "m.c".to_string(), 2),
                ("hunk".to_string(), "@@@ -1,2 -1,2 +1,3 @@@".to_string(), 3),
                ("file".to_string(), "n.c".to_string(), 6),
            ]
        );
    }

    #[test]
    fn diff_line_ends_a_hunk_whose_counts_ran_long() {
        let src = "@@ -1,9 +1,9 @@\n-a\n+b\ndiff --git a/z.rs b/z.rs\n--- a/z.rs\n+++ b/z.rs\n";
        let got: Vec<(String, String, u32)> = scan("x.diff", src)
            .into_iter()
            .map(|d| (d.kind, d.name, d.line_start))
            .collect();
        assert_eq!(
            got,
            vec![
                ("hunk".to_string(), "@@ -1,9 +1,9 @@".to_string(), 1),
                ("file".to_string(), "z.rs".to_string(), 6),
            ]
        );
    }

    #[test]
    fn hunk_name_stops_at_the_closing_marker() {
        let defs = scan("x.diff", "@@ -3 +3 @@ api_token: fake-value\n-old\n+new\n");
        let got: Vec<(&str, &str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(got, [("hunk", "@@ -3 +3 @@", "@@ -3 +3 @@")]);
    }

    #[test]
    fn hunk_without_closing_marker_keeps_only_its_marker() {
        let defs = scan("x.diff", "@@ api_token: fake-value\n-old\n+new\n");
        let got: Vec<(&str, &str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(got, [("hunk", "@@", "@@")]);
    }

    #[test]
    fn combined_hunk_without_closing_marker_keeps_only_its_marker() {
        let defs = scan("x.diff", "@@@ api_token: fake-value\n");
        let got: Vec<(&str, &str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(got, [("hunk", "@@@", "@@@")]);
    }

    #[test]
    fn file_names_keep_equals_and_braces() {
        let src = "--- a/data/year=2026/part.csv\n+++ b/data/year=2026/part.csv\n--- a/{{cookiecutter.name}}/x.py\n+++ b/{{cookiecutter.name}}/x.py\n";
        let defs = scan("x.diff", src);
        let got: Vec<(&str, &str, u32)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.line_start))
            .collect();
        assert_eq!(
            got,
            [
                ("file", "data/year=2026/part.csv", 2),
                ("file", "{{cookiecutter.name}}/x.py", 4)
            ]
        );
    }
}
