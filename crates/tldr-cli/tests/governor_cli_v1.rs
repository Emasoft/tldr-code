//! governor-cli-v1 (TRDD-H5A8IN11 phase 2): every `tldr` invocation goes through the
//! machine-wide queue and the duty cycle. Each test has its own `TLDR_GOVERNOR_DIR`, so no test
//! sees the real machine state, and every `tldr` call has a timeout.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use tempfile::TempDir;
use tldr_governor::{admission, gate, slots};

fn tldr(gov: &Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    cmd.env("TLDR_GOVERNOR_DIR", gov)
        .env_remove("TLDR_MAX_WORKERS")
        .env_remove("TLDR_MAX_THREADS_PER_JOB")
        .env_remove("TLDR_QUEUE_TIMEOUT")
        .env_remove("TLDR_GOVERNOR_TRACE")
        .timeout(Duration::from_secs(120));
    cmd
}

/// `files` Python modules of `fns` functions each: enough work for `tldr structure`.
fn write_fixture(dir: &Path, files: usize, fns: usize) {
    fs::create_dir_all(dir).unwrap();
    for i in 0..files {
        let mut src = String::new();
        for j in 0..fns {
            src.push_str(&format!(
                "def f_{i}_{j}(a, b):\n    x = a + b\n    if x > {j}:\n        return helper_{j}(x)\n    return x\n\n"
            ));
        }
        fs::write(dir.join(format!("m{i}.py")), src).unwrap();
    }
}

/// One trace line as `key=value` pairs, plus its kind (`start` or `end`).
fn parse_trace(path: &Path) -> Vec<(String, Vec<(String, String)>)> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.split_whitespace();
            let kind = parts.next().unwrap().to_string();
            let pairs = parts
                .filter_map(|p| p.split_once("="))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            (kind, pairs)
        })
        .collect()
}

fn field(pairs: &[(String, String)], key: &str) -> String {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        // ubs:ignore - test helper: a missing trace key must fail the test.
        .unwrap_or_else(|| panic!("trace line has no {key}"))
}

// (a) Two governed runs give identical output, the output is valid JSON, and it equals the
// output of a hand-run `__job` of the same command. A hand-run `__job` queues and runs
// supervised like any caller, so this proves determinism and that the governor adds nothing
// to stdout, not a comparison against an ungoverned run.
#[test]
fn governed_stdout_is_deterministic_json_and_equals_a_hand_run_job() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 3, 5);
    let target = fx.path().to_str().unwrap();
    let governed = tldr(gov.path())
        .args(["structure", target, "-f", "json"])
        .output()
        .unwrap();
    let hand_run = tldr(gov.path())
        .args(["__job", "structure", target, "-f", "json"])
        .output()
        .unwrap();
    assert!(governed.status.success(), "governed run failed");
    assert!(hand_run.status.success(), "hand-run job failed");
    assert_eq!(governed.stdout, hand_run.stdout, "stdout differs");
    let again = tldr(gov.path())
        .args(["structure", target, "-f", "json"])
        .output()
        .unwrap();
    assert_eq!(governed.stdout, again.stdout, "two governed runs differ");
    let json: serde_json::Value = serde_json::from_slice(&governed.stdout).expect("valid JSON");
    assert!(json.is_object() || json.is_array());
    assert!(!governed.stdout.is_empty());
}

// A command that fails keeps its exit code and its stderr, and the light lane (body) gives
// the same stdout as a hand-run `__job` (a hand-run `__job` queues and runs supervised like
// any caller, so this compares two governed runs of the same command).
#[test]
fn exit_code_stderr_and_light_lane_match_a_hand_run_job() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 5);
    let file = fx.path().join("m0.py");
    let args = [
        "body",
        file.to_str().unwrap(),
        "--from",
        "1",
        "--to",
        "12",
        "-f",
        "text",
    ];
    let governed = tldr(gov.path()).args(args).output().unwrap();
    let hand_run = tldr(gov.path()).arg("__job").args(args).output().unwrap();
    assert!(governed.status.success());
    assert_eq!(governed.stdout, hand_run.stdout);
    assert!(!governed.stdout.is_empty());

    let missing = fx.path().join("nope.py");
    let bad_args = ["structure", missing.to_str().unwrap()];
    let governed = tldr(gov.path()).args(bad_args).output().unwrap();
    let hand_run = tldr(gov.path())
        .arg("__job")
        .args(bad_args)
        .output()
        .unwrap();
    assert!(!governed.status.success());
    assert_eq!(governed.status.code(), hand_run.status.code());
    assert_eq!(governed.stderr, hand_run.stderr);
}

// A command that reports by exit code keeps its stdout: `diagnostics` on a language with no
// installed tool prints its JSON and then exits 60 (brief decision 1 said stdout only on
// exit 0; that would have dropped this report, and `bugbot check` prints its report before
// exiting 1, 2 or 3). The reference run is a hand-run `__job`, which queues and is supervised
// like any caller, so the two runs have the same exit code and stdout.
#[test]
fn non_zero_exit_keeps_the_report_on_stdout() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    let file = fx.path().join("a.lua");
    fs::write(&file, "local function f(a) return a end\n").unwrap();
    let args = [
        "diagnostics",
        file.to_str().unwrap(),
        "-l",
        "lua",
        "-f",
        "json",
    ];
    let governed = tldr(gov.path()).args(args).output().unwrap();
    let hand_run = tldr(gov.path()).arg("__job").args(args).output().unwrap();
    assert_eq!(governed.status.code(), hand_run.status.code());
    assert_eq!(governed.stdout, hand_run.stdout);
    assert!(!governed.stdout.is_empty(), "the report was dropped");
    serde_json::from_slice::<serde_json::Value>(&governed.stdout).expect("valid JSON");
}

// (b) With the ceiling at 4 workers (2 light, 2 heavy slots), six concurrent heavy jobs never overlap more than 2
// (trace order is chronological: `start` follows the slot grant, `end` precedes its release).
#[test]
fn concurrent_jobs_never_exceed_the_worker_ceiling() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 40, 20);
    let trace = gov.path().join("trace.log");
    let handles: Vec<_> = (0..6)
        .map(|_| {
            let gov = gov.path().to_path_buf();
            let target = fx.path().to_path_buf();
            let trace = trace.clone();
            std::thread::spawn(move || {
                tldr(&gov)
                    .env("TLDR_MAX_WORKERS", "4")
                    .env("TLDR_QUEUE_TIMEOUT", "100")
                    .env("TLDR_GOVERNOR_TRACE", &trace)
                    .args(["structure", target.to_str().unwrap(), "-f", "json"])
                    .output()
                    .unwrap()
            })
        })
        .collect();
    for h in handles {
        let out = h.join().unwrap();
        assert!(
            out.status.success(),
            "job failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let lines = parse_trace(&trace);
    let starts = lines.iter().filter(|(k, _)| k == "start").count();
    let ends = lines.iter().filter(|(k, _)| k == "end").count();
    assert_eq!((starts, ends), (6, 6), "trace: {lines:?}");
    let (mut running, mut peak) = (0i32, 0i32);
    for (kind, _) in &lines {
        running += if kind == "start" { 1 } else { -1 };
        peak = peak.max(running);
    }
    assert!(peak >= 1, "no job ran");
    // 4 workers = 2 light + 2 heavy slots, and only heavy jobs run here: the cap is 2.
    assert!(
        peak <= 2,
        "{peak} heavy jobs overlapped with TLDR_MAX_WORKERS=4"
    );
}

fn hold_every_slot(gov: &Path) -> Vec<slots::SlotGuard> {
    admission::set_max_workers(2);
    let ncpu = gate::logical_cpus();
    (0..admission::ceiling(ncpu))
        .map(|i| {
            slots::try_acquire_slot(gov, i)
                .unwrap()
                .expect("slot is free in a fresh dir")
        })
        .collect()
}

// (c) Every slot taken by another process: the job waits TLDR_QUEUE_TIMEOUT, then exits 75
// with the busy line on stderr and nothing on stdout.
#[test]
fn queue_timeout_exits_75_with_the_busy_message() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let held = hold_every_slot(gov.path());
    assert_eq!(held.len(), 2);
    let started = Instant::now();
    let out = tldr(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_QUEUE_TIMEOUT", "2")
        .args(["structure", fx.path().to_str().unwrap()])
        .output()
        .unwrap();
    let waited = started.elapsed();
    assert_eq!(out.status.code(), Some(75));
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        stderr.contains("tldr: busy — ") && stderr.contains(" jobs queued, retry"),
        "stderr: {stderr}"
    );
    assert!(out.stdout.is_empty(), "no partial output on exit 75");
    assert!(waited >= Duration::from_secs(2), "gave up after {waited:?}");
    assert!(waited < Duration::from_secs(60), "waited {waited:?}");
    drop(held);
}

// Help, version and `governor status` never wait for a slot.
#[test]
fn exempt_commands_run_while_every_slot_is_held() {
    let gov = TempDir::new().unwrap();
    let held = hold_every_slot(gov.path());
    for args in [
        vec!["--version"],
        vec!["--help"],
        vec!["governor", "status"],
    ] {
        let out = tldr(gov.path())
            .env("TLDR_MAX_WORKERS", "2")
            .env("TLDR_QUEUE_TIMEOUT", "2")
            .args(&args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: exit {:?}",
            out.status.code()
        );
    }
    drop(held);
}

// (d) The supervisor duty-cycles the job: (user + sys) / (wall * threads) from the reaped
// child getrusage stays at or under 0.55, with the grant forced to one thread so the bound
// is not trivially met by an idle pool. UPPER BOUND ONLY
// (main-agent decision recorded on TRDD-H5A8IN11, 2026-12-07): there is no lower bound,
// because real machine load makes the heavy back-off lower the duty below 0.5 and a lower
// bound would flake.
#[test]
fn child_cpu_share_stays_under_the_duty() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 80, 40);
    let trace = gov.path().join("trace.log");
    let out = tldr(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_MAX_THREADS_PER_JOB", "1")
        .env("TLDR_GOVERNOR_TRACE", &trace)
        .args(["structure", fx.path().to_str().unwrap(), "-f", "json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let lines = parse_trace(&trace);
    let (_, end) = lines.iter().find(|(k, _)| k == "end").expect("end line");
    let num = |k: &str| field(end, k).parse::<f64>().unwrap();
    let (wall, user, sys, threads) = (
        num("wall_ms"),
        num("user_ms"),
        num("sys_ms"),
        num("threads"),
    );
    assert_eq!(threads, 1.0);
    assert!(wall >= 400.0, "job too short to measure: {wall} ms");
    assert!(num("cycles") > 0.0, "the child was never stopped");
    let share = (user + sys) / (wall * threads);
    assert!(
        share <= 0.55,
        "cpu share {share:.3} (user {user} ms, sys {sys} ms, wall {wall} ms)"
    );
}

// A tldr started by a governed job takes no slot of its own. Its proof is the slot descriptor
// that the supervisor passes down (`TLDR_GOVERNOR_SLOT_FD`, a dup of the locked slot file), not
// an env flag. With `TLDR_MAX_WORKERS=2` the heavy
// lane has one slot, held by the parent, so a nested front that queued for a slot would wait for
// its own parent and end with exit 75 after the queue timeout. Here the nested run must finish
// in process, print what a hand-run `__job` prints, and be stopped and resumed with its parent
// (the supervisor signals the whole process group): the CPU time the shell reports for its
// children stays at or under 0.55 of the wall time.
#[test]
fn nested_tldr_runs_in_process_inside_the_parent_grant() {
    admission::set_max_workers(2);
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    let scripts = TempDir::new().unwrap();
    write_fixture(fx.path(), 60, 30);
    let script = scripts.path().join("nested.sh");
    let times_out = scripts.path().join("times.txt");
    fs::write(
        &script,
        "#!/bin/sh\n\"$TLDR_BIN\" structure \"$1\" -f json\ntimes > \"$2\"\n",
    )
    .unwrap();
    let cfg = gate::Config {
        dir: gov.path().to_path_buf(),
        ncpu: gate::logical_cpus(),
        max_threads_per_job: 1,
        queue_timeout: Duration::from_secs(20),
        ram_tokens_per_job: 0,
        ram_total_tokens: 0,
    };
    let grant = gate::acquire(&cfg, slots::Lane::Heavy).expect("the only heavy slot");
    assert_eq!(grant.threads(), 1);
    let mut cmd = std::process::Command::new("sh");
    cmd.arg(&script)
        .arg(fx.path())
        .arg(&times_out)
        .env("TLDR_BIN", assert_cmd::cargo::cargo_bin!("tldr"))
        .env("TLDR_GOVERNED_THREADS", "1")
        .env("TLDR_GOVERNOR_DIR", gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_QUEUE_TIMEOUT", "20");
    let started = Instant::now();
    let report = gate::run(&cfg, &grant, &mut cmd).expect("supervised run");
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "nested run took {:?}",
        started.elapsed()
    );
    assert_eq!(report.outcome.code, 0);
    assert!(!report.outcome.signaled);
    assert!(report.outcome.cycles > 0, "the job was never stopped");
    // The reference run is a hand-run governed command: release the grant first.
    drop(grant);
    let direct = tldr(gov.path())
        .args([
            "__job",
            "structure",
            fx.path().to_str().unwrap(),
            "-f",
            "json",
        ])
        .output()
        .unwrap();
    assert!(!direct.stdout.is_empty());
    assert_eq!(
        report.outcome.stdout, direct.stdout,
        "nested output differs"
    );
    // `times` prints "<shell user> <shell sys>" then "<children user> <children sys>".
    let text = fs::read_to_string(&times_out).expect("times output");
    let secs = |tok: &str| -> f64 {
        let (m, s) = tok.split_once("m").expect("XmY.YYYs");
        m.parse::<f64>().unwrap() * 60.0 + s.trim_end_matches("s").parse::<f64>().unwrap()
    };
    let children: Vec<f64> = text
        .lines()
        .nth(1)
        .unwrap()
        .split_whitespace()
        .map(secs)
        .collect();
    let share = (children[0] + children[1]) / report.outcome.wall.as_secs_f64();
    assert!(share <= 0.55, "nested cpu share {share:.3}: {text}");
}

fn fd_of_unrelated_file() -> (std::fs::File, i32) {
    use std::os::unix::io::AsRawFd;
    let other = tempfile::tempfile().unwrap();
    // SAFETY: dup takes a valid descriptor (owned by `other`, which outlives the call) and
    // returns a new descriptor without close-on-exec, which the child tldr inherits.
    let dup = unsafe { libc::dup(other.as_raw_fd()) };
    assert!(dup >= 3);
    (other, dup)
}

// A hand-set `TLDR_GOVERNOR_SLOT_FD` that names an unrelated open file is not a grant: the
// command queues like any caller, and with every slot held it ends with exit 75.
#[test]
fn hand_set_slot_fd_of_an_unrelated_file_still_queues() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let held = hold_every_slot(gov.path());
    let (_other, fd) = fd_of_unrelated_file();
    let out = tldr(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_QUEUE_TIMEOUT", "2")
        .env("TLDR_GOVERNOR_SLOT_FD", fd.to_string())
        .args(["structure", fx.path().to_str().unwrap()])
        .output()
        .unwrap();
    // SAFETY: closes the dup made above; nothing else uses it.
    unsafe { libc::close(fd) };
    assert_eq!(out.status.code(), Some(75));
    assert!(String::from_utf8_lossy(&out.stderr).contains("tldr: busy — "));
    drop(held);
}

// A `tldr __job` run by hand has no inherited slot descriptor: it queues too (exit 75 with
// every slot held), it is not a way around the governor.
#[test]
fn hand_run_job_form_still_queues() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let held = hold_every_slot(gov.path());
    let out = tldr(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_QUEUE_TIMEOUT", "2")
        .args(["__job", "structure", fx.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(75));
    assert!(String::from_utf8_lossy(&out.stderr).contains(" jobs queued, retry"));
    assert!(out.stdout.is_empty());
    drop(held);
}

// Dup of a hand-made READ-ONLY open of slot file `index` (a new open file description, not the
// holder one). The child tldr inherits the dup because dup clears close-on-exec.
fn hand_opened_slot_fd(gov: &Path, index: usize) -> (std::fs::File, i32) {
    use std::os::unix::io::AsRawFd;
    let file = std::fs::File::open(slots::slot_path(gov, index)).unwrap();
    // SAFETY: dup takes a valid descriptor owned by `file`, which outlives the call.
    let dup = unsafe { libc::dup(file.as_raw_fd()) };
    assert!(dup >= 3);
    (file, dup)
}

// A hand-opened read-only descriptor on a slot that a helper (another open file description)
// holds is not a grant: the recorded process group is not ours, the descriptor is ignored and
// the command queues (exit 75 with every slot held).
#[test]
fn hand_opened_fd_on_a_held_slot_still_queues() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let held = hold_every_slot(gov.path());
    let (_file, fd) = hand_opened_slot_fd(gov.path(), 1);
    let out = tldr(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_QUEUE_TIMEOUT", "2")
        .env("TLDR_GOVERNOR_SLOT_FD", fd.to_string())
        .args(["structure", fx.path().to_str().unwrap()])
        .output()
        .unwrap();
    // SAFETY: closes the dup made above; nothing else uses it.
    unsafe { libc::close(fd) };
    assert_eq!(out.status.code(), Some(75));
    drop(held);
}

// A hand-opened descriptor on a FREE slot plus a hand-set env var is not a grant either: the
// flock would succeed there, but the slot record names no process group of ours. The command
// still runs supervised; the trace written by the front proves that a supervisor ran.
#[test]
fn hand_opened_fd_on_a_free_slot_still_runs_supervised() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 2, 3);
    drop(
        slots::try_acquire_slot(gov.path(), 1)
            .unwrap()
            .expect("free slot"),
    );
    let (_file, fd) = hand_opened_slot_fd(gov.path(), 1);
    let trace = gov.path().join("trace.log");
    let out = tldr(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_GOVERNOR_TRACE", &trace)
        .env("TLDR_GOVERNOR_SLOT_FD", fd.to_string())
        .args(["structure", fx.path().to_str().unwrap(), "-f", "json"])
        .output()
        .unwrap();
    // SAFETY: closes the dup made above; nothing else uses it.
    unsafe { libc::close(fd) };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines = parse_trace(&trace);
    let kinds: Vec<&str> = lines.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(kinds, vec!["start", "end"], "no supervisor ran: {lines:?}");
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: kill with signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn kill_pid(pid: i32) {
    // SAFETY: ends a process that this test started (its pid was written by the fake git).
    unsafe { libc::kill(pid, libc::SIGKILL) };
}

/// A fake `git` that starts `sleep 30` in the background (stdio on /dev/null, same process
/// group as the job), writes the sleep pid to `$FAKE_PIDFILE` and fails. `tldr change-impact`
/// runs `git`, so the sleep is started by a real governed job.
fn fake_git_dir(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = root.join("fakebin");
    fs::create_dir_all(&bin).unwrap();
    let script =
        "#!/bin/sh\nsleep 30 </dev/null >/dev/null 2>&1 &\necho $! > \"$FAKE_PIDFILE\"\nexit 1\n";
    let git = bin.join("git");
    fs::write(&git, script).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

// A member of the job process group that outlives the direct child is ended (SIGTERM, then
// SIGKILL after 1 s) before the slot is released: when the front returns, the leftover sleep
// is gone (the real check below). Nothing keeps running unthrottled with no slot counted.
#[test]
fn leftover_group_member_is_ended_before_the_front_returns() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 2);
    let bin = fake_git_dir(fx.path());
    let pidfile = fx.path().join("sleep.pid");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let started = Instant::now();
    let _ = tldr(gov.path())
        .env("PATH", path)
        .env("FAKE_PIDFILE", &pidfile)
        .env("TLDR_MAX_WORKERS", "2")
        .args(["change-impact", fx.path().to_str().unwrap(), "-f", "json"])
        .output()
        .unwrap();
    let took = started.elapsed();
    let pid: i32 = fs::read_to_string(&pidfile)
        .expect("the fake git ran")
        .trim()
        .parse()
        .unwrap();
    let mut dead = !pid_alive(pid);
    for _ in 0..30 {
        if dead {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        dead = !pid_alive(pid);
    }
    if !dead {
        kill_pid(pid);
    }
    assert!(dead, "the leftover sleep was still running");
    assert!(took < Duration::from_secs(20), "front took {took:?}");
}

/// A fake `git` that starts `sleep 30` in a NEW SESSION (so outside the job process group),
/// stdio on /dev/null, writes its pid to `$FAKE_PIDFILE` (atomically) and fails.
fn fake_git_setsid_dir(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = root.join("fakebin-setsid");
    fs::create_dir_all(&bin).unwrap();
    // The script waits until the sleep has left the job process group (its pgid is its own
    // pid after setsid) before it exits: otherwise the front can end the group while perl is
    // still starting, and the test would not see a program that left the group.
    let script = "#!/bin/sh\nperl -MPOSIX -e 'POSIX::setsid(); exec @ARGV' sleep 30 </dev/null >/dev/null 2>&1 &\npid=$!\ni=0\nwhile [ $i -lt 100 ] && [ \"$(ps -o pgid= -p $pid | tr -d ' ')\" != \"$pid\" ]; do sleep 0.05; i=$((i+1)); done\necho $pid > \"$FAKE_PIDFILE.tmp\" && mv \"$FAKE_PIDFILE.tmp\" \"$FAKE_PIDFILE\"\nexit 1\n";
    let git = bin.join("git");
    fs::write(&git, script).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

// A program that left the job process group (a new session) is outside the grant: it is not
// signalled, and it must not keep the slot locked. The slot descriptor is close-on-exec in the
// job (`gate::adopt_grant`), so the program never inherits it; when the front returns every
// slot is free although the program is still running.
#[test]
fn program_that_left_the_group_survives_and_does_not_hold_the_slot() {
    admission::set_max_workers(2);
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 2);
    let bin = fake_git_setsid_dir(fx.path());
    let pidfile = fx.path().join("sleep.pid");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let _ = tldr(gov.path())
        .env("PATH", path)
        .env("FAKE_PIDFILE", &pidfile)
        .env("TLDR_MAX_WORKERS", "2")
        .args(["change-impact", fx.path().to_str().unwrap(), "-f", "json"])
        .output()
        .unwrap();
    let pid: i32 = fs::read_to_string(&pidfile)
        .expect("the fake git ran")
        .trim()
        .parse()
        .unwrap();
    let alive = pid_alive(pid);
    let ncpu = gate::logical_cpus();
    let held = slots::read_totals(gov.path(), ncpu).unwrap().held.total;
    let free: Vec<_> = (0..admission::ceiling(ncpu))
        .map(|i| slots::try_acquire_slot(gov.path(), i).unwrap().is_some())
        .collect();
    // The sleep is this test's own (its pid was written by the fake git): end it.
    kill_pid(pid);
    assert!(alive, "the program in another session was signalled");
    assert_eq!(held, 0, "a slot was still held after the front returned");
    assert!(
        free.iter().all(|f| *f),
        "a slot could not be taken: {free:?}"
    );
}

// A descendant that holds the slot descriptor but sits in ANOTHER process group (new session)
// fails the grant rule: it queues like any caller, and checking the rule must not release the
// parent slot (the lock is never unlocked on an inherited descriptor).
#[test]
fn descendant_in_another_process_group_queues_and_leaves_the_slot_held() {
    admission::set_max_workers(2);
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    let scripts = TempDir::new().unwrap();
    write_fixture(fx.path(), 2, 3);
    let script = scripts.path().join("nested.sh");
    let rc_file = scripts.path().join("rc.txt");
    fs::write(
        &script,
        "#!/bin/sh\nperl -MPOSIX -e \"POSIX::setsid(); exec @ARGV\" \"$TLDR_BIN\" structure \"$1\" -f json >/dev/null 2>&1\necho $? > \"$2.tmp\" && mv \"$2.tmp\" \"$2\"\nsleep 4\n",
    )
    .unwrap();
    let cfg = gate::Config {
        dir: gov.path().to_path_buf(),
        ncpu: gate::logical_cpus(),
        max_threads_per_job: 1,
        queue_timeout: Duration::from_secs(20),
        ram_tokens_per_job: 0,
        ram_total_tokens: 0,
    };
    let heavy = slots::slot_range(cfg.ncpu, slots::Lane::Heavy).start;
    let job = {
        let (cfg, gov, fx, script, rc_file) = (
            cfg.clone(),
            gov.path().to_path_buf(),
            fx.path().to_path_buf(),
            script.clone(),
            rc_file.clone(),
        );
        std::thread::spawn(move || {
            let grant = gate::acquire(&cfg, slots::Lane::Heavy).expect("heavy slot");
            let mut cmd = std::process::Command::new("sh");
            cmd.arg(&script)
                .arg(&fx)
                .arg(&rc_file)
                .env("TLDR_BIN", assert_cmd::cargo::cargo_bin!("tldr"))
                .env("TLDR_GOVERNOR_DIR", &gov)
                .env("TLDR_MAX_WORKERS", "2")
                .env("TLDR_QUEUE_TIMEOUT", "2");
            gate::run(&cfg, &grant, &mut cmd).expect("supervised run")
        })
    };
    let started = Instant::now();
    while !rc_file.exists() && started.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let rc = fs::read_to_string(&rc_file).expect("descendant finished");
    assert_eq!(rc.trim(), "75", "the descendant must have queued, got {rc}");
    // The job is still running (sleep 4) and its slot must still be held.
    assert!(
        slots::try_acquire_slot(gov.path(), heavy)
            .unwrap()
            .is_none(),
        "the check released the parent slot"
    );
    let report = job.join().unwrap();
    assert_eq!(report.outcome.code, 0);
}

// (e) `governor status` prints valid JSON with the machine facts and the held slots.
#[test]
fn governor_status_is_valid_json() {
    let gov = TempDir::new().unwrap();
    let held: Vec<slots::SlotGuard> = vec![slots::try_acquire_slot(gov.path(), 0)
        .unwrap()
        .expect("free slot")];
    let out = tldr(gov.path())
        .args(["governor", "status"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert!(v["ncpu"].as_u64().unwrap() > 0);
    assert!(v["ceiling"].as_u64().unwrap() >= 1);
    assert_eq!(v["queued"].as_u64(), Some(0));
    let slots_held = v["slots_held"].as_array().unwrap();
    assert_eq!(slots_held.len(), 1);
    assert_eq!(slots_held[0]["slot"].as_u64(), Some(0));
    assert_eq!(
        slots_held[0]["pid"].as_u64(),
        Some(u64::from(std::process::id()))
    );
    for key in [
        "light_slots",
        "heavy_slots",
        "threads_held",
        "tldr_load_cores",
        "busy_cores",
        "external_load_cores",
        "free_cores",
        "ram_cap_bytes",
        "ram_tokens",
        "ram_enforced",
    ] {
        assert!(v.get(key).is_some(), "missing {key}");
    }
    drop(held);
    // (the slot guard is released here)
}

/// `TLDR_RAM_CAP` sets the reported RAM cap and its token count (256 MB tokens); the cap is
/// reported but not yet enforced (TRDD-AP4YKG3G slice 1).
#[test]
fn status_reports_the_ram_cap_and_tokens() {
    let gov = TempDir::new().unwrap();
    let out = tldr(gov.path())
        .env("TLDR_RAM_CAP", "1G")
        .args(["governor", "status"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(v["ram_cap_bytes"].as_u64(), Some(1024 * 1024 * 1024));
    assert_eq!(v["ram_tokens"].as_u64(), Some(4));
    assert_eq!(v["ram_enforced"].as_bool(), Some(false));
}
