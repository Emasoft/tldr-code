//! Thin wrapper that re-exports the tldr-mcp binary.
//! This exists so cargo-dist bundles all TLDR binaries into a single archive.

fn main() -> std::process::ExitCode {
    // TRDD-H5A8IN11 phase 3c: the server runs every tool call that misses its cache as a governed
    // child of this binary (`tldr-mcp __job <spec>`). That entry must run before the server, and
    // it refuses to compute without a grant.
    #[cfg(unix)]
    if let Some(code) = tldr_mcp::job::run_if_job() {
        return code;
    }
    tldr_mcp::run();
    std::process::ExitCode::SUCCESS
}
