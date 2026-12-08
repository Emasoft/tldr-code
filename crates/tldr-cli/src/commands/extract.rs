//! Extract command - Extract complete module info from a file
//!
//! Returns functions, classes, imports, and call graph for a single file.
//! Auto-routes through daemon when available for ~35x speedup.

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Args;

use tldr_core::types::ModuleInfo;
use tldr_core::{extract_file_with_lang, Language};

use crate::commands::daemon_router::{
    params_with_file_lang, try_daemon_route, typed_and_canonical_language_match,
};
use crate::output::{format_module_info_text, OutputFormat, OutputWriter};

/// Extract complete module info from a file
#[derive(Debug, Args)]
pub struct ExtractArgs {
    /// File to extract
    pub file: PathBuf,

    /// Programming language (auto-detected from file extension if not specified)
    #[arg(long, short = 'l')]
    pub lang: Option<Language>,
}

impl ExtractArgs {
    /// Run the extract command
    pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
        let writer = OutputWriter::new(format, quiet);

        // cross-command-consistency-v3 (P5.BUG-N1): resolve the language hint
        // BEFORE choosing a route. The user's explicit `--lang` wins over any
        // detection. When the user did not pass `--lang`, apply the
        // sibling-aware widening so `.h` files in C++ projects parse as C++
        // (otherwise the C grammar mis-classifies `class Foo` as a function
        // with `return_type: "class"` and emits zero classes).
        let resolved_lang: Option<Language> = match self.lang {
            Some(l) => Some(l),
            None => Language::from_path_with_siblings(&self.file),
        };

        // Try daemon first for cached result (use file parent as project root).
        // TRDD-CUGF3G0B: a bare file name (`tldr extract m0.py`) has an EMPTY parent, which the
        // router cannot canonicalize, so it named no daemon and always missed; use `.` instead.
        let project = self
            .file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        // TRDD-85SG1M1M: the daemon `Extract` request carries no language; the handler and warm
        // key and parse the file by its extension (`detect_or_parse_language(None, ..)`,
        // `extract_file(..)`). A hit is the cold result only when the cold run would parse by
        // the extension too: no `--lang`, and no `.h` widened to C++ by a C++ sibling.
        // TRDD-FV5W0QNB: the request carries the CANONICAL path, so the daemon parses a symlink
        // by its target extension; route only when the link name has the language of its target.
        let routable = self.lang.is_none()
            && resolved_lang == Language::from_path(&self.file)
            && typed_and_canonical_language_match(&self.file);
        let routed = if routable {
            try_daemon_route::<ModuleInfo>(
                project,
                "extract",
                params_with_file_lang(&self.file, resolved_lang.as_ref().map(|l| l.as_str())),
            )
        } else {
            None
        };
        if let Some(mut result) = routed {
            // TRDD-CUGF3G0B: the daemon extracts with the project as base path, so a hit
            // carries a project-relative `file_path`; a cold run (no base path) prints the
            // file as typed. Print what the cold run prints.
            result.file_path = self.file.clone();
            if writer.is_text() {
                writer.write_text(&format_module_info_text(&result))?;
            } else {
                writer.write(&result)?;
            }
            return Ok(());
        }

        // Fallback to direct compute
        writer.progress(&format!(
            "Extracting module info from {}...",
            self.file.display()
        ));

        // Extract module info, propagating the resolved language hint so the
        // parser pool honors it instead of falling back to extension-based
        // detection (which breaks `.h` for C++ and any extensionless file
        // with `--lang`).
        let result = extract_file_with_lang(&self.file, None, resolved_lang)?;

        // Output based on format
        if writer.is_text() {
            writer.write_text(&format_module_info_text(&result))?;
        } else {
            writer.write(&result)?;
        }

        Ok(())
    }
}
