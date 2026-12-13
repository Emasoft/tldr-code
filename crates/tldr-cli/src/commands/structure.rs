//! Structure command - Show code structure
//!
//! Extracts and displays functions, classes, and imports from source files.
//! Auto-routes through daemon when available for ~35x speedup.

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Args;

use tldr_core::types::CodeStructure;
use tldr_core::{get_code_structure, resolve_target_language, IgnoreSpec, Language};

use crate::commands::daemon::logging::log_client_fallback;
use crate::commands::daemon_router::{
    params_with_path_lang, respell_hit_path, respell_skipped_warning, try_daemon_route,
};
use crate::output::{format_structure_text, OutputFormat, OutputWriter};

/// Extract code structure (functions, classes, imports)
#[derive(Debug, Args)]
pub struct StructureArgs {
    /// Directory to scan, or one file (default: current directory). Config, build and diff
    /// outlines come from a single file; a folder scan does not list them
    #[arg(default_value = ".")]
    pub path: PathBuf,

    /// Programming language (auto-detected if not specified)
    #[arg(long, short = 'l')]
    pub lang: Option<Language>,

    /// Maximum number of files to process (0 = unlimited)
    #[arg(long, short = 'm', default_value = "0")]
    pub max_results: usize,

    /// markup-node-tree-v1: keep only markup element definitions at nesting
    /// depth <= N (root-level elements are depth 0). Formats only —
    /// XML/SVG/HTML/XHTML and OOXML parts carry element depths; definitions
    /// without depth semantics (code symbols, inner-CSS/inner-JS rows, json/
    /// yaml/toml keys, log/text/csv/sql rows) are never filtered. Unset = no
    /// filtering (the full flat element list, JSON-complete).
    #[arg(long)]
    pub max_depth: Option<u32>,
}

impl StructureArgs {
    /// Run the structure command
    pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
        let writer = OutputWriter::new(format, quiet);

        // Validate path exists BEFORE language detection / progress banner
        // (lang-detect-default-v1: avoid printing misleading "(Python)" banner
        // when the path doesn't exist and from_directory silently returns None.)
        if !self.path.exists() {
            anyhow::bail!("Path not found: {}", self.path.display());
        }

        // Determine language (auto-detect from directory, default to Python)
        //
        // Resolution order:
        // - Single FILE input: `resolve_target_language` (extensionless-
        //   targets-v1 + unknown-ext-text-v1) — the ONE single-file helper:
        //   known extension → `from_path` (formats-extension-v1,
        //   byte-identical), extensionless existing file → content sniff
        //   (shebang → `<?xml` → Text; a binary file is a structured error,
        //   NOT a Python mislabel), unknown-extension existing file →
        //   `Some(Text)`. `Ok(None)` — and therefore the parent-directory
        //   fallback below — is reached by DIRECTORIES, MISSING paths and
        //   OOXML containers only. OOXML containers (`.docx`/`.xlsx`/
        //   `.pptx`, ooxml-structure-v1) resolve to `Ok(None)` — the sniff
        //   must never see their ZIP bytes — so we fall through to the
        //   directory/Python fallback and `get_code_structure`'s
        //   `is_ooxml_path` early-return owns the container (its output
        //   reports `language: null`).
        //   `from_directory` deliberately filters the 7 formats languages
        //   (Json/Yaml/Toml/Xml/Html/Css/Bash) via
        //   `is_project_language_signal`, so a lone `config.json` /
        //   `config.toml` would otherwise fall through to the Python
        //   default instead of reporting its own format. For a
        //   non-resolving single file, fall back to the parent directory's
        //   dominant language (mirroring `get_code_structure`, which
        //   anchors single-file runs on the parent), then to the
        //   historical Python default.
        // - DIRECTORY input: `from_directory` dominant-language detection.
        let language = match self.lang {
            Some(lang) => lang,
            None => {
                if self.path.is_file() {
                    match resolve_target_language(&self.path)? {
                        Some(lang) => lang,
                        None => self
                            .path
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .and_then(Language::from_directory)
                            .unwrap_or(Language::Python),
                    }
                } else {
                    Language::from_directory(&self.path).unwrap_or(Language::Python)
                }
            }
        };

        // Try daemon first for cached result.
        //
        // markup-node-tree-v1: thread `--max-depth` so the daemon applies the
        // SAME element-tree narrowing the direct-compute path does (the
        // daemon filters post-extraction per request, so the shared
        // per-project memoization stays untouched). A request without the
        // key means "no filtering" on both routes.
        let mut params = params_with_path_lang(&self.path, Some(language.as_str()));
        if let Some(depth) = self.max_depth {
            if let serde_json::Value::Object(ref mut map) = params {
                map.insert("max_depth".to_string(), serde_json::json!(depth));
            }
        }
        // TRDD-85SG1M1M: the daemon slot is computed with `max_results` 0 (warm and the handler
        // both call `get_code_structure(.., 0, ..)`) and `--max-results` is neither sent nor part
        // of the cache key, so a hit would print every file. Route only at the default.
        //
        // TRDD-ZBAZ6LMM: the text listing reads `FileStructure.functions`, which is
        // `#[serde(skip_serializing)]` in tldr-core. The daemon stores it (and `methods`) as extra
        // per-file keys (`structure_cache_value` in daemon.rs); a text hit is served only when
        // every file carries them, so a value without them (another build) falls back to a cold
        // run instead of printing a listing with no functions.
        let routed = if self.max_results != 0 {
            None
        } else if writer.is_text() {
            try_daemon_route::<serde_json::Value>(&self.path, "structure", params)
                .and_then(|value| text_hit_structure(value, &self.path))
        } else {
            try_daemon_route::<CodeStructure>(&self.path, "structure", params)
        };
        if let Some(mut structure) = routed {
            // TRDD-CUGF3G0B: the router sent the canonical path, so a hit carries paths under
            // it; print the spelling a cold run prints (under the path as typed).
            if let Ok(canonical) = self.path.canonicalize() {
                structure.root = respell_hit_path(&structure.root, &canonical, &self.path);
                for file in &mut structure.files {
                    file.path = respell_hit_path(&file.path, &canonical, &self.path);
                }
                // TRDD-85SG1M1M: the walk that filled the slot joined the canonical root, so a
                // `Skipped <path>: <reason>` warning names the file under it; a cold run names
                // it under the path as typed.
                for warning in &mut structure.warnings {
                    *warning = respell_skipped_warning(warning, &canonical, &self.path);
                }
            }
            // Output based on format
            if writer.is_text() {
                let text = format_structure_text(&structure);
                writer.write_text(&text)?;
                return Ok(());
            } else {
                writer.write(&structure)?;
                return Ok(());
            }
        }

        // Fallback to direct compute
        writer.progress(&format!(
            "Extracting structure from {} ({:?})...",
            self.path.display(),
            language
        ));

        // Get code structure
        let mut structure = get_code_structure(
            &self.path,
            language,
            self.max_results,
            Some(&IgnoreSpec::default()),
        )?;

        // markup-node-tree-v1: `--max-depth` narrows the markup element tree
        // AFTER extraction (direct-compute parity with the daemon route).
        if let Some(depth) = self.max_depth {
            tldr_core::filter_structure_max_depth(&mut structure, depth);
        }

        // Output based on format
        if writer.is_text() {
            let text = format_structure_text(&structure);
            writer.write_text(&text)?;
        } else {
            writer.write(&structure)?;
        }

        Ok(())
    }
}

/// A structure cache hit fit for the text listing, or `None` (TRDD-ZBAZ6LMM).
///
/// WHY: `FileStructure.functions` / `.methods` carry `#[serde(default)]`, so a value without the
/// keys (written by a daemon build that did not store them) would deserialize into EMPTY lists
/// and print a listing with no functions. The keys are checked on the raw value first; a value
/// that lacks them on any file, or does not deserialize, is a client-side fallback (logged, as
/// every fallback of the daemon route is) and the caller computes cold.
fn text_hit_structure(value: serde_json::Value, path: &Path) -> Option<CodeStructure> {
    let complete = value
        .get("files")
        .and_then(|files| files.as_array())
        .is_some_and(|files| {
            files.iter().all(|file| {
                file.get("functions").is_some_and(|v| v.is_array())
                    && file.get("methods").is_some_and(|v| v.is_array())
            })
        });
    let reason = if complete {
        match serde_json::from_value::<CodeStructure>(value) {
            Ok(structure) => return Some(structure),
            Err(e) => format!("daemon response did not deserialize: {}", e),
        }
    } else {
        "structure hit lacks the per-file functions / methods lists the text listing needs"
            .to_string()
    };
    let project = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    log_client_fallback(&project, "structure", &reason);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(with_lists: bool) -> serde_json::Value {
        let mut file = serde_json::json!({
            "path": "m0.py",
            "classes": [],
            "method_infos": [],
            "imports": [],
            "definitions": []
        });
        if with_lists {
            file["functions"] = serde_json::json!(["f"]);
            file["methods"] = serde_json::json!(["m"]);
        }
        serde_json::json!({"root": "/p", "language": "python", "files": [file]})
    }

    // TRDD-ZBAZ6LMM: a hit without the lists must not be served as text (it would list no
    // function); with them, the lists arrive intact.
    #[test]
    fn text_hit_requires_the_per_file_lists() {
        let missing = Path::new("/nonexistent-tldr-structure-text-hit");
        assert!(text_hit_structure(value(false), missing).is_none());
        let structure = text_hit_structure(value(true), missing).expect("complete value");
        assert_eq!(structure.files[0].functions, vec!["f".to_string()]);
        assert_eq!(structure.files[0].methods, vec!["m".to_string()]);
    }
}
