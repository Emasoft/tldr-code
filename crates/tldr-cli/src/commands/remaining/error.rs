//! Error types for remaining commands
//!
//! This module defines the error types used across all remaining analysis
//! commands (todo, explain, secure, definition, diff, diff_impact, api_check,
//! equivalence, vuln).

use std::path::PathBuf;
use thiserror::Error;

/// Errors for remaining commands.
#[derive(Debug, Error)]
pub enum RemainingError {
    /// File not found.
    #[error("file not found: {}", path.display())]
    FileNotFound { path: PathBuf },

    /// Function/symbol not found. `hint` carries an extra explanation, for
    /// example that an auto-detected project root was refused (definition).
    #[error("symbol '{}' not found in {}{}", symbol, file.display(), hint_suffix(hint))]
    SymbolNotFound {
        symbol: String,
        file: PathBuf,
        hint: Option<String>,
    },

    /// Parse error.
    #[error("parse error in {}: {message}", file.display())]
    ParseError { file: PathBuf, message: String },

    /// Invalid arguments.
    #[error("invalid argument: {message}")]
    InvalidArgument { message: String },

    /// File too large.
    #[error("file too large: {} ({bytes} bytes)", path.display())]
    FileTooLarge { path: PathBuf, bytes: u64 },

    /// Path traversal blocked.
    #[error("path traversal blocked: {}", path.display())]
    PathTraversal { path: PathBuf },

    /// Unsupported language.
    #[error("unsupported language: {language}")]
    UnsupportedLanguage { language: String },

    /// Analysis error.
    #[error("analysis error: {message}")]
    AnalysisError { message: String },

    /// Findings detected (for vuln/api-check - special exit code).
    #[error("{count} findings detected")]
    FindingsDetected { count: u32 },

    /// Autodetected language is not in the command's supported set.
    ///
    /// Distinct from [`Self::UnsupportedLanguage`]: that variant fires
    /// on `--lang <L>` explicitly passed where the command cannot
    /// handle L. This variant fires when no `--lang` was given, the
    /// autodetector identified L, and L is outside the command's
    /// supported set. Emitted with exit code 2 so tooling can
    /// distinguish "analysis not attempted" from "analysis attempted
    /// and failed" (exit 1).
    #[error("{message}")]
    AutodetectUnsupported { message: String },

    /// Timeout.
    #[error("analysis timed out after {seconds}s")]
    Timeout { seconds: u64 },

    /// A file target lies outside the explicit project root PATH
    /// (whatbreaks-root-v1, issue #22). Exit code 2: the command was asked
    /// something it cannot answer, and it did not run.
    #[error(
        "target '{target}' is outside PATH '{}'; pass a PATH that contains it (for example its project root), or omit PATH to analyze the target's own project",
        root.display()
    )]
    TargetOutsideRoot { target: String, root: PathBuf },

    /// The final scan root of a whatbreaks FILE target is the filesystem
    /// root, the home folder or a system temp folder (whatbreaks-broad-root-v1,
    /// TRDD-3PPUWCSL). Exit code 2: refused before any scan, because walking
    /// such a folder whole is never what the user meant.
    #[error("{message}")]
    RootTooBroad { message: String },

    /// IO error.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

impl RemainingError {
    /// Create a FileNotFound error
    pub fn file_not_found(path: impl Into<PathBuf>) -> Self {
        Self::FileNotFound { path: path.into() }
    }

    /// Create a SymbolNotFound error
    pub fn symbol_not_found(symbol: impl Into<String>, file: impl Into<PathBuf>) -> Self {
        Self::SymbolNotFound {
            symbol: symbol.into(),
            file: file.into(),
            hint: None,
        }
    }

    /// Create a SymbolNotFound error that carries an explanation, printed in
    /// parentheses after the message. Same exit code (20).
    pub fn symbol_not_found_with_hint(
        symbol: impl Into<String>,
        file: impl Into<PathBuf>,
        hint: impl Into<String>,
    ) -> Self {
        Self::SymbolNotFound {
            symbol: symbol.into(),
            file: file.into(),
            hint: Some(hint.into()),
        }
    }

    /// Create a ParseError
    pub fn parse_error(file: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::ParseError {
            file: file.into(),
            message: message.into(),
        }
    }

    /// Create an InvalidArgument error
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::InvalidArgument {
            message: message.into(),
        }
    }

    /// Create a FileTooLarge error
    pub fn file_too_large(path: impl Into<PathBuf>, bytes: u64) -> Self {
        Self::FileTooLarge {
            path: path.into(),
            bytes,
        }
    }

    /// Create a PathTraversal error
    pub fn path_traversal(path: impl Into<PathBuf>) -> Self {
        Self::PathTraversal { path: path.into() }
    }

    /// Create an UnsupportedLanguage error
    pub fn unsupported_language(language: impl Into<String>) -> Self {
        Self::UnsupportedLanguage {
            language: language.into(),
        }
    }

    /// Create an AnalysisError
    pub fn analysis_error(message: impl Into<String>) -> Self {
        Self::AnalysisError {
            message: message.into(),
        }
    }

    /// Create a FindingsDetected error
    pub fn findings_detected(count: u32) -> Self {
        Self::FindingsDetected { count }
    }

    /// Create an AutodetectUnsupported error with a full user-facing
    /// message. The message must describe the detected language and
    /// point the user at explicit `--lang` flags they can pass.
    pub fn autodetect_unsupported(message: impl Into<String>) -> Self {
        Self::AutodetectUnsupported {
            message: message.into(),
        }
    }

    /// Create a Timeout error
    pub fn timeout(seconds: u64) -> Self {
        Self::Timeout { seconds }
    }

    /// Create a TargetOutsideRoot error
    pub fn target_outside_root(target: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self::TargetOutsideRoot {
            target: target.into(),
            root: root.into(),
        }
    }

    /// Create a RootTooBroad error (exit 2) with a full user-facing message.
    pub fn root_too_broad(message: impl Into<String>) -> Self {
        Self::RootTooBroad {
            message: message.into(),
        }
    }

    /// Get the appropriate exit code for this error.
    ///
    /// med-low-schema-cleanup-v1 (N9): standardized the
    /// `tldr definition` failure codes:
    /// - `FileNotFound` → 5 (filesystem-class error, mirrors the rest
    ///   of the CLI where missing input files map to the 2-9 band).
    /// - `SymbolNotFound` → 20 (analysis-class error, mirrors
    ///   `tldr_core::TldrError::FunctionNotFound` exit 20 used by
    ///   `tldr impact`).
    ///
    /// Pre-fix all `definition` failures collapsed onto exit 1
    /// (generic), so callers had no way to distinguish "I gave a bad
    /// path" from "the symbol genuinely isn't there".
    pub fn exit_code(&self) -> i32 {
        match self {
            // Filesystem class (N9): missing input file.
            Self::FileNotFound { .. } => 5,
            // Analysis class (N9): the symbol genuinely doesn't exist
            // in the file. Matches the `impact` exit-20 convention.
            Self::SymbolNotFound { .. } => 20,
            // Special exit code for findings (scan ran, had results)
            Self::FindingsDetected { .. } => 2,
            // Special exit code for "scan not attempted because
            // autodetected language is outside the supported set".
            // Distinct from exit 1 (general failure) so tooling can
            // tell the difference between "ran and errored" and
            // "didn't run at all".
            Self::AutodetectUnsupported { .. } => 2,
            // whatbreaks-root-v1 (issue #22): a file target outside an
            // explicit PATH is a usage error, not an analysis failure.
            Self::TargetOutsideRoot { .. } => 2,
            // whatbreaks-broad-root-v1 (TRDD-3PPUWCSL): refused before any scan.
            Self::RootTooBroad { .. } => 2,
            _ => 1, // General error
        }
    }
}

/// The ` (hint)` suffix of a `SymbolNotFound` message, empty without a hint.
fn hint_suffix(hint: &Option<String>) -> String {
    match hint {
        Some(h) => format!(" ({h})"),
        None => String::new(),
    }
}

/// Result type alias for remaining commands
pub type RemainingResult<T> = Result<T, RemainingError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_not_found_error() {
        let err = RemainingError::file_not_found("/path/to/file.py");
        assert!(err.to_string().contains("file not found"));
        assert!(err.to_string().contains("file.py"));
    }

    #[test]
    fn test_symbol_not_found_error() {
        let err = RemainingError::symbol_not_found("my_function", "/path/to/file.py");
        assert!(err.to_string().contains("my_function"));
        assert!(err.to_string().contains("not found"));
    }

    #[test]
    fn test_exit_codes() {
        // med-low-schema-cleanup-v1 (N9): file_not_found is now 5
        // (filesystem-class) and symbol_not_found is now 20
        // (analysis-class, matches `tldr impact` convention).
        assert_eq!(RemainingError::file_not_found("/foo").exit_code(), 5);
        assert_eq!(
            RemainingError::symbol_not_found("foo", "/bar.py").exit_code(),
            20
        );
        assert_eq!(RemainingError::findings_detected(5).exit_code(), 2);
        assert_eq!(
            RemainingError::autodetect_unsupported("nope").exit_code(),
            2
        );
        assert_eq!(
            RemainingError::target_outside_root("/a/x.ts", "/b").exit_code(),
            2
        );
    }
}
