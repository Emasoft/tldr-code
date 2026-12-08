//! Daemon subsystem for TLDR CLI
//!
//! Provides a persistent background process that holds indexes in memory for fast
//! queries, implements Salsa-style query memoization, and tracks usage statistics.
//!
//! # Architecture
//!
//! ```text
//! +-----------------------------------------------------------------+
//! |                          CLI Layer                               |
//! |  daemon start | stop | status | query | notify | stats | warm   |
//! +-----------------------------------------------------------------+
//!                                |
//!                    +-----------v-----------+
//!                    |    IPC Transport      |
//!                    |  Unix Socket (Unix)   |
//!                    |  TCP Socket (Windows) |
//!                    +-----------+-----------+
//!                                |
//! +-----------------------------------------------------------------+
//! |                        TLDRDaemon                                |
//! |  +-------------+  +-------------+  +-------------+              |
//! |  | SalsaDB     |  | Dedup Index |  | Stats Store |              |
//! |  | (memoize)   |  | (content-   |  | (per-session|              |
//! |  |             |  |  hash)      |  |  tracking)  |              |
//! |  +-------------+  +-------------+  +-------------+              |
//! +-----------------------------------------------------------------+
//! ```
//!
//! # Modules
//!
//! - `types`: Core data types for configuration, status, and statistics
//! - `error`: Error types for daemon operations
//! - `pid`: PID file locking for daemon singleton enforcement
//! - `ipc`: IPC client/server for socket communication
//! - `salsa`: Salsa-style incremental computation cache
//! - `daemon`: Main daemon process and command handlers
//! - `start`: Daemon start command
//! - `stop`: Daemon stop command
//! - `status`: Daemon status command
//! - `log`: Daemon log reader command (issue #67 residual)
//! - `query`: Low-level query passthrough command
//! - `notify`: File change notification command
//! - `warm`: Cache warming command (3b stage 2: computes in the caller grant on a
//!   compute-only daemon instance and hands the entries to the served daemon with
//!   `put_entries`; the served daemon never computes)
//! - `list`: Daemon registry listing
//! - `logging`: Persistent JSONL request log (issue #67)
//! - `cache_stats`: Cache statistics command
//! - `cache_clear`: Cache clearing command

pub mod cache_clear;
pub mod cache_stats;
pub mod daemon_active;
#[path = "daemon.rs"]
pub mod daemon_impl;
pub mod daemon_registry;
pub mod error;
pub mod ipc;
pub mod list;
pub mod log;
pub mod logging;
pub mod notify;
pub mod pid;
pub mod query;
pub mod salsa;
pub mod scoped;
pub mod start;
pub mod stats;
pub mod status;
pub mod stop;
pub mod types;
pub mod warm;
pub use daemon_impl as daemon;

// Re-export core types for convenience
pub use error::{DaemonError, DaemonResult};
pub use ipc::{
    check_socket_alive, cleanup_socket, read_command, send_command, send_raw_command,
    send_response, validate_socket_path, IpcListener, IpcStream, CONNECTION_TIMEOUT_SECS,
    MAX_MESSAGE_SIZE, READ_TIMEOUT_SECS,
};
pub use logging::{
    daemon_log_path, log_client_fallback, read_daemon_log, DaemonLogEntry, DaemonLogRead,
    DaemonLogger, LogQuery, DAEMON_LOG_FILENAME, DEFAULT_LOG_TAIL, EVENT_ERROR, EVENT_FALLBACK,
    EVENT_LIFECYCLE, EVENT_REQUEST, EVENT_RESPONSE, EVENT_SLOW, LOG_READ_CAP_BYTES, MAX_LOG_BYTES,
    SLOW_REQUEST_MS,
};
pub use pid::{
    check_stale_pid, cleanup_stale_pid, compute_hash, compute_pid_path, compute_socket_path,
    is_process_running, try_acquire_lock, PidGuard,
};
pub use salsa::{
    hash_args, hash_path, CacheEntry, QueryCache, QueryKey, TransferEntry, DEFAULT_MAX_ENTRIES,
};
pub use types::{
    // Statistics
    AllSessionsSummary,
    CacheFileInfo,
    // 3b stage 2: the identity a `put_entries` chunk repeats
    CacheGuard,
    // Configuration
    ComputeMode,
    // IPC Messages
    DaemonCommand,
    DaemonConfig,
    DaemonResponse,
    // Status
    DaemonStatus,
    DedupStats,
    GlobalStats,
    HookStats,
    SalsaCacheStats,
    SessionStats,
    // Constants
    DEFAULT_REINDEX_THRESHOLD,
    HOOK_FLUSH_THRESHOLD,
    IDLE_TIMEOUT,
    IDLE_TIMEOUT_SECS,
};

// Re-export daemon components
pub use daemon_impl::TLDRDaemon;

// Re-export CLI argument types for main.rs integration
pub use cache_clear::CacheClearArgs;
pub use cache_stats::CacheStatsArgs;
pub use list::DaemonListArgs;
pub use log::DaemonLogArgs;
pub use notify::DaemonNotifyArgs;
pub use query::DaemonQueryArgs;
pub use start::DaemonStartArgs;
pub use stats::StatsArgs;
pub use status::DaemonStatusArgs;
pub use stop::DaemonStopArgs;
pub use warm::WarmArgs;
