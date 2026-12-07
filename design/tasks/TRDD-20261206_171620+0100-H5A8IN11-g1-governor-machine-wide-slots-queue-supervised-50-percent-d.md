---
trdd-id: H5A8IN11
title: G1 governor - machine-wide slots, queue, supervised 50 percent duty cycle
column: todo
status: tasked
created: 2026-12-06T17:16:20+0100
updated: 2026-12-08T00:58:38+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T17:16:20+0100
parent-trdd: 20BE6NQT
implementation-commits: [bf439042, 1675ca0b]
---

# G1 governor - machine-wide slots, queue, supervised 50 percent duty cycle

## Approval log

- 2026-12-06T17:16:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance conditions

- [ ] kill -9 of the supervisor while its child is SIGSTOPped leaves no stopped orphan process holding memory or slots; Ctrl-C still kills the job on the same build (G1 step 0 tests 3, 3b, 4b).
- [ ] Real-time adaptive admission per design/specs/20BE6NQT-self-regulation-plan.md section 'G1 revision 2026-12-07': an external busy loop on k cores lowers the admitted slot count in tldr governor status, the count changes at most once per second under steady load, and one externally pegged core at T = 7 causes no duty back-off; per-thread (user+sys)/(wall x threads) of a governed job <= 0.55 from getrusage or /usr/bin/time -l.

## Step 0 status

Prototype paused at owner order. Review of its results: spawn gate NOT settled (tldr child added p95: +21 ms in 50 runs, +4.6 ms in 200 runs); throttled tldr body and a typed Ctrl-C were not measured; own-process-group fix for kill -9 worked in small samples and needs the child to keep SIGHUP at its default.
- 2026-12-07 phase 1 landed in bf439042: crates/tldr-governor (load sampler, admission formulas, flock slots, duty-cycle supervisor), not wired into any binary; 57 tests, clippy and fmt clean on macOS; all 9 unsafe blocks read by the main agent. Phase 2 open points: (1) a maximum baseline age for load.snap, set by the main agent in the spec, so a stale sample cannot average load over hours; (2) a slot released while a forked child still holds its descriptor looks held until exec; (3) install_sigint_handler is process-wide, so the daemon and MCP server need a different hook; (4) Linux clippy and tests (compile-checked only); (5) the manifest lacks tldr-core's [package.metadata.dist] dist = false, decide before release.
- 2026-12-07 phase 2 decisions by the main agent: (1) a tldr started inside a governed job (TLDR_GOVERNED_THREADS set) takes no slot and runs in-process in its parent's process group, so the parent's duty cycle covers it; this fixes bugbot's nested tldr, which could never be admitted on a 1-slot heavy lane. (2) The front prints the child's stdout on any exit the child chose (diagnostics exits 60, bugbot check 1-3 with a report), never when the governor ends the job (75, 76, signal). This replaces 'stdout only on exit 0' in the spec. (3) Test (d) bounds CPU share from above only, because real machine load forces duty back-off. Open: the light-lane 20 ms contract was met in one of two hyperfine runs at load average 13-35; re-measure on an idle machine.
- 2026-12-07 correction to decision (1) above, which is superseded: an inherited or hand-set env var must not open a bypass. A nested tldr or a __job call skips the slot only when getpgrp() equals the governed pgid passed by the supervisor AND a slot file currently held (flock) records that pgid; anything else queues normally, so __job run by hand and detached descendants are governed. The duty-cycle coverage of a nested tldr is PENDING: the phase-2 report says the supervisor signals only the child pid; the worker must switch it to the process group before this holds.
- 2026-12-07 grant proof, final form sent to the worker: inside a grant = flock on the inherited slot fd succeeds AND getpgrp() equals the pgid the supervisor wrote into that slot record before releasing the child (pipe barrier). A hand-opened free slot fails the pgid check and runs supervised. Supersedes the env-only and fd-only rules above.
- 2026-12-07 decisions sent to the worker, superseding '200 ms grace then release': the grant check reads the pgid from the slot record through the inherited fd and calls flock only on a match; it never calls LOCK_UN on an inherited descriptor. When the direct child has exited, the supervisor waits 200 ms, sends SIGTERM to the job's process group, SIGKILL after 1 s, and only then releases the slot. Checked: start_daemon_background (daemon.rs:2348, used by daemon start and warm) runs setsid and closes inherited fds, so the group cleanup cannot kill an auto-started daemon. The pipe barrier before the child starts is an instruction, not yet confirmed in the diff.
- 2026-12-07 checked by the main agent in the working tree: the barrier exists. gate.rs run() writes the job's pgid into every slot record (set_pgid in on_spawn) before it writes the barrier byte, and the job blocks in wait_for_supervisor() at the top of main() until then. Known gap until phase 3: a descendant that calls setsid leaves the job group, so it escapes both the duty cycle and the job-end cleanup and holds no slot. The auto-started daemon (start_daemon_background, daemon.rs:2348, from daemon start and warm) is such a descendant. Spawn sites in tldr-cli/src (search of .spawn()): start_daemon_background (setsid), run_tldr_raw (nested tldr, waited), bugbot run_tool (waited), plus test-only sites in daemon_registry, daemon_active and kill_guard. EPERM correction sent: EPERM counts as gone only when try_wait shows the direct child exited.
- 2026-12-07 ungoverned paths after phase 2 (to close in phase 3): (1) requests a governed CLI routes to the daemon run inside the daemon process, outside the job group; (2) the tldr-mcp binary; (3) the tldr-daemon binary; (4) setsid descendants such as the auto-started daemon; (5) library callers of tldr-core; (6) a nested tldr started from a spawn site that does not call pass_inherited_grant queues behind its own parent (only tldr_differential.rs is adapted). Open review points for the final phase-2 diff: barrier fd must be checked as a pipe (fstat S_IFIFO) before reading; group_alive must treat EPERM as gone only after the direct child is reaped; confirm set_cloexec on the inherited slot fd in the job before any non-tldr spawn; the setsid-escape test depends on a sleep 0.5 and needs a marker file; the 1.5 s slot-free leak assertion; process-start search must cover .output() and .status() in tldr-cli and tldr-core.
- 2026-12-07 main-agent decisions in the phase-2 review: (4) TLDR_MAX_WORKERS can only LOWER the ceiling, never raise it above floor(ncpu/2): that ceiling is the 50% goal and there is no off switch. (5) Output fidelity rests on the supervisor unit test run_returns_stdout_publishes_state_and_reports_cpu (exact bytes); the CLI test compares governed runs with each other only, since no ungoverned path exists. (6) Known, harmless: pass_inherited_grant dups whatever fd TLDR_GOVERNOR_SLOT_FD names without checking in_grant; the nested child rejects a non-slot fd, but the fd leaks into that child. Gate it on fd_is_slot_file in a later change.

## Phase 2 decisions

- 2026-12-08 phase 2 committed as 1675ca0b. Decisions (4)-(6) of 2026-12-07 sit under Step 0 status. Limits found in review: governor_cli_v1 assumes at least 4 cores (hold_every_slot expects 2 slots, test (b) 2 heavy slots); program_that_left_the_group_survives_and_does_not_hold_the_slot needs perl, ps and tr and is the only guard of close-on-exec in adopt_grant (red with set_cloexec removed); the clean-copy red build shared the project target dir, so rebuild before using target/debug/tldr. Next: phase 3 (daemon, MCP, tldr-daemon), light-lane 20 ms re-measure with the release profile.

## Phase 3 decisions

- 2026-12-08 main-agent decisions (after advisor): adopt shape (i) of design/specs/H5A8IN11-phase3-proposal.md (research worker, anchors marked V/I; E18 lists unverified anchors). Order: (R) router rule first: a process inside a grant must never make the daemon compute; it routes only to a daemon that declares cache-only support (capability probe), sends cache_only, and treats a miss as fall back to its own grant; a daemon that does not declare support (old binary, E14) is not routed to at all. (3a) shared infra: unique waiter files, run_cancellable without the SIGINT handler, per-child CPU, job.rs prologue; plus the slot-fd/barrier leak between concurrent runs in one process (inheritable dup made before spawn can leak into another thread's child; keep it close-on-exec in the parent, clear it only in the intended child), with a test of two overlapping runs. (3b) daemon: decide between JobSpec-per-arm and a never-computing daemon (miss + Put, warm as a governed front job) only after the E17 spawn-cost measurement. (3c) tldr-mcp per-miss job. (3d) tldr-daemon binary: retire or govern is an OWNER decision (E1, shipped artifact); blocked on the owner. Reinstall of the PATH binary is gated on: kill-the-front tests (SIGTERM/SIGKILL mid-job: job gone, slot free; nested in-grant tldr and linters in the group), the light-lane T-count starvation check plus a mixed soak on the real governor dir during a cargo build (exit-75 rate and latencies reported to the owner), and S1 or no extra slots per heavy job. Defaults taken for E2-E8: semantic via daemon refused until E1-model server; C-3 cache-only now, put-back after measurement; separate compute response timeout; all server jobs Heavy until measured; MCP serial loop kept, documented; serving cost documented; TLDR_SERVER_MAX_INFLIGHT default 2 x ceiling.
