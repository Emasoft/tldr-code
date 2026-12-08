# Daemon Commands

Daemon commands manage the persistent cache daemon for faster repeated queries.

## daemon

**Purpose:** Daemon management commands.

**Implementation:** `crates/tldr-cli/src/commands/daemon/`

**Subcommands:**

### daemon start

Start the TLDR daemon for caching.

```bash
tldr daemon start

# With custom project
tldr daemon start --project /path/to/project

# Stay in the foreground (no daemonizing)
tldr daemon start --foreground
```

Flags: `-p/--project <PROJECT>` (default: current directory) and `--foreground` (run in the foreground instead of daemonizing). There are no `--tcp`, `--port`, or `--idle-timeout` flags: on Windows (or wherever Unix sockets are unavailable) the daemon automatically falls back to TCP on `127.0.0.1:<port>` with a hash-derived port (`49152 + hash % 10000`), and the idle timeout is fixed (default 300 s), not user-configurable.

**How it works:**
1. Creates a Unix domain socket at `<system-temp-dir>/tldr-{md5-8hex}-v{version}.sock` — the hash is the first 8 hex chars of the MD5 of the canonicalized project path and the version is the binary version (e.g. `/tmp/tldr-1a2b3c4d-v0.4.1.sock`). Override the socket directory with `TLDR_SOCKET_DIR` (`crates/tldr-daemon/src/server.rs:49-71`).
2. Starts HTTP server on socket
3. Background process caches analysis results

### daemon stop

Stop the running daemon.

```bash
tldr daemon stop
```

### daemon status

Check if daemon is running.

```bash
tldr daemon status
```

### daemon query

Send raw query to daemon.

```bash
tldr daemon query '{"cmd":"stats"}'
```

When the walk of a daemon request could not open a folder, the daemon answers with `{"result": <answer>, "walk_issues": [{"path": "...", "detail": "..."}]}` instead of the bare answer. Answers with no unreadable folder are unchanged. The tldr command line unwraps this reply and names the unreadable folders, as a direct run does. `tldr daemon query` prints the reply of the daemon as is, so it shows the wrapper in that case. Such an answer is not cached.

A served daemon (`tldr daemon start`) never computes (3b stage 1, TRDD-H5A8IN11): every heavy request, flagged `cache_only` or not, is answered from the cache or with `{"status":"miss","error":"cache miss: this daemon never computes; the client computes"}`, and `tldr daemon query` prints that reply and exits 0. A request with no `language` for a project-wide command (`context`, `calls`, `impact`, `dead`, `arch`, `importers`, `change_impact`, `enriched_search` on a directory) is a miss without walking the tree. `semantic` is refused with an error (run `tldr semantic` directly). The tldr command line falls back to computing in its own grant. The only way entries enter a served daemon cache is `put_entries` (3b stage 2): the results `tldr warm` computed in its own slot, accepted only while the daemon identity, build, cache schema and revision still match the `cache_guard` its `status` reports. A cached entry is keyed on the path string the daemon uses (the canonical project path, `/private/var/...` rather than `/var/...` on macOS). The tldr commands send their `path` / `file` canonicalized (TRDD-CUGF3G0B: a relative path or a symlinked spelling resolves first, a path that does not exist is sent as typed), so a path typed raw finds the warmed entry; a raw socket request or `tldr daemon query` must spell the canonical path itself.

### daemon notify

Notify daemon of file changes (invalidates cache).

```bash
tldr daemon notify src/main.py
tldr daemon notify src/
```

### daemon list

List all running daemons (multi-daemon registry, v0.3.0).

```bash
tldr daemon list
```

### daemon log

Read the daemon's persistent JSONL request log (`.tldr/cache/daemon.log`) with tail/filter options.

```bash
tldr daemon log

# Last 50 entries (after filtering; 0 = all entries; default 100)
tldr daemon log --tail 50

# Only entries of a given event type
# (case-insensitive: request|response|lifecycle|slow|fallback|error)
tldr daemon log --event error

# Only entries for one command (case-insensitive), e.g. extract or ping
tldr daemon log --command extract

# Emit a JSON array even under --format text
tldr daemon log --json
```

`-p/--project <PROJECT>` defaults to the current directory, or to the running daemon's project when exactly one daemon is live.

---

## cache

**Purpose:** Cache management commands.

### cache stats

Show cache statistics.

```bash
tldr cache stats
```

### cache clear

Clear all cache files. Gracefully stops the project's daemon first — the daemon is left stopped; restart it with `tldr daemon start`.

```bash
tldr cache clear
```

---

## warm

**Alias:** `w`

**Purpose:** Pre-warm call graph cache for faster subsequent queries.

**Implementation:** `crates/tldr-cli/src/commands/daemon/warm.rs`

```bash
tldr warm src/

# Start the daemon first when none runs (the warm still runs in this process)
tldr warm src/ -b
```

**How it works:**
1. With a daemon running for the project (or with `-b`, which starts one when none runs), `tldr warm` reads the daemon `cache_guard` from its status (identity, build, cache schema, revision).
2. It computes the warm itself, in its own governor slot (a heavy job): call graph, structure, file tree and the per-file slots, in the language the project is detected as. The served daemon never computes.
3. It hands the results to the daemon with `put_entries`, in chunks of at most 8 MiB, each carrying the revision read in step 1. A file change notified in between (or a daemon restart or upgrade) makes the daemon refuse the chunk as `stale`; `tldr warm` stops there and reports what was stored and dropped. Entries computed but none stored is an error (non-zero exit, counts on stderr).
4. The warmed call-graph slot holds the `CallGraphOutput` a default `tldr calls` reads (the default `--max-items` of 200) and is handed over like every other slot (TRDD-CUGF3G0B).
5. A daemon started by an older binary has no `cache_guard`: `tldr warm` fails with a message naming `tldr daemon stop` then `tldr daemon start`.
6. `tldr warm` with no daemon running (and no `-b`) still writes the call-graph cache file (`.tldr/cache/call_graph.json`).

**Measured reality (re-verified on this checkout, 0.4.1-fork.1):** warming gave **no measurable speedup** — `tldr structure` over the same tree took ~10 s cold and 11–13 s warm, many queries (`structure`, `search`, `semantic`) never route through the daemon, and it did not help `explain` either (the cost there is the graph computation, not a cold cache). The daemon is an index-reuse optimization whose payoff depends on repo size and query volume: it can pay off for repeated IPC-served queries, so **measure before assuming it helps** rather than starting it reflexively. It never hurts correctness — it just may not pay off.

---

## stats

**Purpose:** Show TLDR usage statistics.

```bash
tldr stats
```

Reads `~/.tldr/stats.jsonl` (written by the daemon) and aggregates it. JSON output reports:
- `total_invocations` — total daemon-tracked invocations
- `raw_tokens_total` / `tldr_tokens_total` / `estimated_tokens_saved` — token-savings accounting
- `savings_percent` — estimated percent saved

With no usage recorded (no stats file or no entries) it returns an empty-state payload: `"No usage recorded yet"` plus `next_steps` (start the daemon with `tldr daemon start`, run commands while it is up, re-run `tldr stats`) and `requires`. Usage tracking requires the daemon — stats are only recorded for daemon-tracked invocations.
