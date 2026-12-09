# G1 step 0: throttle prototype (supervisor duty-cycles child), macOS arm64

Verdict: shape WORKS. No "suspended"; 49.6% per thread; +4.3 ms p50 / +5.3 ms p95 spawn; kill -9 safe ONLY with child in own process group (default in final build).
Code: scripts_dev/governor-proto/ (src/main.rs, m1b/m2/m3/m4.sh). Raw: reports_dev/governor/. Release build, `cargo build --release --offline`, libc 0.2.191 only. proto=`target/release/proto`.
Build: sup spawns child with stdout piped + `process_group(0)` + stdin null (env `PROTO_NOPGRP=1` disables, for contrast). Loop: SIGCONT, sleep duty*period, SIGSTOP, sleep rest (poll child exit/SIGINT every <=2 ms). SIGINT handler -> SIGCONT+SIGINT child, wait, exit 130. Stdout printed only on child exit 0.

## 1 Duty (final build)
`/usr/bin/time -l proto sup 0.5 20 -- proto burn 10 4`: 10.00 real, 19.71 user, 0.12 sys => 19.83/10.00 = 198% = 49.6% per thread (4 thr). cycles=492. ps %cpu every 200 ms (decaying avg, supporting only): 160-202, alternating R/T states. Prefix build: 10.01 real, 19.73 user, 0.11 sys. PASS (<=55%).

## 2 Interactive zsh (script -q log zsh -i -c ...)
- supervisor: `proto sup 0.5 20 -- proto burn 3 1; echo RC=$?` -> "suspended" count 0, RC=0, iters printed. PASS (both builds).
- BAD (burn in fg, external kill -STOP/-CONT every 10 ms): log has `zsh: suspended (signal)   burn 3 1`, RC=145. count 1. Confirms the problem.

## 3 Ctrl-C (script session, duty .5/20)
`kill -INT <sup pid>` only; child was state T. Child gone 4.1 ms later (final), 3.7 ms (prefix). sup exited, no proto left in ps snapshot. PASS.
## 3b Group INT (script, duty .1/200, child in T)
`kill -INT -<pgid>`: child dead 3.8 ms later (final build; 3.2 ms prefix build), no stopped process left (ps -eo snapshot). PASS.
Final build caveat: child is in its OWN pgrp, so a group INT/tty Ctrl-C reaches only sup, which forwards it. Works (above); but a Ctrl-C does not hit the child directly, and any child that reads the tty gets SIGTTIN (stdin is null here; stderr inherited, tty write ok unless TOSTOP).

## 4 kill -9 supervisor, duty .5/20, random phase
- PREFIX build (child shares sup pgrp, plain non-tty shell): 7/10 children LINGER stopped, state TN, ppid 1, forever (3 that were running exited via getppid()==1 in 12-42 ms).
- FINAL build (own pgrp): 10/10 gone, 2.7-3.7 ms when stopped, 21.8-51.1 ms when running (burn getppid poll 50 ms). PASS (<=100 ms).
## 4b kill -9 during STOP phase (duty .1/200, child confirmed T)
- no own pgrp, plain shell (sup pgrp shared with parent shell): 5/5 LINGER, T, ppid 1, no timeout (killed manually). FAIL. getppid() watch useless: SIGSTOP stops all threads.
- no own pgrp, under script (tty session; sup+child form their own pgrp): 3/3 died in 3.2-3.4 ms (orphaned-pgrp rule: SIGHUP+SIGCONT).
- own pgrp, plain: 5/5 died 2.9-3.3 ms. Own pgrp, under script: 3/3 died 3.3-6.8 ms. PASS.
- Mechanism: when sup dies the child pgrp becomes orphaned with a stopped member -> kernel sends SIGHUP+SIGCONT. Needs the child ALONE in its pgrp, otherwise a live shell in the same pgrp keeps it non-orphaned (the plain-shell/agent-Bash case, the dangerous one). SIGTERM/exit handlers and in-child watch threads cannot help (SIGKILL; SIGSTOP freezes all threads). Alternative not tried: separate never-stopped reaper process.
- Interactive-zsh and 3/3b/4/4b were rerun on the final build (m2 suspended=0 good/1 bad; m3 4.1/3.8 ms; m4 above; m1 above).
- Not covered: Linux (PR_SET_PDEATHSIG), SIGHUP default on child assumed (compute child must not ignore SIGHUP), nohup parent.

## 5 Spawn cost (hyperfine -N -w 3 -r 50, no shell, final build; p50/p95 from sorted wall times)
| cmd | p50 | p95 | max |
|---|---|---|---|
| proto burn 0 1 | 3.32 ms | 3.86 | 4.00 |
| proto sup 0.5 20 -- proto burn 0 1 | 7.60 | 9.13 | 11.34 |
| tldr --version | 5.28 | 5.98 | 6.45 |
Added by supervisor: +4.28 ms p50, +5.27 ms p95 (<=20 ms). Includes up to 2 ms poll latency, second fork/exec, pipe+reader thread. tldr --version is only a floor; real `tldr body` child work not measured. Not run with a shell wrapper (-N used for precision).

## 5b Spawn cost with real tldr child (reviewer follow-up; hyperfine -N, sup duty .5/20, child `tldr --version`)
- 50 runs: sup+tldr p50 8.62 / p95 27.94 / max 35.64 ms vs tldr alone p50 5.40 / p95 6.82 ms. Noisy host (other processes).
- 200 runs rerun: sup+tldr p50 8.36 / p95 12.94 / p99 23.22 ms vs tldr alone p50 5.36 / p95 8.32 / p99 17.85 ms. Added: +3.0 ms p50, +4.6 ms p95 (difference of independent percentiles, approximate).
- Sections 5/5b gate = SPAWN overhead only. A short job needing X ms CPU at duty 0.5 takes about 2X wall (duty-cycle inflation) plus up to 2 ms exit-poll; e.g. 15 ms CPU ~ 30 ms wall. NOT measured; light-lane short jobs (tldr body) must bypass the duty cycle or run in-process (owner decision per G1 step 0). Large-stdout back-pressure and "no partial output on failure" not exercised.
- Deviation: `-N` (no shell) used instead of the given shell form.

## Caveats (reviewer follow-up)
- Mixed builds: 1, 2, 3, 3b, 4, 4b, and 5 were all rerun on the FINAL build (own pgrp default); only the first-build numbers are labelled prefix.
- Ctrl-C was simulated with `kill -INT <sup>` and `kill -INT -<pgid>` under `script`, not a real ^C typed in a pty under `zsh -i`. With own pgrp a tty ^C reaches only sup, which forwards; SIGTTOU/SIGTTIN on child tty writes untested (stdin null, stdout piped, stderr inherited).
- kill -9 fix rests on small samples (10 random, 5+3+3 stop-phase). Requirement: the real compute child must leave SIGHUP at default (not ignore it). Slowest random-phase death 51.1 ms (50 ms getppid poll), limit 100 ms.
- Raw log reports_dev/governor/proto-m4-final-build.txt section headers still say PROTO_PGRP=1; on the final build the trial arg means own-pgrp default, contrast trials (B, D) ran with PROTO_NOPGRP=1.

## Overall
No "suspended": YES. <=55%/thread: YES (49.6%). Spawn p95 added <=20 ms: YES for spawn only (+4.6 ms p95 with real tldr child, 200 runs; noisy 50-run gave +21 ms difference); throttled short-job wall time unmeasured (about 2x CPU time at duty 0.5). Contract met only if child is in its own pgrp; otherwise kill -9 of sup leaves stopped orphans. Cleanup: no proto processes remain (reports_dev/governor/proto-ps-final.txt). No tracked file touched, no commit.
