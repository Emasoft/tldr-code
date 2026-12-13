//! TLDR CLI - Token-efficient code analysis tool
//!
//! A Rust implementation of the TLDR code analysis tool providing:
//! - File tree traversal (`tree`)
//! - Code structure extraction (`structure`)
//! - Cross-file call graph building (`calls`)
//! - Impact analysis (`impact`)
//! - Dead code detection (`dead`)
//! - Reaching definitions (`reaching-defs`)
//! - Available expressions / CSE detection (`available`)
//! - Program slicing (`slice`)
//! - Token-based search with BM25 ranking + structure / call-graph signals (`search`); pass `--regex` for literal regex matching
//! - LLM context generation (`context`)
//! - Code smell detection (`smells`)
//!
//! # Performance Targets (Spec Section 7)
//! - Cold start: <100ms (M15 mitigation: lazy grammar loading)
//! - Parse time: <5ms per file
//! - Call graph: <5s for 10K LOC
//!
//! # Output Formats (Spec Section 3.2)
//! - `json`: Structured output with consistent field order (default)
//! - `text`: Human-readable formatted output
//! - `compact`: Minified JSON for piping
//!
//! # Mitigations Addressed
//! - M15: Cold start under 100ms via lazy grammar loading
//! - M19: JSON output differences via serde preserve_order
//! - M20: Better error messages with suggestions

use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

use tldr_core::Language;

// TRDD-H5A8IN11 phase 2: the governor front process and the `__job` side (unix only).
#[cfg(unix)]
mod governor_front;

use tldr_cli::commands::remaining::{ApiCheckArgs, VulnArgs};
use tldr_cli::commands::{
    ApiSurfaceArgs, AvailableArgs, BodyArgs, BugbotCheckArgs, CacheClearArgs, CacheStatsArgs,
    CallsArgs, ChangeImpactArgs, ChopArgs, ChurnArgs, ClonesArgs, CognitiveArgs, ComplexityArgs,
    ContextArgs, ContractsArgs, CoverageArgs, DaemonListArgs, DaemonLogArgs, DaemonNotifyArgs,
    DaemonQueryArgs, DaemonStartArgs, DaemonStatusArgs, DaemonStopArgs, DeadArgs, DeadStoresArgs,
    DebtArgs, DefinitionArgs, DepsArgs, DiagnosticsArgs, DiceArgs, DiffArgs, DoctorArgs,
    ExplainArgs, ExtractArgs, FixArgs, HalsteadArgs, HealthArgs, HotspotsArgs, HubsArgs,
    ImpactArgs, ImportersArgs, ImportsArgs, InheritanceArgs, InvariantsArgs, LocArgs, LogsArgs,
    OrderArgs, PatternsArgs, ReachingDefsArgs, ReferencesArgs, SecureArgs, SliceArgs,
    SmartSearchArgs, SmellsArgs, SpecsArgs, StatsArgs, StructureArgs, TaintArgs, TodoArgs,
    TreeArgs, VerifyArgs, WarmArgs, WhatbreaksArgs,
};
// Pattern analysis commands
use tldr_cli::commands::patterns::{
    CohesionArgs, CouplingArgs, InterfaceArgs, ResourcesArgs, TemporalArgs,
};
#[cfg(feature = "semantic")]
use tldr_cli::commands::{EmbedArgs, SemanticArgs, SimilarArgs};
use tldr_cli::output::{validate_format_for_command, OutputFormat};

/// TLDR - Token-efficient code analysis for LLMs
#[derive(Debug, Parser)]
#[command(
    name = "tldr",
    version,
    about = "Token-efficient code analysis tool",
    long_about = "TLDR provides code analysis commands optimized for LLM consumption.\n\n\
                  Commands are organized by analysis layer:\n\
                  - L1 (AST): tree, structure\n\
                  - L2 (Call Graph): calls, impact, dead\n\
                  - L3 (CFG): reaching-defs, available\n\
                  - L4 (DFG): dead-stores\n\
                  - L5 (PDG): slice\n\
                  - Search: search\n\
                  - Context: context\n\
                  - Quality: smells\n\
                  - Security: taint, vuln, secure\n\n\
                  Governor (Unix): every command except --help, --version, `daemon` and \
                  `governor status` waits in a machine-wide queue and runs at no more than \
                  50% duty per thread. Exit 75 (`tldr: busy`, nothing on stdout) means it \
                  waited longer than TLDR_QUEUE_TIMEOUT seconds (default 90): retry."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,

    /// Output format
    ///
    /// Supported by every command: json, text, compact.
    ///
    /// Command-specific formats (rejected at runtime by other commands):
    ///   sarif  — only: vuln, clones
    ///   dot    — only: calls, impact, hubs, inheritance, clones, deps
    ///
    /// cli-error-clarity-v2 (P2.BUG-5): possible values are hidden on the
    /// global help to avoid promising sarif/dot for every subcommand. Run
    /// `tldr <cmd> --help` to confirm what a specific command emits, and
    /// see `validate_format_for_command` in `output.rs` for the source of
    /// truth.
    #[arg(
        long,
        short = 'f',
        global = true,
        default_value = "json",
        hide_possible_values = true,
        value_name = "FORMAT"
    )]
    pub format: OutputFormat,

    /// Programming language (auto-detect if not specified)
    #[arg(long, short = 'l', global = true)]
    pub lang: Option<Language>,

    /// Suppress progress output
    #[arg(long, short = 'q', global = true)]
    pub quiet: bool,

    /// Enable verbose/debug output
    #[arg(long, short = 'v', global = true)]
    pub verbose: bool,
}

/// Available commands
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show file tree structure
    #[command(visible_alias = "t")]
    Tree(TreeArgs),

    /// Extract code structure (functions, classes, imports)
    #[command(visible_alias = "s")]
    Structure(StructureArgs),

    /// Filter and list log entries from a log file
    ///
    /// Streams the file through the native log-entry scanner and prints the
    /// entries matching all supplied filters: `--from`/`--to` (inclusive
    /// timestamp window), `--level` (normalized severity), `--grep`
    /// (raw-text substring).
    #[command(name = "logs")]
    Logs(LogsArgs),

    /// Build cross-file call graph
    #[command(visible_alias = "c")]
    Calls(CallsArgs),

    /// Analyze impact of changing a function
    #[command(visible_alias = "i")]
    Impact(ImpactArgs),

    /// Find dead (unreachable) code
    #[command(visible_alias = "d")]
    Dead(DeadArgs),

    // Cfg, Dfg, Ssa: archived (T5 deep analysis)
    /// Analyze reaching definitions for a function
    #[command(name = "reaching-defs", visible_alias = "rd")]
    ReachingDefs(ReachingDefsArgs),

    // Dominators, LiveVars: archived (T5 deep analysis)
    /// Analyze taint flows to detect security vulnerabilities
    #[command(visible_alias = "ta")]
    Taint(TaintArgs),

    // Alias: archived (T5 deep analysis)
    /// Analyze available expressions for CSE detection
    #[command(visible_alias = "av")]
    Available(AvailableArgs),

    // AbstractInterp: archived (T5 deep analysis)
    /// Compute program slice
    Slice(SliceArgs),

    /// Enriched search with function-level context cards (BM25 + structure + call graph)
    #[command(name = "search")]
    SmartSearch(SmartSearchArgs),

    /// Build LLM-ready context from entry point
    Context(ContextArgs),

    /// Detect code smells
    Smells(SmellsArgs),

    /// Extract complete module info from a file
    #[command(visible_alias = "e")]
    Extract(ExtractArgs),

    /// Parse import statements from a file
    Imports(ImportsArgs),

    /// Find files that import a given module
    Importers(ImportersArgs),

    /// Calculate function complexity metrics
    Complexity(ComplexityArgs),

    /// Analyze git-based code churn
    Churn(ChurnArgs),

    /// Analyze technical debt using SQALE method
    Debt(DebtArgs),

    /// Comprehensive code health dashboard
    #[command(visible_alias = "h")]
    Health(HealthArgs),

    /// Detect hub functions using centrality analysis
    Hubs(HubsArgs),

    /// Analyze what breaks if a target is changed
    #[command(visible_alias = "wb")]
    Whatbreaks(WhatbreaksArgs),

    /// Detect design patterns and coding conventions
    #[command(visible_alias = "p")]
    Patterns(PatternsArgs),

    /// Extract class inheritance hierarchies
    #[command(visible_alias = "inh")]
    Inheritance(InheritanceArgs),

    /// Find tests affected by code changes
    #[command(visible_alias = "ci", name = "change-impact")]
    ChangeImpact(ChangeImpactArgs),

    /// Analyze module dependencies
    #[command(visible_alias = "dep")]
    Deps(DepsArgs),

    /// Run type checking and linting
    #[command(visible_alias = "diag")]
    Diagnostics(DiagnosticsArgs),

    /// Check and install diagnostic tools
    #[command(visible_alias = "doc")]
    Doctor(DoctorArgs),

    /// Find all references to a symbol
    #[command(visible_alias = "refs")]
    References(ReferencesArgs),

    /// Detect code clones in a codebase
    #[command(visible_alias = "cl")]
    Clones(ClonesArgs),

    /// Compare similarity between two code fragments
    Dice(DiceArgs),

    // -------------------------------------------------------------------------
    // Session 15: Metrics Commands
    // -------------------------------------------------------------------------
    /// Count lines of code with type breakdown (code, comments, blanks)
    Loc(LocArgs),

    /// Calculate cognitive complexity for functions (SonarQube algorithm)
    #[command(visible_alias = "cog")]
    Cognitive(CognitiveArgs),

    /// Calculate Halstead complexity metrics per function
    #[command(visible_alias = "hal")]
    Halstead(HalsteadArgs),

    /// Parse coverage reports (Cobertura XML, LCOV, coverage.py JSON)
    #[command(visible_alias = "cov")]
    Coverage(CoverageArgs),

    /// Identify churn x complexity hotspots
    #[command(visible_alias = "hot")]
    Hotspots(HotspotsArgs),

    // -------------------------------------------------------------------------
    // Session 16: Semantic Search Commands (requires "semantic" feature)
    // -------------------------------------------------------------------------
    #[cfg(feature = "semantic")]
    /// Generate embeddings for code chunks
    #[command(visible_alias = "emb")]
    Embed(EmbedArgs),

    #[cfg(feature = "semantic")]
    /// Semantic code search using natural language
    #[command(visible_alias = "sem")]
    Semantic(SemanticArgs),

    #[cfg(feature = "semantic")]
    /// Find similar code fragments
    #[command(visible_alias = "sim")]
    Similar(SimilarArgs),

    // -------------------------------------------------------------------------
    // Session 17: Daemon Subsystem
    // -------------------------------------------------------------------------
    /// Daemon management commands (start, stop, status)
    #[command(subcommand)]
    Daemon(DaemonCommand),

    /// Cache management commands (stats, clear)
    #[command(subcommand)]
    Cache(CacheCommand),

    /// Machine-wide governor: slots, queue, load and duty (exit 75 = queue timeout,
    /// TLDR_QUEUE_TIMEOUT;
    /// https://github.com/Emasoft/tldr-code/blob/v0.4.1-fork.2/docs/governor.md)
    #[command(subcommand)]
    Governor(GovernorCommand),

    // -------------------------------------------------------------------------
    // Phase 7-8: Warm and Stats Commands
    // -------------------------------------------------------------------------
    /// Pre-warm call graph cache for faster subsequent queries
    #[command(visible_alias = "w")]
    Warm(WarmArgs),

    /// Show TLDR usage statistics
    Stats(StatsArgs),

    // -------------------------------------------------------------------------
    // Session 18: Contracts & Flow Commands
    // -------------------------------------------------------------------------
    /// Extract machine-readable API surface for a library/package
    #[command(visible_alias = "surf")]
    Surface(ApiSurfaceArgs),

    /// Infer pre/postconditions from guard clauses, assertions, isinstance checks
    #[command(visible_alias = "con")]
    Contracts(ContractsArgs),

    // Bounds: archived (T5 deep analysis)
    /// Find dead stores using SSA-based analysis
    #[command(visible_alias = "ds")]
    DeadStores(DeadStoresArgs),

    /// Compute the dependency closure between two lines (forward slice of FROM ∩ backward slice of TO).
    ///
    /// NOT a line-range extractor: output is not bounded by FROM..TO and may include lines
    /// outside the window (or nothing when no dependency path exists). For contiguous source
    /// use `tldr body`.
    #[command(name = "chop", visible_alias = "deps-between", alias = "chp")]
    Chop(ChopArgs),

    /// Print the exact contiguous source of a function body or line range — byte-faithful (preserves CRLF/BOM/whitespace). Safe to read or reconstruct from, unlike slice/chop.
    #[command(name = "body")]
    Body(BodyArgs),

    /// Report use-before-define / TDZ hazards computed from definition line ranges (JS/TS/Python).
    #[command(name = "order")]
    Order(OrderArgs),

    /// Extract behavioral specifications from pytest test files
    #[command(visible_alias = "sp")]
    Specs(SpecsArgs),

    /// Infer invariants from test execution traces (Daikon-lite)
    #[command(visible_alias = "inv")]
    Invariants(InvariantsArgs),

    /// Aggregated verification dashboard combining multiple analyses
    #[command(visible_alias = "ver")]
    Verify(VerifyArgs),

    // -------------------------------------------------------------------------
    // Pattern Analysis Commands (patterns module)
    // -------------------------------------------------------------------------
    /// Analyze class cohesion using LCOM4 metric
    #[command(visible_alias = "coh")]
    Cohesion(CohesionArgs),

    /// Mine temporal constraints (method call sequences)
    #[command(visible_alias = "tem")]
    Temporal(TemporalArgs),

    // Behavioral: archived (T5 deep analysis)
    /// Analyze resource lifecycle (leaks, double-close, use-after-close)
    #[command(visible_alias = "res")]
    Resources(ResourcesArgs),

    /// Analyze coupling between modules/classes via cross-module call edges
    /// (afferent/efferent, instability). Measures function-call coupling, not
    /// import-level dependencies — use `tldr deps` or `tldr imports` for that
    /// (P12.AGG12-14).
    #[command(visible_alias = "coup")]
    Coupling(CouplingArgs),

    /// Extract interface contracts (public API signatures, contracts)
    #[command(visible_alias = "iface")]
    Interface(InterfaceArgs),

    // -------------------------------------------------------------------------
    // Remaining Commands (Phase 4+)
    // -------------------------------------------------------------------------
    /// Comprehensive function analysis (signature, purity, complexity, callers, callees)
    #[command(visible_alias = "exp")]
    Explain(ExplainArgs),

    /// Aggregate improvement suggestions (dead code, complexity, cohesion, similar)
    Todo(TodoArgs),

    /// Security analysis dashboard (taint, resources, bounds, contracts, behavioral, mutability)
    #[command(visible_alias = "sec")]
    Secure(SecureArgs),

    /// Go-to-definition - find where a symbol is defined
    #[command(visible_alias = "def")]
    Definition(DefinitionArgs),

    /// AST-aware structural diff between two files
    ///
    /// Without `--semantic-only`, `identical` is true only when the two files have
    /// equal bytes. When the chosen granularity finds no change but the bytes
    /// differ (Markdown, JSON or YAML text, a top-level constant, an import, a
    /// comment outside any function), a fallback is reported instead and
    /// `fallback_granularity` names it (text mode prints `Granularity used:`): `line`
    /// (one change per differing line range) for data, markup and text formats and for
    /// files over 64 KB or with more than 100 changed lines, `token` (the token-level
    /// diff) for smaller code files with fewer changes.
    /// `granularity` keeps the value you asked for. If no granularity finds a
    /// change (whitespace or line endings only), one `format` change is reported.
    /// Directory forms (`-g class|file|module|architecture`) compare in two steps: first the
    /// structure (source files; `architecture`: directory layers), and only when that finds no
    /// change, the remaining files by their bytes, Markdown, JSON and YAML included.
    /// `architecture` skips the second step when a directory was added, removed or moved to
    /// another layer.
    #[command(visible_alias = "df")]
    Diff(DiffArgs),

    // DiffImpact: archived (superseded by change-impact)
    // /// Analyze impact of code changes - identify affected functions and suggest tests
    // #[command(name = "diff-impact", visible_alias = "di")]
    // DiffImpact(DiffImpactArgs),
    /// Detect API misuse patterns (missing timeouts, bare except, weak crypto, unclosed files)
    #[command(name = "api-check", visible_alias = "ac")]
    ApiCheck(ApiCheckArgs),

    /// Vulnerability scanning via taint analysis (SQL injection, XSS, command injection)
    Vuln(VulnArgs),
    // Gvn (EquivalenceArgs): archived (T5 deep analysis)

    // -------------------------------------------------------------------------
    // Fix: error diagnosis and auto-fix system
    // -------------------------------------------------------------------------
    /// Diagnose and auto-fix errors from compiler/runtime output.
    ///
    /// Auto-detects and parses error text from any of:
    ///   - Rust:      cargo build / cargo check / rustc errors (E0xxx)
    ///   - C/C++:     gcc / clang diagnostics (file:line:col: error: ...)
    ///   - Python:    tracebacks (NameError, AttributeError, ImportError)
    ///   - JS/TS:     jest / mocha test output, tsc errors (TS2xxx)
    ///   - Linters:   eslint --format json, ruff, pylint
    ///
    /// Pass error text via --error "...", --error-file path, or --stdin.
    #[command(visible_alias = "fx")]
    Fix(FixArgs),

    // -------------------------------------------------------------------------
    // Bugbot: automated bug detection on code changes
    // -------------------------------------------------------------------------
    /// Automated bug detection on code changes
    #[command(subcommand)]
    Bugbot(BugbotCommand),
}

/// Daemon subcommands
#[derive(Debug, Subcommand)]
pub enum DaemonCommand {
    /// Start the TLDR daemon (it answers from its cache and never computes;
    /// `tldr warm` fills the cache)
    Start(DaemonStartArgs),

    /// Stop the TLDR daemon
    Stop(DaemonStopArgs),

    /// Show daemon status
    Status(DaemonStatusArgs),

    /// Send a raw query to the daemon (a query not in its cache is answered
    /// {"status":"miss"}, exit 0)
    Query(DaemonQueryArgs),

    /// Notify daemon of file changes
    Notify(DaemonNotifyArgs),

    /// List all running daemons (multi-daemon registry, v0.3.0)
    List(DaemonListArgs),

    /// Read the daemon's persistent JSONL request log
    /// (.tldr/cache/daemon.log) with tail/filter options
    Log(DaemonLogArgs),
}

/// Cache subcommands
#[derive(Debug, Subcommand)]
pub enum CacheCommand {
    /// Show cache statistics
    Stats(CacheStatsArgs),

    /// Clear cache files (gracefully stops the project's daemon first — the
    /// daemon is left stopped; restart with `tldr daemon start`)
    Clear(CacheClearArgs),
}

/// Governor subcommands
#[derive(Debug, Subcommand)]
pub enum GovernorCommand {
    /// Print the governor state as JSON: ncpu, ceiling, held slots (lane, pid, duty),
    /// queue length, external load, tldr load and free cores
    Status,
}

/// Bugbot subcommands
#[derive(Debug, Subcommand)]
pub enum BugbotCommand {
    /// Run bugbot check on uncommitted changes
    Check(BugbotCheckArgs),
}

fn main() -> ExitCode {
    // TRDD-H5A8IN11 phase 2: `tldr __job <args>` is the hidden form a governed front process
    // re-executes itself with. Help, version and usage errors are handled by clap here,
    // in-process, before any slot is taken.
    // The supervisor holds its job here until the slot records carry the job process group.
    #[cfg(unix)]
    tldr_governor::gate::wait_for_supervisor();
    let mut raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let job_mode = raw_args.get(1).is_some_and(|a| a == "__job");
    if job_mode {
        raw_args.remove(1);
    }
    let cli = Cli::parse_from(raw_args.clone());
    #[cfg(unix)]
    {
        // INSIDE a grant (gate::in_grant: inherited slot descriptor, recorded process group
        // equal to ours, lock held): the `__job` child of a supervisor, or a tldr that job
        // started. It takes no slot and runs in-process. Anything else, a hand-run `__job`
        // included, goes through the queue like any caller (the front re-executes the
        // arguments without `__job`).
        if governor_front::inside_a_grant() {
            // governor-router-cache-only-v1: this process already holds a slot, so its daemon
            // router must only READ the daemon cache (a daemon that computed for it would run
            // outside every slot). See `daemon_router::try_daemon_route_with`.
            tldr_cli::commands::daemon_router::set_in_grant(true);
            if job_mode {
                governor_front::size_job_pool();
            } else {
                governor_front::size_nested_pool();
            }
        } else if let Some(lane) = governor_lane(&cli.command) {
            return governor_front::run_front(lane, &raw_args[1..]);
        }
    }

    // TRDD-BZCC3PSD: a reader that closes the pipe is not a failure (see
    // `exit_quietly_on_closed_stdout`). The foreground daemon is the one
    // process that must outlive its stdout, so it keeps the default hook.
    if !matches!(&cli.command, Command::Daemon(DaemonCommand::Start(args)) if args.foreground) {
        exit_quietly_on_closed_stdout();
    }

    // Set up verbose logging if requested
    if cli.verbose {
        std::env::set_var("TLDR_LOG", "debug");
    }

    // TRDD-JC5WUKRQ: a one-shot command keeps the folders its walk could not
    // open and says so in its answer (see `output::finish_walk_issues`).
    // `daemon start` is long-lived: it records nothing, so nothing piles up.
    if !matches!(cli.command, Command::Daemon(DaemonCommand::Start(_))) {
        tldr_core::walker::start_recording_walk_issues();
    }

    // Run the command
    let result = run_command(&cli);

    // The walk issues no report has named yet go last in the output (stdout
    // block in text format, stderr lines for every other format). A command
    // that names a folder itself (`vuln`) has told the sink, so only a folder
    // nobody named is left here.
    // A broken pipe here ends quietly, like any other write (`is_broken_pipe`).
    // A command that failed after printing its report (a non-zero exit by
    // design) still names the folders it could not read: the report on screen
    // looks complete otherwise.
    let result = match result {
        Ok(()) => tldr_cli::output::finish_walk_issues(cli.format).map_err(anyhow::Error::from),
        Err(e) => {
            if !is_broken_pipe(&e) {
                let _ = tldr_cli::output::finish_walk_issues(cli.format);
            }
            Err(e)
        }
    };

    // Handle result
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Issue #12: Unix pipe convention. When the stdout reader goes
            // away mid-write (`tldr search fn <dir> -f json | head -c 1`),
            // writes fail with `ErrorKind::BrokenPipe`. That is the READER's
            // decision, not a tldr failure — downstream tools routinely
            // consume a prefix and exit early (`head`, `grep -m`, `less`).
            // Reporting "Error: Broken pipe (os error 32)" with exit 1 made
            // every such pipeline look broken. Exit 0, silently. This check
            // lives at the single top-level error boundary, so it applies to
            // every command, not per-command.
            if is_broken_pipe(&e) {
                return ExitCode::SUCCESS;
            }

            // Print error with helpful context (M20 mitigation)
            eprintln!("Error: {}", e);

            // Print chain of errors for debugging
            if cli.verbose {
                let mut source = e.source();
                while let Some(err) = source {
                    eprintln!("  Caused by: {}", err);
                    source = err.source();
                }
            }

            // Return appropriate exit code based on error type
            if let Some(bugbot_err) =
                e.downcast_ref::<tldr_cli::commands::bugbot::BugbotExitError>()
            {
                ExitCode::from(bugbot_err.exit_code())
            } else if let Some(tldr_err) = e.downcast_ref::<tldr_core::TldrError>() {
                ExitCode::from(tldr_err.exit_code() as u8)
            } else if let Some(remaining_err) =
                e.downcast_ref::<tldr_cli::commands::remaining::RemainingError>()
            {
                ExitCode::from(remaining_err.exit_code() as u8)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

/// TRDD-BZCC3PSD: turn the std panic "failed printing to stdout: Broken pipe"
/// into a quiet exit 0, for every command at once.
///
/// WHY a panic hook and not a fix at each print site: the commands write
/// their reports with many `println!`/`print!` calls, and
/// `println!` PANICS (exit 101, a backtrace note on stderr) when stdout is a
/// pipe whose reader has gone, e.g. `tldr diff a b | head -0`. The
/// `is_broken_pipe` check below only sees the `io::Error` that
/// `OutputWriter` returns, so each command that printed with `println!`
/// still crashed (diff, coupling, interface, vuln, secure, resources,
/// cohesion, temporal, warm, stats, daemon status/list/stop/log, cache ...)
/// and every new `println!` would be the same bug again. A closed pipe is the
/// reader decision, not a tldr failure (issue #12), so the one place that
/// sees every panic, on every thread, ends the process with exit 0 and says
/// nothing. Any other panic goes to the previous (default) hook unchanged.
fn exit_quietly_on_closed_stdout() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("");
        if is_closed_stdout_panic(message) {
            std::process::exit(0);
        }
        default_hook(info);
    }));
}

/// Is this the panic message of `print!`/`println!` on a stdout whose reader
/// is gone? std words it `failed printing to stdout: {io error}`; the io
/// error text is localised on Windows, so match the numeric OS code (EPIPE
/// on Unix; ERROR_BROKEN_PIPE and ERROR_NO_DATA on Windows) as well as the
/// English text. A failure to print for another reason (disk full on a
/// redirect to a file, say) is a real failure and keeps its panic.
fn is_closed_stdout_panic(message: &str) -> bool {
    #[cfg(not(windows))]
    const CLOSED_PIPE_CODES: &[&str] = &["os error 32"];
    #[cfg(windows)]
    const CLOSED_PIPE_CODES: &[&str] = &["os error 109", "os error 232"];
    message.starts_with("failed printing to stdout:")
        && (message.contains("Broken pipe")
            || CLOSED_PIPE_CODES.iter().any(|code| message.contains(code)))
}

/// Issue #12: does this error chain end in a `BrokenPipe` IO failure?
///
/// Walks the whole `anyhow` chain because EPIPE surfaces through two
/// wrappers depending on the command's plumbing: commands writing through
/// `OutputWriter` bubble the raw `std::io::Error` (anyhow `?` conversion),
/// while commands that map it through tldr-core produce
/// `TldrError::IoError` (`#[error(transparent)]`, whose `source()` is the
/// original io error). Both must be recognized here or the same pipeline
/// behaves differently per command.
fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain()
        .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
        .any(|io_err| io_err.kind() == std::io::ErrorKind::BrokenPipe)
}

/// Stable, user-facing name for a `Command` variant.
///
/// Used by `validate_format_for_command` (format-flag-strictness-v1) so that
/// error messages name the actual subcommand (`smells`, `vuln`, ...) rather
/// than the Rust enum variant. Names match what users type on the CLI.
fn command_name(cmd: &Command) -> &'static str {
    match cmd {
        Command::Tree(_) => "tree",
        Command::Structure(_) => "structure",
        Command::Logs(_) => "logs",
        Command::Calls(_) => "calls",
        Command::Impact(_) => "impact",
        Command::Dead(_) => "dead",
        Command::ReachingDefs(_) => "reaching-defs",
        Command::Taint(_) => "taint",
        Command::Available(_) => "available",
        Command::Slice(_) => "slice",
        Command::SmartSearch(_) => "search",
        Command::Context(_) => "context",
        Command::Smells(_) => "smells",
        Command::Extract(_) => "extract",
        Command::Imports(_) => "imports",
        Command::Importers(_) => "importers",
        Command::Complexity(_) => "complexity",
        Command::Churn(_) => "churn",
        Command::Debt(_) => "debt",
        Command::Health(_) => "health",
        Command::Hubs(_) => "hubs",
        Command::Whatbreaks(_) => "whatbreaks",
        Command::Patterns(_) => "patterns",
        Command::Inheritance(_) => "inheritance",
        Command::ChangeImpact(_) => "change-impact",
        Command::Deps(_) => "deps",
        Command::Diagnostics(_) => "diagnostics",
        Command::Doctor(_) => "doctor",
        Command::References(_) => "references",
        Command::Clones(_) => "clones",
        Command::Dice(_) => "dice",
        Command::Loc(_) => "loc",
        Command::Cognitive(_) => "cognitive",
        Command::Halstead(_) => "halstead",
        Command::Coverage(_) => "coverage",
        Command::Hotspots(_) => "hotspots",
        #[cfg(feature = "semantic")]
        Command::Embed(_) => "embed",
        #[cfg(feature = "semantic")]
        Command::Semantic(_) => "semantic",
        #[cfg(feature = "semantic")]
        Command::Similar(_) => "similar",
        Command::Daemon(sub) => match sub {
            DaemonCommand::Start(_) => "daemon start",
            DaemonCommand::Stop(_) => "daemon stop",
            DaemonCommand::Status(_) => "daemon status",
            DaemonCommand::Query(_) => "daemon query",
            DaemonCommand::Notify(_) => "daemon notify",
            DaemonCommand::List(_) => "daemon list",
            DaemonCommand::Log(_) => "daemon log",
        },
        Command::Cache(sub) => match sub {
            CacheCommand::Stats(_) => "cache stats",
            CacheCommand::Clear(_) => "cache clear",
        },
        Command::Warm(_) => "warm",
        Command::Stats(_) => "stats",
        Command::Surface(_) => "surface",
        Command::Contracts(_) => "contracts",
        Command::DeadStores(_) => "dead-stores",
        Command::Chop(_) => "chop",
        Command::Body(_) => "body",
        Command::Order(_) => "order",
        Command::Specs(_) => "specs",
        Command::Invariants(_) => "invariants",
        Command::Verify(_) => "verify",
        Command::Cohesion(_) => "cohesion",
        Command::Temporal(_) => "temporal",
        Command::Resources(_) => "resources",
        Command::Coupling(_) => "coupling",
        Command::Interface(_) => "interface",
        Command::Explain(_) => "explain",
        Command::Todo(_) => "todo",
        Command::Secure(_) => "secure",
        Command::Definition(_) => "definition",
        Command::Diff(_) => "diff",
        Command::ApiCheck(_) => "api-check",
        Command::Vuln(_) => "vuln",
        Command::Fix(_) => "fix",
        Command::Governor(GovernorCommand::Status) => "governor status",
        Command::Bugbot(sub) => match sub {
            BugbotCommand::Check(_) => "bugbot check",
        },
    }
}

/// `tldr governor status`: the state of the machine-wide governor as JSON.
#[cfg(unix)]
fn governor_status(format: OutputFormat) -> Result<()> {
    let state = governor_front::status_json()?;
    let text = if matches!(format, OutputFormat::Compact) {
        serde_json::to_string(&state)?
    } else {
        serde_json::to_string_pretty(&state)?
    };
    println!("{text}");
    Ok(())
}

#[cfg(not(unix))]
fn governor_status(_format: OutputFormat) -> Result<()> {
    anyhow::bail!("the governor is not implemented on this platform")
}

/// Governor lane of a command, `None` for the commands that run in-process: the long-lived
/// daemon (phase 3) and `governor status`. `body` is always light. `structure`, `extract`,
/// `imports` and `search` are light when their path argument is one regular file of at most
/// 2 MiB: such a read must not be refused as busy while a folder job holds the heavy lane.
/// Everything else is heavy.
#[cfg(unix)]
fn governor_lane(cmd: &Command) -> Option<tldr_governor::slots::Lane> {
    use tldr_governor::slots::Lane;
    match cmd {
        Command::Daemon(_) | Command::Governor(_) => None,
        Command::Body(_) => Some(Lane::Light),
        Command::Structure(args) if is_light_single_file(&args.path) => Some(Lane::Light),
        Command::Extract(args) if is_light_single_file(&args.file) => Some(Lane::Light),
        Command::SmartSearch(args) if is_light_single_file(&args.path) => Some(Lane::Light),
        Command::Imports(args) if is_light_single_file(&args.file) => Some(Lane::Light),
        _ => Some(Lane::Heavy),
    }
}

/// Largest regular file (bytes) that a single-file `structure`, `extract`, `imports` or `search`
/// may read on the light lane.
#[cfg(unix)]
const LIGHT_SINGLE_FILE_MAX_BYTES: u64 = 2 * 1024 * 1024;

/// True when `path` is a regular file of at most `LIGHT_SINGLE_FILE_MAX_BYTES` bytes. Only the
/// metadata is read, never the file. A folder, a FIFO, a missing path or a metadata error is not
/// light, so the command takes the heavy lane as before.
#[cfg(unix)]
fn is_light_single_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.len() <= LIGHT_SINGLE_FILE_MAX_BYTES)
}

fn run_command(cli: &Cli) -> Result<()> {
    // format-flag-strictness-v1: reject (cmd, format) pairs where the command
    // does not actually emit the requested format. Without this, callers
    // (especially CI wiring up SARIF for code-scanning) silently received
    // plain JSON and believed SARIF was being produced.
    if let Err(msg) = validate_format_for_command(command_name(&cli.command), cli.format) {
        anyhow::bail!(msg);
    }

    // low-cleanup-bundle-v1 (L8): propagate the global `--quiet`/`-q` flag
    // through `TLDR_QUIET=1` so library code outside the CLI's writer path
    // (notably `Embedder::new`'s model-load banner) can suppress its own
    // stderr output. Without this, `tldr semantic --quiet "query"` still
    // printed 3+ lines from the embedder bootstrap.
    //
    // high-bundle-progress-determinism-coverage-v1 (N1): also set the env
    // flag when the user picked a machine-readable format so that any
    // process-level banner (stderr-bound) shuts up too. Note the in-CLI
    // `OutputWriter::progress` already auto-suppresses for json/sarif/
    // compact (see crates/tldr-cli/src/output.rs); this env flag covers
    // the library-side banners that don't go through the writer.
    let auto_quiet_env = matches!(
        cli.format,
        OutputFormat::Json | OutputFormat::Compact | OutputFormat::Sarif
    );
    if cli.quiet || auto_quiet_env {
        std::env::set_var("TLDR_QUIET", "1");
    }
    // Keep `q == cli.quiet` for the dispatch table so that commands which
    // (legitimately or not) wrap their *actual* JSON emission in
    // `if !quiet` keep emitting on json. The N1 progress-suppression now
    // lives in `OutputWriter::progress` itself and triggers automatically
    // for machine-readable formats — no need to pierce the dispatch table.
    let q = cli.quiet;

    match &cli.command {
        Command::Tree(args) => args.run(cli.format, q),
        Command::Structure(args) => args.run(cli.format, q),
        Command::Logs(args) => args.run(cli.format, q),
        Command::Calls(args) => args.run(cli.format, q),
        Command::Impact(args) => args.run(cli.format, q),
        Command::Dead(args) => args.run(cli.format, q),
        // Cfg, Dfg, Ssa, Dominators, LiveVars, Alias, AbstractInterp: archived
        Command::ReachingDefs(args) => args.run(cli.format, q),
        Command::Taint(args) => args.run(cli.format, q),
        Command::Available(args) => args.run(cli.format, q),
        Command::Slice(args) => args.run(cli.format, q),
        Command::SmartSearch(args) => args.run(cli.format, q),
        Command::Context(args) => args.run(cli.format, q),
        Command::Smells(args) => args.run(cli.format, q),
        Command::Extract(args) => args.run(cli.format, q),
        Command::Imports(args) => args.run(cli.format, q),
        Command::Importers(args) => args.run(cli.format, q),
        Command::Complexity(args) => args.run(cli.format, q),
        Command::Churn(args) => args.run(cli.format, q),
        Command::Debt(args) => args.run(cli.format, q, cli.lang),
        Command::Health(args) => args.run(cli.format, q, cli.lang),
        Command::Hubs(args) => args.run(cli.format, q),
        Command::Whatbreaks(args) => args.run(cli.format, q),
        Command::Patterns(args) => args.run(cli.format, q),
        Command::Inheritance(args) => args.run(cli.format, q),
        Command::ChangeImpact(args) => args.run(cli.format, q),
        Command::Deps(args) => args.run(cli.format, q),
        Command::Diagnostics(args) => args.run(cli.format, q),
        // Doctor respects --format like all other commands
        Command::Doctor(args) => args.run(cli.format, q),
        Command::References(args) => args.run(cli.format, q, cli.lang),
        Command::Clones(args) => args.run(cli.format, q, cli.lang),
        Command::Dice(args) => args.run(cli.format, q),
        // Session 15: Metrics commands
        Command::Loc(args) => args.run(cli.format, q),
        Command::Cognitive(args) => args.run(cli.format, q),
        Command::Halstead(args) => args.run(cli.format, q),
        Command::Coverage(args) => args.run(cli.format, q),
        Command::Hotspots(args) => args.run(cli.format, q),
        // Session 16: Semantic search commands
        #[cfg(feature = "semantic")]
        Command::Embed(args) => args.run(cli.format, q),
        #[cfg(feature = "semantic")]
        Command::Semantic(args) => args.run(cli.format, q),
        #[cfg(feature = "semantic")]
        Command::Similar(args) => args.run(cli.format, q),
        // Session 17: Daemon subsystem
        Command::Daemon(daemon_cmd) => match daemon_cmd {
            DaemonCommand::Start(args) => args.run(cli.format, q),
            DaemonCommand::Stop(args) => args.run(cli.format, q),
            DaemonCommand::Status(args) => args.run(cli.format, q),
            DaemonCommand::Query(args) => args.run(cli.format, q),
            DaemonCommand::Notify(args) => args.run(cli.format, q),
            DaemonCommand::List(args) => args.run(cli.format, q),
            DaemonCommand::Log(args) => args.run(cli.format, q),
        },
        // Cache management commands
        Command::Cache(cache_cmd) => match cache_cmd {
            CacheCommand::Stats(args) => args.run(cli.format, q),
            CacheCommand::Clear(args) => args.run(cli.format, q),
        },
        // Phase 7-8: Warm and Stats commands
        Command::Warm(args) => args.run(cli.format, q),
        Command::Stats(args) => args.run(cli.format, q),
        // Session 18: API Surface
        Command::Surface(args) => args.run(cli.format, q, cli.lang),
        // Behavioral contracts (pre/postconditions)
        Command::Contracts(args) => args.run(cli.format, q),
        // Bounds: archived
        Command::DeadStores(args) => args.run(cli.format, q),
        Command::Chop(args) => args.run(cli.format, q),
        Command::Body(args) => args.run(cli.format, q, cli.lang),
        // Issue #8b: definition-order / TDZ report — threads (format, quiet, lang)
        // exactly like References.
        Command::Order(args) => args.run(cli.format, q, cli.lang),
        Command::Specs(args) => args.run(cli.format, q),
        Command::Invariants(args) => args.run(cli.format, q),
        Command::Verify(args) => args.run(cli.format, q),
        // Pattern analysis commands
        Command::Cohesion(args) => args.run(cli.format),
        Command::Temporal(args) => args.run(cli.format),
        // Behavioral: archived
        Command::Resources(args) => args.run(cli.format),
        Command::Coupling(args) => {
            tldr_cli::commands::patterns::coupling::run(args.clone(), cli.format)
        }
        Command::Interface(args) => {
            tldr_cli::commands::patterns::interface::run(args.clone(), cli.format)
        }
        // Remaining commands
        Command::Explain(args) => args.run(cli.format, q),
        Command::Todo(args) => args.run(cli.format, q, cli.lang),
        Command::Secure(args) => args.run(cli.format),
        Command::Definition(args) => args.run(cli.format, q, cli.lang),
        Command::Diff(args) => args.run(cli.format),
        // DiffImpact: archived (superseded by change-impact)
        Command::ApiCheck(args) => args.run(cli.format, q, cli.lang),
        Command::Vuln(args) => args.run(cli.format),
        // Gvn: archived
        // Fix: error diagnosis and auto-fix
        Command::Fix(args) => args.run(cli.format, q, cli.lang),
        // Governor
        Command::Governor(GovernorCommand::Status) => governor_status(cli.format),
        // Bugbot
        Command::Bugbot(bugbot_cmd) => match bugbot_cmd {
            BugbotCommand::Check(args) => args.run(cli.format, q, cli.lang),
        },
    }
}
