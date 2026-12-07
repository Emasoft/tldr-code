//! Secret scanning
//!
//! Implements detection of hardcoded secrets as per spec Section 2.9.1:
//! - AWS key patterns (AKIA...)
//! - Private key headers (-----BEGIN...PRIVATE KEY-----)
//! - High entropy strings (Shannon entropy > threshold)
//! - Password assignments (password = "...")
//!
//! # Example
//! ```ignore
//! use tldr_core::security::secrets::{scan_secrets, Severity};
//!
//! let report = scan_secrets(Path::new("src/"), 4.5, false, None)?;
//! for finding in &report.findings {
//!     println!("{}: {} at {}:{}", finding.severity, finding.pattern, finding.file.display(), finding.line);
//! }
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::TldrResult;

// =============================================================================
// Types
// =============================================================================

/// Severity levels for secret findings
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Low severity - may be false positive
    Low,
    /// Medium severity - should be reviewed
    Medium,
    /// High severity - likely a real secret
    High,
    /// Critical severity - confirmed sensitive data
    Critical,
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Severity::Low => write!(f, "LOW"),
            Severity::Medium => write!(f, "MEDIUM"),
            Severity::High => write!(f, "HIGH"),
            Severity::Critical => write!(f, "CRITICAL"),
        }
    }
}

/// A secret pattern to detect
#[derive(Debug, Clone)]
struct SecretPattern {
    name: &'static str,
    pattern: Regex,
    severity: Severity,
    description: &'static str,
}

/// A single secret finding
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretFinding {
    /// File containing the secret. Serialized lossily: a path that is not UTF-8
    /// (possible on Linux) would otherwise make serde fail and lose the whole
    /// report (TRDD-HXF79LMO).
    #[serde(serialize_with = "serialize_path_lossy")]
    pub file: PathBuf,
    /// Line number
    pub line: u32,
    /// Column number (start of match)
    pub column: u32,
    /// Pattern that matched
    pub pattern: String,
    /// Severity level
    pub severity: Severity,
    /// Masked value (partial redaction)
    pub masked_value: String,
    /// Description of the secret type
    pub description: String,
    /// Full line content (for context)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_content: Option<String>,
}

/// Summary statistics for secret scanning
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretsSummary {
    /// Total findings
    pub total_findings: usize,
    /// Count by severity
    pub by_severity: HashMap<String, usize>,
    /// Count by pattern type
    pub by_pattern: HashMap<String, usize>,
}

/// Report from secret scanning
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretsReport {
    /// All secret findings
    pub findings: Vec<SecretFinding>,
    /// Number of files scanned
    pub files_scanned: usize,
    /// Number of patterns checked
    pub patterns_checked: usize,
    /// Summary statistics
    pub summary: SecretsSummary,
    /// Files the scan could not read (unreadable file or folder, text that is
    /// not UTF-8), each named in `warnings`. Absent when nothing was skipped.
    /// Binary files and files of an unscanned type are deliberate skips and are
    /// not counted (TRDD-9LWUVMOU).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub files_skipped: usize,
    /// One line per skipped file or folder, plus one line when a folder had
    /// candidates but every one was left out as a test file (not counted in
    /// `files_skipped`). Absent when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Write a path as a string, replacing bytes that are not UTF-8 with U+FFFD, so
/// one odd file name cannot make the whole report fail to serialize
/// (TRDD-HXF79LMO). A UTF-8 path is written exactly as before.
#[allow(clippy::ptr_arg)] // serde `serialize_with` must take the field type, `&PathBuf`
fn serialize_path_lossy<S: serde::Serializer>(path: &PathBuf, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&path.to_string_lossy())
}

// =============================================================================
// Secret Patterns
// =============================================================================

lazy_static::lazy_static! {
    /// Compiled secret detection patterns
    static ref SECRET_PATTERNS: Vec<SecretPattern> = vec![
        // AWS Access Key ID
        SecretPattern {
            name: "AWS Access Key",
            pattern: Regex::new(r"AKIA[0-9A-Z]{16}").unwrap(),
            severity: Severity::Critical,
            description: "AWS Access Key ID detected",
        },
        // AWS Secret Access Key
        SecretPattern {
            name: "AWS Secret Key",
            pattern: Regex::new(r#"(?i)aws(.{0,20})?['"](?P<v>[0-9a-zA-Z/+]{40})['"]"#).unwrap(),
            severity: Severity::Critical,
            description: "AWS Secret Access Key detected",
        },
        // Private Key Header
        SecretPattern {
            name: "Private Key",
            pattern: Regex::new(r"-----BEGIN\s*(RSA |EC |DSA |OPENSSH |PGP |ENCRYPTED )?PRIVATE KEY( BLOCK)?-----").unwrap(),
            severity: Severity::Critical,
            description: "Private key header detected",
        },
        // GitHub Token
        SecretPattern {
            name: "GitHub Token",
            pattern: Regex::new(r"gh[pousr]_[A-Za-z0-9_]{36,}").unwrap(),
            severity: Severity::Critical,
            description: "GitHub personal access token detected",
        },
        // Generic API Key
        SecretPattern {
            name: "API Key",
            pattern: Regex::new(r#"(?i)(api[_-]?key|apikey)\s*[:=]\s*['"]\s*(?P<v>[a-zA-Z0-9]{20,})['"]\s*"#).unwrap(),
            severity: Severity::High,
            description: "Generic API key pattern detected",
        },
        // Password in config
        SecretPattern {
            name: "Password",
            // `pass` counts only after a separator (`DB_PASS`, `default_pass`), as camel
            // case (`dbPass`, case-sensitive: lowercase or digit, then capital `P`) or as
            // the PHP variable `$pass`; never alone or inside `bypass` or `compass`: a bare
            // `pass: 'Pass'` is a test verdict (4 of the 5 findings this widening first
            // added on 21 real trees). `onPass: '..'` cannot be told from `dbPass` by
            // syntax, so both are reported. Native files (`.env` ...) still take a bare
            // `PASS` (TRDD-24VWBPHO).
            pattern: Regex::new(r#"(?:(?i:password|passwd|pass[_-]?phrase|pwd|[a-z0-9][_-]pass|\$pass)|[a-z0-9]Pass)\s*[:=]\s*['"](?P<v>[^'"]{4,})['"]"#).unwrap(),
            severity: Severity::High,
            description: "Hardcoded password detected",
        },
        // Secret in config
        SecretPattern {
            name: "Secret",
            pattern: Regex::new(r#"(?i)(secret|token)\s*[:=]\s*['"](?P<v>[^'"]{8,})['"]"#).unwrap(),
            severity: Severity::High,
            description: "Hardcoded secret/token detected",
        },
        // Database URL with credentials
        SecretPattern {
            name: "Database URL",
            pattern: Regex::new(r"(?i)(postgres|mysql|mongodb|redis)://[^:]+:(?P<v>[^@]+)@").unwrap(),
            severity: Severity::High,
            description: "Database URL with credentials detected",
        },
        // Slack Token
        SecretPattern {
            name: "Slack Token",
            pattern: Regex::new(r"xox[baprs]-[0-9]{10,13}-[0-9]{10,13}[a-zA-Z0-9-]*").unwrap(),
            severity: Severity::Critical,
            description: "Slack token detected",
        },
        // JWT
        SecretPattern {
            name: "JWT",
            pattern: Regex::new(r"eyJ[A-Za-z0-9_-]*\.eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*").unwrap(),
            severity: Severity::Medium,
            description: "JSON Web Token detected",
        },
        // Bearer Token
        SecretPattern {
            name: "Bearer Token",
            pattern: Regex::new(r#"(?i)bearer\s+(?P<v>[a-zA-Z0-9_\-\.]+[a-zA-Z0-9_\-\.])"#).unwrap(),
            severity: Severity::Medium,
            description: "Bearer token in header detected",
        },
    ];

    /// Test file patterns to skip by default. Matched on the part of the path
    /// BELOW the scanned folder only (a project under `/x/latest/` is not a test
    /// folder). `test`/`spec` must start a path segment or word: `latest/` and
    /// `contest_x.py` are not test files, `test/`, `test_x.py`, `x_test.go`,
    /// `x.test.js` are. (`tests/` never matched `test[_/]` and still does not.)
    static ref TEST_FILE_PATTERNS: Regex = Regex::new(
        r"(?i)((^|[^[:alnum:]])(test|spec)[_/\\]|[_.](test|spec)\.|conftest|fixture|mock)"
    ).unwrap();
}

// =============================================================================
// Main API
// =============================================================================

/// Scan for hardcoded secrets in files
///
/// # Arguments
/// * `path` - File or directory to scan
/// * `entropy_threshold` - Shannon entropy threshold for high-entropy strings (default: 4.5)
/// * `include_test` - Whether to scan test files
/// * `severity_filter` - Optional minimum severity to report
///
/// # Returns
/// * `Ok(SecretsReport)` - Report with all findings. Files it could not read
///   (unreadable file or folder, non-UTF-8 text) are counted in `files_skipped`
///   and named in `warnings`; binary files are skipped silently.
/// * `Err(TldrError)` - Never today: read and walk errors become skips.
///
/// # Example
/// ```ignore
/// use tldr_core::security::secrets::{scan_secrets, Severity};
///
/// // Scan with default settings
/// let report = scan_secrets(Path::new("src/"), 4.5, false, None)?;
///
/// // Scan only for critical findings
/// let report = scan_secrets(Path::new("src/"), 4.5, false, Some(Severity::Critical))?;
/// ```
pub fn scan_secrets(
    path: &Path,
    entropy_threshold: f64,
    include_test: bool,
    severity_filter: Option<Severity>,
) -> TldrResult<SecretsReport> {
    let mut findings = Vec::new();
    let mut files_scanned = 0;
    // What the scan could not read, one line each (TRDD-9LWUVMOU).
    let mut warnings: Vec<String> = Vec::new();
    // Candidates the test-file rule left out (reported when nothing else is scanned).
    let mut left_out_as_test = 0usize;

    // Collect files to scan
    // walk-determinism-v2 (T5 ripple of 1491e826): sort by full path so the
    // scan runs in lexicographic order instead of OS readdir order. Findings
    // keep file order and `format_secrets_text` renders them unsorted, so
    // the report row order was filesystem-dependent before this sort.
    let files: Vec<(PathBuf, FileKind)> = if path.is_file() {
        // A file named on purpose is scanned whatever it is called.
        vec![(
            path.to_path_buf(),
            classify_candidate(path).unwrap_or(FileKind::Text),
        )]
    } else {
        let mut found = Vec::new();
        // `.git` internals (objects, hooks, config) are never entered.
        let walk = WalkDir::new(path)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .into_iter()
            .filter_entry(|e| {
                !(e.depth() > 0 && e.file_type().is_dir() && e.file_name() == ".git")
            });
        for entry in walk {
            // An entry the walk cannot read (an unreadable subfolder) is a skip,
            // not a silent drop: its files were never looked at.
            let e = match entry {
                Ok(e) => e,
                Err(err) => {
                    let shown = err.path().unwrap_or(path).display().to_string();
                    warnings.push(format!("Skipped {shown}: could not be read ({err})"));
                    continue;
                }
            };
            if !e.file_type().is_file() {
                continue;
            }
            // Which files are candidates, and how each is scanned: see
            // `classify_candidate`. Skip test files unless requested; only the
            // part below the scanned folder counts, never the folders above it.
            if let Some(kind) = classify_candidate(e.path()) {
                let below_root = e.path().strip_prefix(path).unwrap_or(e.path());
                if include_test || !TEST_FILE_PATTERNS.is_match(&below_root.to_string_lossy()) {
                    found.push((e.path().to_path_buf(), kind));
                } else {
                    left_out_as_test += 1;
                }
            }
        }
        found
    };

    // Scan each file
    for (file_path, kind) in &files {
        match scan_file_outcome(file_path, entropy_threshold, *kind) {
            FileOutcome::Scanned(file_findings) => {
                findings.extend(file_findings);
                files_scanned += 1;
            }
            // Binary content: a deliberate skip, not a failure.
            FileOutcome::Binary => {}
            FileOutcome::Skipped(why) => {
                warnings.push(format!("Skipped {}: {why}", file_path.display()));
            }
        }
    }
    let files_skipped = warnings.len();
    // A folder whose every candidate was left out as a test file scans nothing:
    // say so, or an empty report reads as "no secrets here". Not a skipped file,
    // so it is added after the count.
    if files.is_empty() && left_out_as_test > 0 {
        warnings.push(format!(
            "No file was scanned: {left_out_as_test} candidate file(s) were left out as test files \
             (tldr_secrets scans them with include_test)"
        ));
    }

    // Apply severity filter
    if let Some(min_severity) = severity_filter {
        findings.retain(|f| f.severity >= min_severity);
    }

    // Calculate summary
    let mut by_severity: HashMap<String, usize> = HashMap::new();
    let mut by_pattern: HashMap<String, usize> = HashMap::new();
    for finding in &findings {
        *by_severity.entry(finding.severity.to_string()).or_insert(0) += 1;
        *by_pattern.entry(finding.pattern.clone()).or_insert(0) += 1;
    }

    let summary = SecretsSummary {
        total_findings: findings.len(),
        by_severity,
        by_pattern,
    };

    Ok(SecretsReport {
        findings,
        files_scanned,
        patterns_checked: SECRET_PATTERNS.len(),
        summary,
        files_skipped,
        warnings,
    })
}

// =============================================================================
// Internal Implementation
// =============================================================================

/// How a candidate file is scanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    /// Source, config, dotenv, Dockerfile, script: every pattern and the entropy rule.
    Text,
    /// A lock file: every pattern, but not the entropy rule (integrity hashes).
    Lock,
    /// A private-key or certificate file: every pattern, but not the entropy rule
    /// (the same as `Lock`); a file that is not UTF-8 is scanned lossily when it
    /// carries a PEM header, and is a deliberate silent skip otherwise (a DER key).
    KeyMaterial,
}

/// The start of every PEM block: what tells a PEM key with a stray non-UTF-8
/// byte from a DER key.
const PEM_MARK: &[u8] = b"-----BEGIN";

/// The first byte of every DER key or certificate (an ASN.1 SEQUENCE). A key
/// file of any other non-UTF-8 kind is listed as skipped like ordinary text.
const DER_SEQUENCE: u8 = 0x30;

/// Extensions of the files a folder scan opens as text.
const SCANNED_EXTENSIONS: &[&str] = &[
    "py",
    "js",
    "ts",
    "jsx",
    "tsx",
    "go",
    "rs",
    "java",
    "rb",
    "php",
    "yaml",
    "yml",
    "json",
    "toml",
    "xml",
    "env",
    "sh",
    "bash",
    "zsh",
    "config",
    "cfg",
    "conf",
    "properties",
    // TRDD-S9RDV4P2: more places keys live.
    "ini",
    "tf",
    "tfvars",
    "kt",
    "kts",
    "swift",
    "cs",
    "scala",
    "dockerfile",
];

/// Well-known file names (lower case) with no usable extension that commonly
/// hold credentials. `.git` internals are never walked, so `.git/config` is not
/// among them; `.git-credentials` is a plain file in a home or project folder.
const CREDENTIAL_FILE_NAMES: &[&str] = &[
    ".env",
    ".envrc",
    ".npmrc",
    ".netrc",
    "_netrc",
    ".pypirc",
    ".pgpass",
    ".git-credentials",
    "dockerfile",
];

/// Private-key file names (an `.pub` public key is not one).
const KEY_FILE_NAMES: &[&str] = &["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];

/// Lock files that are scanned as JSON/YAML but hold integrity hashes, not secrets.
const LOCK_FILE_NAMES: &[&str] = &["package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml"];

/// Whether a file found in a folder walk is scanned, and how. Deterministic:
/// by name and extension, and by shebang for an extensionless file.
fn classify_candidate(path: &Path) -> Option<FileKind> {
    // A lossy name: a file name that is not UTF-8 (possible on Linux) is still
    // classified by what it is called, not dropped.
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    // `.asc` is an ASCII-armored PGP file: a public key block is no finding, a
    // private one is (TRDD-ZDHRK919).
    if KEY_FILE_NAMES.contains(&name.as_str())
        || matches!(ext.as_deref(), Some("pem" | "key" | "asc"))
    {
        return Some(FileKind::KeyMaterial);
    }
    if LOCK_FILE_NAMES.contains(&name.as_str()) {
        return Some(FileKind::Lock);
    }
    // `.env.local`, `.env.production`, `Dockerfile.prod`: the extension is the
    // environment, not the type.
    if CREDENTIAL_FILE_NAMES.contains(&name.as_str())
        || name.starts_with(".env.")
        || name.starts_with("dockerfile.")
    {
        return Some(FileKind::Text);
    }
    // `~/.aws/credentials` and `~/.aws/config` have no extension either.
    if matches!(name.as_str(), "credentials" | "config")
        && path
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|d| d == ".aws")
    {
        return Some(FileKind::Text);
    }
    match ext.as_deref() {
        Some(e) if SCANNED_EXTENSIONS.contains(&e) => Some(FileKind::Text),
        Some(_) => None,
        // No extension at all: a script with a `#!` line (the first two bytes are
        // read, nothing else; content sniffing would also open a Makefile).
        None => shebang_or_unreadable(path).then_some(FileKind::Text),
    }
}

/// Whether an extensionless file is a script candidate: it starts with `#!`
/// (reads two bytes), or it could not be opened or read. A file that is too
/// short for two bytes (end of file) is not a script; any other error makes it
/// a candidate so that the scan lists it as skipped instead of losing it.
fn shebang_or_unreadable(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 2];
    match std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)) {
        Ok(()) => head == *b"#!",
        Err(e) => e.kind() != std::io::ErrorKind::UnexpectedEof,
    }
}

/// What scanning one file produced.
enum FileOutcome {
    Scanned(Vec<SecretFinding>),
    /// Binary content (a NUL byte in the first 8 KiB, no UTF-16 mark, not valid UTF-8): a
    /// deliberate skip, not a failure.
    Binary,
    /// Could not be scanned; the text says why (listed in the report).
    Skipped(String),
}

/// Read `path` and scan it, classifying why it could not be scanned.
fn scan_file_outcome(path: &Path, entropy_threshold: f64, kind: FileKind) -> FileOutcome {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => return FileOutcome::Skipped(format!("could not be read ({e})")),
    };
    match String::from_utf8(bytes) {
        Ok(content) => FileOutcome::Scanned(scan_content(path, &content, entropy_threshold, kind)),
        // A PEM key with a stray non-UTF-8 byte (a Latin-1 comment) still carries its
        // header: scan it lossily so the key is not hidden. A DER key or
        // certificate has no PEM header, cannot be pattern-scanned and is not a
        // failure.
        Err(e)
            if kind == FileKind::KeyMaterial
                && e.as_bytes().windows(PEM_MARK.len()).any(|w| w == PEM_MARK) =>
        {
            let content = String::from_utf8_lossy(e.as_bytes());
            FileOutcome::Scanned(scan_content(path, &content, entropy_threshold, kind))
        }
        Err(e) if kind == FileKind::KeyMaterial && e.as_bytes().first() == Some(&DER_SEQUENCE) => {
            FileOutcome::Binary
        }
        // UTF-16 text is full of NUL bytes: its byte-order mark tells it from binary.
        Err(e)
            if !e.as_bytes().starts_with(&[0xFF, 0xFE])
                && !e.as_bytes().starts_with(&[0xFE, 0xFF])
                && e.as_bytes().iter().take(8192).any(|b| *b == 0) =>
        {
            FileOutcome::Binary
        }
        Err(_) => FileOutcome::Skipped("not valid UTF-8 text, so it was not scanned".to_string()),
    }
}

/// Scan a single file for secrets
#[cfg(test)]
fn scan_file(path: &Path, entropy_threshold: f64) -> TldrResult<Vec<SecretFinding>> {
    let content = std::fs::read_to_string(path)?;
    Ok(scan_content(
        path,
        &content,
        entropy_threshold,
        FileKind::Text,
    ))
}

/// One finding of a line, before the line is redacted.
struct Draft {
    column: usize,
    pattern: &'static str,
    severity: Severity,
    masked: String,
    description: String,
}

/// Scan the text of one file for secrets.
///
/// Every secret found on a line is masked in the `line_content` of every
/// finding of that line (the value, never the key name), so one finding cannot
/// show the value of another.
fn scan_content(
    path: &Path,
    content: &str,
    entropy_threshold: f64,
    kind: FileKind,
) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    // Unquoted credentials count only in the file kinds that use them natively
    // (TRDD-ZDHRK919): never in source code, where `password = get_password()`
    // is a call, not a secret.
    let form = if kind == FileKind::Text {
        native_form(path)
    } else {
        None
    };

    for (line_idx, line) in content.lines().enumerate() {
        let line_num = (line_idx + 1) as u32;
        let mut drafts: Vec<Draft> = Vec::new();
        // Byte ranges of this line that hold a secret.
        let mut spans: Vec<Span> = Vec::new();

        // Check each pattern
        for pattern in SECRET_PATTERNS.iter() {
            let all: Vec<_> = pattern.pattern.captures_iter(line).collect();
            let Some(first) = all.first().and_then(|c| c.get(0)) else {
                continue;
            };
            if pattern.name == "Private Key" {
                // The header is not secret; a key body after it on the same
                // line (a key in a one-line JSON string) is.
                if !line[first.end()..].trim().is_empty() {
                    spans.push((first.end(), line.trim_end().len()));
                }
            } else {
                // The value group when the pattern has one, else the match. Every
                // match of the line is masked, so a line shown for another finding
                // never carries it.
                spans.extend(all.iter().filter_map(|c| {
                    let secret = c.name("v").or_else(|| c.get(0))?;
                    Some((secret.start(), secret.end()))
                }));
            }
            // The finding is the first match whose OWN value is not a placeholder
            // (TRDD-24VWBPHO): a real password after a placeholder of the same kind
            // on one line must still be reported. Each match is judged from its own
            // start, so the placeholder check reads its own assignment and not the
            // first one of the line. Still one finding per pattern per line.
            let Some(caps) = all.iter().find(|c| {
                c.get(0).is_some_and(|m| {
                    !is_placeholder_pattern_match(&line[m.start()..], pattern.name)
                })
            }) else {
                continue;
            };
            let Some(mat) = caps.get(0) else {
                continue;
            };
            drafts.push(Draft {
                column: mat.start(),
                pattern: pattern.name,
                severity: pattern.severity,
                masked: mask_secret(caps.name("v").unwrap_or(mat).as_str()),
                description: pattern.description.to_string(),
            });
        }

        // Check for high-entropy strings
        // The entropy rule is for source and config text only: a key file or a
        // lock file is full of base64 bodies and integrity hashes that are not
        // secrets.
        let words = if kind == FileKind::Text {
            extract_strings(line)
        } else {
            Vec::new()
        };
        for word in words {
            if word.len() >= 16 && shannon_entropy(&word) > entropy_threshold {
                // Skip if it looks like a common non-secret pattern
                if !is_likely_false_positive(&word) {
                    spans.extend(
                        line.match_indices(word.as_str())
                            .map(|(i, w)| (i, i + w.len())),
                    );
                    drafts.push(Draft {
                        column: line.find(&word).unwrap_or(0),
                        pattern: "High Entropy",
                        severity: Severity::Medium,
                        masked: mask_secret(&word),
                        description: format!(
                            "High entropy string detected (entropy: {:.2})",
                            shannon_entropy(&word)
                        ),
                    });
                }
            }
        }

        // Unquoted credentials of the native file forms. A value a quoted
        // pattern already reported is masked but not reported twice.
        if let Some(form) = form {
            let quoted_findings = drafts.len();
            for hit in native_hits(form, line) {
                spans.push((hit.start, hit.end));
                if drafts[..quoted_findings]
                    .iter()
                    .any(|d| d.pattern == hit.pattern)
                {
                    continue;
                }
                let same_name = |p: &&SecretPattern| p.name == hit.pattern; // ubs:ignore - pattern names
                let Some(def) = SECRET_PATTERNS.iter().find(same_name) else {
                    continue;
                };
                drafts.push(Draft {
                    column: hit.start,
                    pattern: def.name,
                    severity: def.severity,
                    masked: mask_secret(&line[hit.start..hit.end]),
                    description: def.description.to_string(),
                });
            }
        }

        if drafts.is_empty() {
            continue;
        }
        let shown = truncate_line(&redact_line(line, &mut spans), 100);
        for d in drafts {
            findings.push(SecretFinding {
                file: path.to_path_buf(),
                line: line_num,
                column: d.column as u32,
                pattern: d.pattern.to_string(),
                severity: d.severity,
                masked_value: d.masked,
                description: d.description,
                line_content: Some(shown.clone()),
            });
        }
    }

    findings
}

/// Extract quoted strings from a line
fn extract_strings(line: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let re = Regex::new(r#"['"]([^'"]{8,})['"]"#).unwrap();

    for cap in re.captures_iter(line) {
        if let Some(m) = cap.get(1) {
            strings.push(m.as_str().to_string());
        }
    }

    strings
}

/// Calculate Shannon entropy of a string
fn shannon_entropy(s: &str) -> f64 {
    // why: use char count, not byte length, so multi-byte UTF-8 characters
    // don't skew probabilities (freq is keyed by char, byte len would mismatch).
    let len = s.chars().count() as f64;
    if len == 0.0 {
        return 0.0;
    }

    let mut freq: HashMap<char, usize> = HashMap::new();
    for c in s.chars() {
        *freq.entry(c).or_insert(0) += 1;
    }

    freq.values()
        .map(|&count| {
            let p = count as f64 / len;
            -p * p.log2()
        })
        .sum()
}

/// Check if a high-entropy string is likely a false positive
fn is_likely_false_positive(s: &str) -> bool {
    // Common non-secret patterns
    let fp_patterns = [
        // UUIDs
        Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap(),
        // Hex hashes (SHA, MD5, etc.)
        Regex::new(r"^[0-9a-fA-F]{32,}$").unwrap(),
        // Base64 encoded common strings. Requires an actual base64-specific
        // character (+, / or = padding) so this doesn't blanket-match any
        // plain alphanumeric secret (which is the common case for real
        // tokens/passwords) — the old pattern matched every such string,
        // silently disabling high-entropy detection entirely.
        Regex::new(r"^[A-Za-z0-9+/]*[+/=]+[A-Za-z0-9+/=]*$").unwrap(),
    ];

    // Check if it matches a known false positive pattern
    for pattern in &fp_patterns {
        if pattern.is_match(s) {
            return true;
        }
    }

    // Check if it's all same character repeated
    if s.chars().collect::<std::collections::HashSet<_>>().len() <= 2 {
        return true;
    }

    // Check if it looks like a version string or date
    if s.contains('.') && s.chars().filter(|c| *c == '.').count() >= 2 {
        return true;
    }

    false
}

/// Generic pattern names eligible for placeholder filtering.
///
/// Only these broad-matching patterns can be suppressed when the matched value
/// looks like a placeholder. Specific patterns (AWS, GitHub, Slack, etc.) are
/// never suppressed because a structural match on those is high-confidence
/// regardless of the value content.
const GENERIC_PATTERN_NAMES: &[&str] = &["API Key", "Password", "Secret"];

/// Uppercase words that indicate a placeholder value rather than a real secret.
const PLACEHOLDER_WORDS: &[&str] = &[
    "YOUR_",
    "REPLACE",
    "EXAMPLE",
    "CHANGEME",
    "FIXME",
    "TODO",
    "INSERT",
    "PLACEHOLDER",
];

/// Characters that, when a value consists entirely of them (3+ chars), indicate filler.
const FILLER_CHARS: &[char] = &['x', 'X', '*', '?', '0'];

/// Check whether a pattern-based match on a line is a placeholder/example value.
///
/// Returns `true` (skip this finding) when ALL of:
/// 1. `pattern_name` is one of the generic patterns ("API Key", "Password", "Secret")
/// 2. The line contains an assignment (`=` or `:`) with a quoted value
/// 3. The value contains a placeholder indicator (uppercase keyword, angle-bracket
///    template, template marker, or repeated filler characters)
///
/// For specific patterns (AWS, GitHub, Private Key, etc.) this always returns `false`.
fn is_placeholder_pattern_match(line: &str, pattern_name: &str) -> bool {
    // Only filter generic patterns
    if !GENERIC_PATTERN_NAMES.contains(&pattern_name) {
        return false;
    }

    // Extract the value portion: find assignment operator, then quoted value
    let value = match extract_assigned_value(line) {
        Some(v) => v,
        None => return false,
    };

    is_placeholder_value(&value)
}

/// Whether a bare value (quotes already removed) looks like a placeholder: an
/// uppercase placeholder word, an angle-bracket template, a template marker or
/// repeated filler characters. Shared by the quoted patterns and by the
/// unquoted native forms (TRDD-ZDHRK919), so there is one placeholder rule.
fn is_placeholder_value(value: &str) -> bool {
    let upper = value.to_uppercase();

    // Check uppercase placeholder words
    for word in PLACEHOLDER_WORDS {
        if upper.contains(word) {
            return true;
        }
    }

    // Check angle-bracket templates: <...>
    if value.contains('<') && value.contains('>') {
        return true;
    }

    // Check template markers: ${...} or {{...}}
    if value.contains("${") || value.contains("{{") {
        return true;
    }

    // Check repeated filler characters (strip non-filler chars like hyphens first)
    let stripped: String = value.chars().filter(|c| *c != '-' && *c != '_').collect();
    if stripped.len() >= 3 {
        for &filler in FILLER_CHARS {
            if stripped.chars().all(|c| c == filler) {
                return true;
            }
        }
    }

    false
}

/// Extract the value portion from an assignment line.
///
/// Looks for `=` or `:` followed by a quoted string, and returns the content
/// inside the quotes. Returns `None` if no assignment with a quoted value is found.
fn extract_assigned_value(line: &str) -> Option<String> {
    // Find the assignment operator
    let after_op = if let Some(idx) = line.find('=') {
        &line[idx + 1..]
    } else {
        let idx = line.find(':')?;
        &line[idx + 1..]
    };

    // Find the first quoted string after the operator
    let trimmed = after_op.trim();
    let (quote, rest) = if let Some(stripped) = trimmed.strip_prefix('"') {
        ('"', stripped)
    } else {
        let stripped = trimmed.strip_prefix('\'')?;
        ('\'', stripped)
    };

    // Find the closing quote
    rest.find(quote).map(|end| rest[..end].to_string())
}

/// Mask a secret value for safe display. Works on characters, never bytes: a
/// value with non-ASCII text must not split a character and panic.
fn mask_secret(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let len = chars.len();
    if len <= 8 {
        return "*".repeat(len);
    }

    let visible = 4.min(len / 4);
    format!(
        "{}{}{}",
        chars[..visible].iter().collect::<String>(),
        "*".repeat(len - visible * 2),
        chars[len - visible..].iter().collect::<String>()
    )
}

/// A byte range of a line that holds a secret: start and end.
type Span = (usize, usize);

/// The source line with every secret byte range replaced by stars, so the
/// `line_content` of a finding never carries the value it reports. The line is
/// masked BEFORE it is truncated: cutting first would leave the start of a value
/// that crosses the limit. Every range comes from a match in this line, so it
/// lies on character boundaries.
fn redact_line(line: &str, spans: &mut [Span]) -> String {
    spans.sort_unstable();
    let mut out = String::with_capacity(line.len());
    let mut pos = 0;
    for &(start, end) in spans.iter() {
        let start = start.max(pos); // ranges may overlap
        if start >= end {
            continue;
        }
        out.push_str(&line[pos..start]);
        out.push_str(&"*".repeat(line[start..end].chars().count()));
        pos = end;
    }
    out.push_str(&line[pos..]);
    out
}

/// Truncate a line to max length
fn truncate_line(line: &str, max_len: usize) -> String {
    if line.len() <= max_len {
        line.to_string()
    } else {
        // Find nearest char boundary to avoid UTF-8 panic
        let mut end = max_len - 3;
        while end > 0 && !line.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}...", &line[..end])
    }
}

// =============================================================================
// Unquoted credentials in native credential files (TRDD-ZDHRK919)
// =============================================================================

/// The file kinds whose own syntax holds credentials with no quotes around them.
/// Source code is never one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeForm {
    /// `.env`, `.env.*`, `*.env`, `.envrc`: `NAME=value`, optionally `export NAME=value`.
    Dotenv,
    /// `.sh`, `.bash`, `.zsh`: only `export NAME=value` lines.
    ShellScript,
    /// `.ini`, `.properties`, `.conf`, `.cfg`: `name = value`; a `$word` value is a variable.
    Ini,
    /// `.pypirc`, `.aws/credentials`, `.aws/config`: `name = value`, read with no
    /// interpolation, so a `$word` value is a literal password.
    IniLiteral,
    /// `.npmrc`: `//host/:_authToken=value`, `_auth=value`.
    Npmrc,
    /// `.netrc`, `_netrc`: `password value`.
    Netrc,
    /// `.pgpass`: `host:port:database:user:password`.
    Pgpass,
    /// `.git-credentials`: a URL with a user and a password.
    GitCredentials,
    /// `Dockerfile`, `Dockerfile.*`, `*.dockerfile`: `ENV`/`ARG` lines.
    Dockerfile,
}

impl NativeForm {
    /// Whether the unquoted value at `start..end` of `line` is computed, so it is not a
    /// secret. Nothing is expanded inside single quotes, nor in the five forms that hold
    /// only literal passwords: `.netrc`, `.pgpass`, `.git-credentials`, and the two ini
    /// files read with no interpolation, `.pypirc` and `.aws/credentials` (`IniLiteral`).
    /// A `$word` value there is a password, not a variable. `${NAME}` and `%(name)s`
    /// stay quiet in every form (`VALUE_REFERENCE`, `is_placeholder_value`): they are
    /// template markers, not literal passwords.
    fn computes(self, line: &str, start: usize, end: usize) -> bool {
        !matches!(
            self,
            NativeForm::Netrc
                | NativeForm::Pgpass
                | NativeForm::GitCredentials
                | NativeForm::IniLiteral
        ) && !line[..start].ends_with('\'')
            && COMPUTED_VALUE.is_match(&line[start..end])
    }
}

/// A credential found by a native form: the pattern it counts as and the byte
/// range of its value in the line.
struct NativeHit {
    pattern: &'static str,
    start: usize,
    end: usize,
}

lazy_static::lazy_static! {
    /// `password VALUE` in a `.netrc`, on its own line or after `login`.
    static ref NETRC_PASSWORD: Regex =
        Regex::new(r"(?i)(?:^|\s)password\s+(?P<v>\S+)").unwrap();
    /// The password of a URL (between the user and the host) in a `.git-credentials`.
    static ref URL_CREDENTIAL: Regex =
        Regex::new(r"^\s*[A-Za-z][A-Za-z0-9+.\-]*://[^:/@\s]*:(?P<v>[^@\s]+)@").unwrap();
    /// A value that only names another one, in any file: `${VAR}`, `%VAR%`, and the ini
    /// form `%(name)s`.
    static ref VALUE_REFERENCE: Regex =
        Regex::new(r"^(?:\$\{[^}]*\}|%[A-Za-z_]\w*%|%\(\w+\)s)$").unwrap();
    /// A value that is computed: a command (`$(cmd ...`, which a quote inside it can cut
    /// short, so its end is not required), or nothing but variables (`$VAR`, `$1`,
    /// `$A:$B`). Used only through `NativeForm::computes`.
    static ref COMPUTED_VALUE: Regex =
        Regex::new(r"^(?:\$\(.*|(?:[:/@.\-]*(?:\$\{[^}]*\}|\$\w+))+)$").unwrap();
    /// A value that is a file path: `/run/secrets/x`, `./x`, `../x`, `~/x`, `C:\x`.
    static ref PATH_VALUE: Regex =
        Regex::new(r"^(?:/[\w.\-]+(?:/[\w.\-]+)+/?|\.{1,2}/.*|~/.*|[A-Za-z]:[\\/].*)$").unwrap();
}

/// Which native form a file is, by name and extension; `None` for source code
/// and every other file.
fn native_form(path: &Path) -> Option<NativeForm> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let ext = ext.as_deref();
    match name.as_str() {
        ".npmrc" => return Some(NativeForm::Npmrc),
        ".netrc" | "_netrc" => return Some(NativeForm::Netrc),
        ".pypirc" => return Some(NativeForm::IniLiteral),
        ".pgpass" => return Some(NativeForm::Pgpass),
        ".git-credentials" => return Some(NativeForm::GitCredentials),
        ".env" | ".envrc" => return Some(NativeForm::Dotenv),
        _ => {}
    }
    if name.starts_with(".env.") || ext == Some("env") {
        return Some(NativeForm::Dotenv);
    }
    if name == "dockerfile" || name.starts_with("dockerfile.") || ext == Some("dockerfile") {
        return Some(NativeForm::Dockerfile);
    }
    if matches!(name.as_str(), "credentials" | "config")
        && path
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|d| d == ".aws")
    {
        return Some(NativeForm::IniLiteral);
    }
    match ext {
        Some("ini" | "properties" | "conf" | "cfg") => Some(NativeForm::Ini),
        Some("sh" | "bash" | "zsh") => Some(NativeForm::ShellScript),
        _ => None,
    }
}

/// Which pattern a variable name stands for, by what the name ENDS with:
/// `DB_PASSWORD`, `DB_PASS`, `SSH_PASSPHRASE`, `API_KEY`, `SECRET_KEY`,
/// `GITHUB_TOKEN` are credentials, `TOKEN_TTL`, `PASSWORD_MIN_LENGTH`, `TOKEN_URL`,
/// `SECRET_FILE`, `BYPASS`, `COMPASS` are not (`pass` counts only as a whole word:
/// alone or after a separator).
/// `npm` adds the `.npmrc` `_auth` key.
fn classify_secret_name(name: &str, npm: bool) -> Option<&'static str> {
    let n = name.trim().to_ascii_lowercase();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| n.ends_with(s));
    if ends(&["aws_secret_access_key", "aws-secret-access-key"]) {
        return Some("AWS Secret Key");
    }
    // TRDD-24VWBPHO: `pass` and `passphrase` names. A bare `ends_with("pass")` would
    // take `BYPASS` and `COMPASS`.
    if ends(&[
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "pass_phrase",
        "pass-phrase",
    ]) || n == "pass"
        || ends(&["_pass", "-pass", ".pass"])
    {
        return Some("Password");
    }
    if ends(&["api_key", "api-key", "api.key", "apikey"]) {
        return Some("API Key");
    }
    if ends(&[
        "secret",
        "secret_key",
        "secret-key",
        "secretkey",
        "secret_access_key",
        "token",
    ]) || (npm && n.ends_with("_auth"))
    {
        return Some("Secret");
    }
    None
}

/// Whether an unquoted value is not a credential: empty or one character, a
/// reference to another variable, a command, a file path, a switch word
/// (true/false, yes/no, on/off, null/none), a plain number (for a name that is not
/// a password) or a placeholder (the quoted patterns rule, `is_placeholder_value`).
fn value_is_quiet(value: &str, pattern: &str) -> bool {
    let v = value.trim();
    if v.chars().count() <= 1 || v.starts_with('`') {
        return true;
    }
    if VALUE_REFERENCE.is_match(v) || PATH_VALUE.is_match(v) {
        return true;
    }
    if matches!(
        v.to_ascii_lowercase().as_str(),
        "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "none"
    ) {
        return true;
    }
    if pattern != "Password" && v.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    is_placeholder_value(v)
}

/// A hit for `name` with value `value` at `start..end` of the line, unless the
/// name is not a credential name or the value is quiet.
fn named_hit(name: &str, value: &str, start: usize, end: usize, npm: bool) -> Option<NativeHit> {
    let pattern = classify_secret_name(name, npm)?;
    if value_is_quiet(value, pattern) {
        return None;
    }
    Some(NativeHit {
        pattern,
        start,
        end,
    })
}

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'')
}

/// The range of `s` without one pair of matching quotes around it.
fn unquote_range(s: &str) -> (usize, usize) {
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return (1, s.len() - 1);
        }
    }
    (0, s.len())
}

/// Byte range of the value in `rest` (the text after the `=`): quotes removed,
/// and for dotenv and shell an inline ` #` comment cut off.
fn value_range(rest: &str, comment: bool) -> (usize, usize) {
    let lead = rest.len() - rest.trim_start().len();
    let s = &rest[lead..];
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q) {
            let end = inner.find(q).unwrap_or(inner.trim_end().len());
            return (lead + 1, lead + 1 + end);
        }
    }
    if comment && lead > 0 && s.starts_with('#') {
        return (lead, lead); // no value, only a comment
    }
    let mut end = s.trim_end().len();
    if comment {
        if let Some(i) = s.find(" #").or_else(|| s.find("\t#")) {
            end = s[..i].trim_end().len();
        }
    }
    (lead, lead + end)
}

/// One `name = value` line: `rest_off` is the byte offset of the text after the
/// separator.
fn kv_hit(line: &str, name: &str, rest_off: usize, comment: bool, npm: bool) -> Option<NativeHit> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return None;
    }
    let rest = &line[rest_off..];
    let (s, e) = value_range(rest, comment);
    named_hit(name, &rest[s..e], rest_off + s, rest_off + e, npm)
}

/// The whitespace-separated words of `s` from byte `from`, a quoted part
/// keeping its spaces. Ranges are byte ranges of `s`.
fn word_ranges(s: &str, from: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut quote: Option<char> = None;
    for (i, c) in s[from..].char_indices().map(|(i, c)| (i + from, c)) {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => {
                if is_quote(c) {
                    quote = Some(c);
                    start.get_or_insert(i);
                } else if c.is_whitespace() {
                    if let Some(st) = start.take() {
                        out.push((st, i));
                    }
                } else {
                    start.get_or_insert(i);
                }
            }
        }
    }
    if let Some(st) = start {
        out.push((st, s.len()));
    }
    out
}

/// A Dockerfile `ENV`/`ARG` line (`t` is the line without its indent, `base` the
/// indent): `ENV NAME value`, `ENV NAME=value NAME2=value2`, `ARG NAME=value`.
fn dockerfile_hits(t: &str, base: usize, hits: &mut Vec<NativeHit>) {
    let Some(kw_end) = t.find(char::is_whitespace) else {
        return;
    };
    let keyword = t[..kw_end].to_ascii_lowercase();
    if keyword != "env" && keyword != "arg" {
        return;
    }
    let words = word_ranges(t, kw_end);
    let Some(&(first_start, first_end)) = words.first() else {
        return;
    };
    if t[first_start..first_end].contains('=') {
        for &(a, b) in &words {
            let word = &t[a..b];
            if let Some(eq) = word.find('=') {
                let (lo, hi) = unquote_range(&word[eq + 1..]);
                let (s, e) = (a + eq + 1 + lo, a + eq + 1 + hi);
                hits.extend(named_hit(&word[..eq], &t[s..e], base + s, base + e, false));
            }
        }
    } else if keyword == "env" && words.len() >= 2 {
        let from = words[1].0;
        let rest = t[from..].trim_end();
        let (lo, hi) = unquote_range(rest);
        hits.extend(named_hit(
            &t[first_start..first_end],
            &rest[lo..hi],
            base + from + lo,
            base + from + hi,
            false,
        ));
    }
}

/// A `.pgpass` line: the password is everything after the fourth colon that is
/// not escaped with a backslash (`\:` and `\\` stand for `:` and `\`).
fn pgpass_hit(t: &str, base: usize) -> Option<NativeHit> {
    let body = t.trim_end_matches('\r');
    let bytes = body.as_bytes();
    let mut colons = 0;
    let mut i = 0;
    let mut start = None;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b':' => {
                colons += 1;
                if colons == 4 {
                    start = Some(i + 1);
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let start = start?;
    let value = body[start..].replace("\\:", ":").replace("\\\\", "\\");
    named_hit("password", &value, base + start, base + body.len(), false)
}

/// The unquoted credentials of one line of a file of the given native form.
fn native_hits(form: NativeForm, line: &str) -> Vec<NativeHit> {
    let t = line.trim_start();
    if t.is_empty() || t.starts_with(['#', ';']) {
        return Vec::new();
    }
    let base = line.len() - t.len();
    let mut hits = Vec::new();
    match form {
        NativeForm::Dotenv | NativeForm::ShellScript => {
            let exported = t
                .strip_prefix("export")
                .filter(|r| r.starts_with(char::is_whitespace));
            let body = match (exported, form) {
                (Some(rest), _) => rest.trim_start(),
                (None, NativeForm::ShellScript) => return hits,
                (None, _) => t,
            };
            if let Some(eq) = body.find('=') {
                let rest_off = line.len() - body.len() + eq + 1;
                hits.extend(kv_hit(line, &body[..eq], rest_off, true, false));
            }
        }
        NativeForm::Ini | NativeForm::IniLiteral | NativeForm::Npmrc => {
            let npm = form == NativeForm::Npmrc;
            let sep = if npm { t.find('=') } else { t.find([':', '=']) };
            if let Some(i) = sep {
                hits.extend(kv_hit(line, &t[..i], base + i + 1, false, npm));
            }
        }
        NativeForm::Netrc => {
            for caps in NETRC_PASSWORD.captures_iter(line) {
                if let Some(m) = caps.name("v") {
                    let (lo, hi) = unquote_range(m.as_str());
                    hits.extend(named_hit(
                        "password",
                        &m.as_str()[lo..hi],
                        m.start() + lo,
                        m.start() + hi,
                        false,
                    ));
                }
            }
        }
        NativeForm::GitCredentials => {
            if let Some(m) = URL_CREDENTIAL.captures(line).and_then(|c| c.name("v")) {
                hits.extend(named_hit("password", m.as_str(), m.start(), m.end(), false));
            }
        }
        NativeForm::Pgpass => hits.extend(pgpass_hit(t, base)),
        NativeForm::Dockerfile => dockerfile_hits(t, base, &mut hits),
    }
    hits.retain(|h| !form.computes(line, h.start, h.end));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shannon_entropy() {
        // Low entropy (repetitive)
        assert!(shannon_entropy("aaaaaaaaaa") < 1.0);

        // High entropy (random-looking)
        assert!(shannon_entropy("aB3$kL9@mN2#") > 3.0);
    }

    #[test]
    fn test_mask_secret() {
        assert_eq!(mask_secret("short"), "*****");
        assert_eq!(mask_secret("AKIAIOSFODNN7EXAMPLE"), "AKIA************MPLE");
    }

    #[test]
    fn test_aws_key_pattern() {
        let pattern = &SECRET_PATTERNS[0];
        assert!(pattern.pattern.is_match("AKIAIOSFODNN7EXAMPLE"));
        assert!(!pattern.pattern.is_match("AKIA")); // Too short
    }

    #[test]
    fn test_private_key_pattern() {
        let pattern = &SECRET_PATTERNS[2];
        assert!(pattern.pattern.is_match("-----BEGIN RSA PRIVATE KEY-----"));
        assert!(pattern.pattern.is_match("-----BEGIN PRIVATE KEY-----"));
        let pgp = ["-----BEGIN PGP", " PRIVATE KEY", " BLOCK-----"].concat();
        assert!(pattern.pattern.is_match(&pgp));
    }

    #[cfg(unix)]
    #[test]
    fn test_classify_candidate_with_a_non_utf8_file_name() {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"caf\xe9.py");
        assert_eq!(classify_candidate(Path::new(name)), Some(FileKind::Text));
        let key = std::ffi::OsStr::from_bytes(b"caf\xe9.pem");
        assert_eq!(
            classify_candidate(Path::new(key)),
            Some(FileKind::KeyMaterial)
        );
    }

    #[test]
    fn test_test_file_detection() {
        assert!(TEST_FILE_PATTERNS.is_match("test_secrets.py"));
        assert!(TEST_FILE_PATTERNS.is_match("secrets.test.js"));
        assert!(TEST_FILE_PATTERNS.is_match("conftest.py"));
        assert!(!TEST_FILE_PATTERNS.is_match("secrets.py"));
    }

    #[test]
    fn test_severity_ordering() {
        assert!(Severity::Critical > Severity::High);
        assert!(Severity::High > Severity::Medium);
        assert!(Severity::Medium > Severity::Low);
    }

    #[test]
    fn test_extract_strings() {
        let strings = extract_strings(r#"api_key = "sk-abcdefghijklmnop""#);
        assert_eq!(strings.len(), 1);
        assert_eq!(strings[0], "sk-abcdefghijklmnop");
    }

    // ---- is_placeholder_pattern_match tests ----

    #[test]
    fn test_placeholder_skips_generic_patterns_only() {
        // Generic patterns ("API Key", "Password", "Secret") should be skippable
        assert!(is_placeholder_pattern_match(
            r#"API_KEY = "YOUR_API_KEY_HERE""#,
            "API Key"
        ));
        assert!(is_placeholder_pattern_match(
            r#"password = "REPLACE_ME""#,
            "Password"
        ));
        assert!(is_placeholder_pattern_match(
            r#"SECRET_TOKEN = "<your-secret-token>""#,
            "Secret"
        ));
    }

    #[test]
    fn test_placeholder_never_skips_specific_patterns() {
        // Specific patterns must never be skipped, even if value looks like placeholder
        assert!(!is_placeholder_pattern_match(
            r#"key = "YOUR_API_KEY_HERE""#,
            "AWS Access Key"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "YOUR_API_KEY_HERE""#,
            "AWS Secret Key"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "REPLACE_ME""#,
            "GitHub Token"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "REPLACE_ME""#,
            "Private Key"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "REPLACE_ME""#,
            "Database URL"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "REPLACE_ME""#,
            "Slack Token"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "REPLACE_ME""#,
            "JWT"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"key = "REPLACE_ME""#,
            "Bearer Token"
        ));
    }

    #[test]
    fn test_placeholder_uppercase_words() {
        // YOUR_ prefix
        assert!(is_placeholder_pattern_match(
            r#"api_key = "YOUR_KEY_VALUE""#,
            "API Key"
        ));
        // REPLACE
        assert!(is_placeholder_pattern_match(
            r#"secret = "REPLACE_THIS""#,
            "Secret"
        ));
        // EXAMPLE
        assert!(is_placeholder_pattern_match(
            r#"api_key = "EXAMPLE_KEY_12345""#,
            "API Key"
        ));
        // CHANGEME
        assert!(is_placeholder_pattern_match(
            r#"password = "CHANGEME""#,
            "Password"
        ));
        // FIXME
        assert!(is_placeholder_pattern_match(
            r#"token = "FIXME_token""#,
            "Secret"
        ));
        // TODO
        assert!(is_placeholder_pattern_match(
            r#"secret = "TODO_fill_this""#,
            "Secret"
        ));
        // INSERT
        assert!(is_placeholder_pattern_match(
            r#"password = "INSERT_PASSWORD""#,
            "Password"
        ));
        // PLACEHOLDER
        assert!(is_placeholder_pattern_match(
            r#"token = "PLACEHOLDER_value""#,
            "Secret"
        ));
    }

    #[test]
    fn test_placeholder_angle_bracket_templates() {
        assert!(is_placeholder_pattern_match(
            r#"password = "<password>""#,
            "Password"
        ));
        assert!(is_placeholder_pattern_match(
            r#"secret = "<your-api-key>""#,
            "Secret"
        ));
        assert!(is_placeholder_pattern_match(
            r#"token = "<insert-token-here>""#,
            "Secret"
        ));
    }

    #[test]
    fn test_placeholder_template_markers() {
        // ${...} style
        assert!(is_placeholder_pattern_match(
            r#"secret = "${SECRET_TOKEN}""#,
            "Secret"
        ));
        // {{...}} style
        assert!(is_placeholder_pattern_match(
            r#"password = "{{vault.password}}""#,
            "Password"
        ));
    }

    #[test]
    fn test_placeholder_repeated_filler_chars() {
        // All x's
        assert!(is_placeholder_pattern_match(
            r#"token = "xxx-xxx-xxx""#,
            "Secret"
        ));
        // All *'s
        assert!(is_placeholder_pattern_match(
            r#"password = "********""#,
            "Password"
        ));
        // All ?'s
        assert!(is_placeholder_pattern_match(
            r#"secret = "????????""#,
            "Secret"
        ));
        // All 0's
        assert!(is_placeholder_pattern_match(
            r#"token = "0000000000""#,
            "Secret"
        ));
        // Too short (2 chars) should not match filler
        assert!(!is_placeholder_pattern_match(
            r#"password = "xx""#,
            "Password"
        ));
    }

    #[test]
    fn test_placeholder_real_secrets_not_skipped() {
        // Real high-entropy secrets must NOT be treated as placeholders
        assert!(!is_placeholder_pattern_match(
            r#"api_key = "a3f8b2c1d4e5f6789012345678abcdef""#,
            "API Key"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"password = "S3cur3P@ssw0rd!2024""#,
            "Password"
        ));
        assert!(!is_placeholder_pattern_match(
            r#"secret = "K8mPqR3sT7uVwX2yZ4aBcDeFgHjKm""#,
            "Secret"
        ));
    }

    #[test]
    fn test_placeholder_no_value_portion() {
        // Lines without = or : should not be skipped (no value to extract)
        assert!(!is_placeholder_pattern_match(
            r#"echo "YOUR_API_KEY_HERE""#,
            "API Key"
        ));
    }

    #[test]
    fn test_placeholder_scan_file_integration() {
        // Integration: scan_file should filter out placeholder findings
        use std::io::Write;
        let dir = std::env::temp_dir().join("tldr_test_placeholder");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config_template.py");
        {
            let mut f = std::fs::File::create(&file).unwrap();
            writeln!(f, r#"SECRET = "REPLACE_ME""#).unwrap();
            writeln!(f, r#"TOKEN = "xxx-xxx-xxx""#).unwrap();
            writeln!(f, r#"PASSWORD = "<password>""#).unwrap();
        }
        let findings = scan_file(&file, 4.5).unwrap();
        let secret_findings: Vec<_> = findings
            .iter()
            .filter(|f| f.pattern == "Secret" || f.pattern == "Password" || f.pattern == "API Key")
            .collect();
        assert!(
            secret_findings.is_empty(),
            "Placeholder values should produce 0 pattern findings, got {}: {:?}",
            secret_findings.len(),
            secret_findings
                .iter()
                .map(|f| format!("{}: {}", f.line, f.pattern))
                .collect::<Vec<_>>()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_real_secrets_still_detected_after_placeholder_filter() {
        // Integration: real secrets must still be found
        use std::io::Write;
        let dir = std::env::temp_dir().join("tldr_test_real_secrets");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.py");
        {
            let mut f = std::fs::File::create(&file).unwrap();
            writeln!(f, r#"secret = "K8mPqR3sT7uVwX2yZ4aBcDeFgHjKmNpQr""#).unwrap();
            writeln!(f, r#"password = "S3cur3P@ssw0rd!2024""#).unwrap();
        }
        let findings = scan_file(&file, 4.5).unwrap();
        let secret_findings: Vec<_> = findings
            .iter()
            .filter(|f| f.pattern == "Secret" || f.pattern == "Password")
            .collect();
        assert!(
            !secret_findings.is_empty(),
            "Real secrets must still be detected after placeholder filter"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
