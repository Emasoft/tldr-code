# The tldr governor

Every `tldr` command except `--help`, `--version`, `daemon` and `governor status` goes through a
machine-wide queue and a 50% duty cycle, so several agents or sessions running `tldr` at once
cannot pin the machine (TRDD-H5A8IN11, spec 20BE6NQT, section G1). Every `tldr-mcp` tool call
that misses its cache does too ([tldr-mcp](#tldr-mcp)). Unix only: on Windows `tldr` runs
ungoverned. There is no switch to turn it off.

## Contract

- Each tldr compute thread runs at most 50% of every 20 ms period.
- Heavy work starts only while external load plus tldr load stays at or below half the
  machine with half a core of margin.
- Light work starts on its reserved slots and refreshes the load reading.
- tldr cannot hold a core under 50% against another program. macOS has no core pinning, so two
  tldr threads may briefly share a core.

## How a command runs

1. The `tldr` process you start is the front process. It parses the arguments itself (help,
   version and usage errors never wait for a slot).
2. It takes a slot through the queue: a flock on `turnstile.lock` (heavy lane) or
   `light-turnstile.lock` (light lane), then a flock on a `slot-N.lock` file. The kernel drops a
   slot when its holder dies, so nothing goes stale.
3. It re-executes itself as a child running the same arguments, in its own process group. The
   child waits on a pipe until the front has written the child process group id into the slot
   file. The front then stops and resumes the whole process group (SIGSTOP and SIGCONT) with a
   20 ms period and a duty of 0.5. The front itself is never stopped. The child sizes rayon to
   the threads the grant allows.
4. It buffers the child stdout, forwards stderr and exits with the child exit code. The output
   is printed whenever the child exited on its own, with any exit code (`diagnostics` and
   `bugbot check` report and then exit non-zero). It is never printed when the governor ends the
   job: exit 75 (queue timeout), exit 76 (memory budget exceeded, only for a job that holds RAM tokens) or a job killed by a signal.
5. When the child has exited, the front gives the stdout pipe 200 ms to drain. Anything still
   alive in the job process group then gets SIGTERM, and SIGKILL after 1 s. Only then is the slot
   released, so nothing keeps running unthrottled with no slot counted. A program that left the
   group (a new session) is outside the grant: it does not hold the slot either, because the slot
   descriptor is close-on-exec in the job, and it is not signalled. It runs unthrottled and is
   not counted.

If the front itself is killed (SIGKILL, or SIGTERM: the front has no SIGTERM handler, so both take the same path), the job notices within 250 ms that its supervisor is gone and kills its whole process group with SIGKILL, nested `tldr` calls and linters included. The supervisor passes its own pid in `TLDR_GOVERNOR_SUPERVISOR_PID`, so a front that died before the job started its watchdog is noticed at the first check; a missing or unparsable value falls back to the parent seen at start. A group that was stopped at that moment is ended by the kernel (SIGHUP and SIGCONT to an orphaned stopped group). Either way the slot is free once the group is gone. Open point (TRDD-YRBG3NZJ): a stopped-group member that ignores SIGHUP survives.

### Nested `tldr` calls

A nested front that queued for a slot its own parent holds could wait forever, so a `tldr` that
a governed job starts can run INSIDE the parent grant instead of taking a slot. This holds only
where the spawn site hands the grant down on purpose (today `bugbot`, through
`gate::pass_inherited_grant`); the slot descriptor is close-on-exec in the job, so a `tldr`
started any other way (a script, a hook, a shell) does not inherit it and queues like any
caller. A process is INSIDE the grant only if all of these hold:

1. the descriptor named by `TLDR_GOVERNOR_SLOT_FD` is open in the process and is one of the slot
   files (same device and inode);
2. the process group recorded in that slot file equals the process group of the process;
3. a non-blocking flock on that descriptor succeeds (the lock is only taken after check 2 and is
   never released there).

When a check fails the descriptor is ignored and the command goes through the queue like any
caller, so a hand-set variable, a hand-opened slot file (held or free), or a descendant in another
process group is governed. A nested `tldr` that is inside the grant runs in-process on a 1-thread
rayon pool.

`daemon` subcommands and `governor status` run in-process, without a slot (the daemon itself is
governed in a later phase).

## Lanes and admission

- Light lane: 2 reserved slots (at most `ceiling - 1`), own turnstile, no load check, fixed
  duty 0.5. `body` is light, and so are `structure`, `extract`, `imports` and `search` when the
  path is one regular file of at most 2 MiB.
- Heavy lane: every other command. A heavy job takes one slot, plus more while the rules keep
  admitting, up to `TLDR_MAX_THREADS_PER_JOB`. It is admitted while
  `E + 0.5*(T+1) <= 0.5*ncpu - 0.5` and at least one core is under 45% busy over the last
  second. With no heavy job held (nothing at all, or only light jobs), one heavy job is always
  admitted after the two ceilings, whatever the load; with nothing held it does not wait for a load
  sample: it takes the slot at once and leaves a fresh sample for the next caller (otherwise an
  isolated command would sleep 252 ms to take a second sample). Extra threads of that grant
  use the stored load baseline when there is one; with none they are decided from the kernel
  1-minute load average (`E = max(0, loadavg1 - R)`, aggregate rule only, no per-core check).
  With a slot held, admission still takes a synchronous sample when no stored one is
  250 ms-5 s old.
- Hard ceiling on threads, light slots included: `floor(ncpu/2)` (never below 1).
  `TLDR_MAX_WORKERS` can only lower it, never raise it above `floor(ncpu/2)`.
- `E` is the external load in cores (all busy cores minus tldr own rate `R`), `T` the threads
  held by tldr jobs. Load comes from per-core CPU ticks (`host_processor_info` on macOS,
  `/proc/stat` on Linux) kept in `load.snap`; a stored sample older than 5 s counts as missing.
- Back-off: every 500 ms a heavy job re-measures. When `E + R > 0.5*ncpu` its duty is multiplied
  by 0.8 (floor 0.1); when `E + R <= 0.5*ncpu - 1` it gains 0.05 (cap 0.5).

## Queue timeout and exit 75

A job waits at most `TLDR_QUEUE_TIMEOUT` seconds (default 90, so it fits inside an agent 2-minute
timeout). On timeout it prints `tldr: busy — N jobs queued, retry` on stderr, prints nothing on
stdout and exits with code **75**. Retry later. If the governor state directory cannot be used,
the command exits 1: a job never runs unthrottled.

## `tldr governor status`

Prints JSON: `ncpu`, `ceiling`, `light_slots`, `heavy_slots`, `slots_held` (slot, lane, pid,
`cpu_rate_cores`, `duty`), `threads_held`, `queued`, `tldr_load_cores` (R), `busy_cores`,
`external_load_cores` (E), `free_cores`, `ram_cap_bytes`, `ram_tokens`, `ram_enforced`,
`governor_dir`. `busy_cores`, `external_load_cores` and `free_cores` are `null` while no load
baseline exists. `ram_cap_bytes` is `TLDR_RAM_CAP` or 15 percent of physical RAM (`null` when
neither is known), `ram_tokens` is that cap in 256 MB tokens, and `ram_enforced` is `false`: no
tldr command reserves RAM tokens yet, so no job is queued or stopped by the cap. The mechanism
exists in the library (TRDD-AP4YKG3G, per its unit tests): a job that holds tokens is queued
until they are free, its memory footprint is sampled every 100 ms, and when it stays above its
reservation for 5 s (provisional grace) the governor kills its process group, prints
`tldr: memory budget exceeded (used X, reserved Y, cap Z)` and exits 76 without printing the
job output.

## Environment variables

| Variable | Default | Meaning |
|---|---|---|
| `TLDR_GOVERNOR_DIR` | `<cache dir>/tldr/governor` | state directory (slots, turnstiles, `load.snap`) |
| `TLDR_MAX_WORKERS` | `floor(ncpu/2)` | lowers the hard ceiling (it cannot raise it above `floor(ncpu/2)`) |
| `TLDR_MAX_THREADS_PER_JOB` | 4 | most threads one heavy job takes |
| `TLDR_QUEUE_TIMEOUT` | 90 | seconds to wait for a slot before exit 75 |
| `TLDR_RAM_CAP` | 15 percent of physical RAM | RAM cap for all tldr processes (`64M`, `2G`, bytes); shown by `governor status`. A job is only held to it when its caller reserves RAM tokens, which no tldr command does yet |
| `TLDR_GOVERNOR_TRACE` | unset | file that receives one `start` and one `end` line per job (pid, lane, threads, cycles, wall, user and sys CPU, duty); used by the tests |

## Exit codes

The exit code of the command, except: 75 queue timeout, 1 governor failure, 128+N when the
command was killed by signal N (no stdout is printed then).

## Daemon routing from inside a grant

A governed command that finds a running per-project daemon (`tldr daemon start`) only reads it.
Inside a grant the router first asks the daemon for its `status` (once per process) and routes only
if the reply says `"cache_only": true`; an older daemon ignores unknown request fields and would
compute on its own runtime outside every slot, so it is not used from a grant and the command
computes in its own grant (the fallback is logged as `daemon does not declare cache-only support`). To a daemon that
declares the capability the router sends `"cache_only": true`: a heavy command is answered from
the daemon cache, or with status `miss` without any computation or cache insert, and the command
then computes in its own grant. A miss is logged in the daemon log as a `fallback` line
`daemon cache miss`. The daemon that `tldr daemon start` runs never computes at all (3b stage 1):
it behaves as if every request carried the flag, so a client that holds no slot (`daemon query`,
raw clients) also gets the cache or a `miss`, never a computation, and `semantic` is refused with
an error. `tldr warm` computes the warm in its own grant (one heavy job) and hands the entries to
the daemon with `put_entries` (3b stage 2), which the daemon accepts only while its identity, build,
cache schema and revision match the `cache_guard` it reported. Restart a daemon started before an upgrade:
it keeps running its old code (a daemon older than 3b computes, and is not routed to from a grant),
and `tldr warm` refuses any daemon whose status has no `cache_guard`.

## tldr-mcp

`tldr-mcp` never computes a tool itself (3c). A `tools/call` that misses the 15 s L1 cache takes a
heavy slot through the same queue, then runs the tool in a child of the server,
`tldr-mcp __job <spec file>`, under the same supervisor and duty cycle as a CLI job; the server
parses the result the child prints and caches it as before. The child runs the same in-process
call the server ran before, so the answer does not change (tested byte for byte for
`tldr_structure` only). A cache hit, an unknown tool name, `initialize` and `tools/list` take no slot.

- Queue timeout: the call answers a tool error (`isError: true`) with the text
  `tldr: busy — N jobs queued, retry` instead of computing; the error is not cached, so a retry
  queues again. The server loop is serial: while a call waits for a slot (up to
  `TLDR_QUEUE_TIMEOUT`, default 90 s), later frames of the same session wait too.
- Any other governor failure (state directory unusable, a job that failed or printed no result)
  is a tool error too, by design: the call is never computed in the server instead (only the
  queue timeout is covered by a test).
- The job entry refuses to run without a grant: run by hand, `tldr-mcp __job ...` exits non-zero,
  prints nothing on stdout and prints `tldr: server job entry needs a grant` on stderr. It has no
  front to queue through, unlike a hand-run `tldr __job`.
- The server reads `TLDR_GOVERNOR_DIR`, `TLDR_MAX_WORKERS`, `TLDR_MAX_THREADS_PER_JOB` and
  `TLDR_QUEUE_TIMEOUT` once, at start, and writes `TLDR_GOVERNOR_TRACE` lines like the CLI front.
- The job runs the same orphan watchdog as a CLI job (a 250 ms poll of its parent; it ends its
  process group when the supervisor is gone). Tested for the CLI front (`governor_kill_v1`), not
  yet for a killed `tldr-mcp`.
- A `tldr-mcp` process started before an upgrade keeps running its old, ungoverned code until its
  client session ends: restart MCP clients after upgrading.

## Not covered yet

Windows (the governor is unix only; there `tldr` and `tldr-mcp` run ungoverned), the daemon and
the `tldr-daemon` binary (later phases), RAM tokens reserved by tldr commands (the mechanism exists, no command uses it yet), and `QOS_CLASS_UTILITY` for the job child.
