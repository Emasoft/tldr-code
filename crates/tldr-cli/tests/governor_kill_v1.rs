//! governor-kill-v1 (TRDD-H5A8IN11, reinstall gate "kill-the-front tests"): when the front `tldr`
//! process is killed (SIGKILL or SIGTERM) while its `__job` child runs, the job process group
//! ends within seconds, a nested in-grant `tldr` and other programs of the group (a linter)
//! included, and the slot is free for the next caller.
//!
//! The front alternates SIGSTOP and SIGCONT on the job group, so a kill can land while the group
//! runs or while it is stopped, and the two cases end through different mechanisms: the kernel
//! sends SIGHUP + SIGCONT to an orphaned process group that has a stopped member, and nothing
//! signals an orphaned group that runs (only the orphan watchdog of the job sees it). Each test
//! fixes the phase: it freezes the front with SIGSTOP, puts the job group in the wanted state
//! itself, then sends the signal to the front.
//!
//! Only processes and process groups that the test started are signalled. Each test has its own
//! `TLDR_GOVERNOR_DIR`. With `TLDR_MAX_WORKERS=2` there is exactly one heavy slot, which needs at
//! least 4 logical CPUs, like governor_cli_v1.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tldr_governor::job::ENV_SUPERVISOR_PID;
use tldr_governor::{admission, gate, slots};

/// Size of the fixture that keeps a job busy for longer than the kill sequence takes.
const BIG_FILES: usize = 1500;
const BIG_FNS: usize = 40;
/// How long the job group may take to end after the front died. The mechanisms under test act
/// within about 250 ms (orphan watchdog) or at once (kernel SIGHUP); the margin is for host load.
const GONE_DEADLINE: Duration = Duration::from_secs(15);

const TLDR: &str = env!("CARGO_BIN_EXE_tldr");

/// A governed `tldr` front with one heavy slot, one thread per job, no inherited governor state
/// and every standard stream on /dev/null (an orphan that kept a pipe of the test open would
/// block it).
fn front(gov: &Path) -> Command {
    let mut cmd = Command::new(TLDR);
    cmd.env("TLDR_GOVERNOR_DIR", gov)
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_MAX_THREADS_PER_JOB", "1")
        .env_remove("TLDR_QUEUE_TIMEOUT")
        .env_remove("TLDR_GOVERNOR_TRACE")
        .env_remove("TLDR_GOVERNOR_SLOT_FD")
        .env_remove("TLDR_GOVERNOR_BARRIER_FD")
        .env_remove("TLDR_GOVERNED_THREADS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// `files` Python modules of `fns` functions each (same shape as governor_cli_v1).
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

/// The kinds (`start`, `end`) of the trace lines, in order.
fn trace_kinds(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect()
}

/// The index of the only heavy slot (`TLDR_MAX_WORKERS=2`: one light, one heavy).
fn heavy_slot() -> usize {
    admission::set_max_workers(2);
    let range = slots::slot_range(gate::logical_cpus(), slots::Lane::Heavy);
    assert_eq!(range.len(), 1, "expected one heavy slot, got {range:?}");
    range.start
}

/// The job process group that the supervisor recorded in a slot file (0 when none).
fn recorded_pgid(gov: &Path, slot: usize) -> i32 {
    fs::read_to_string(slots::slot_path(gov, slot))
        .map(|t| slots::parse_pgid(&t))
        .ok()
        .and_then(|p| i32::try_from(p).ok())
        .unwrap_or(0)
}

fn send(target: i32, sig: libc::c_int) {
    // SAFETY: kill takes two integers and touches no memory; every target is a pid or (negative)
    // a process group that this test started.
    unsafe { libc::kill(target, sig) };
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// True while the process group has a member. EPERM (macOS answers it for a group that holds
/// only a zombie) counts as alive, so a poll keeps waiting until the zombie is reaped.
fn group_alive(pgid: i32) -> bool {
    // SAFETY: signal 0 only checks that the group exists.
    let rc = unsafe { libc::kill(-pgid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn poll_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Ends the job process group of this test when the test leaves it alive (a red run or a
/// panic), so a failing test leaves nothing running.
struct OwnGroup(i32);

impl Drop for OwnGroup {
    fn drop(&mut self) {
        if self.0 > 0 && group_alive(self.0) {
            send(-self.0, libc::SIGCONT);
            send(-self.0, libc::SIGKILL);
        }
    }
}

/// Wait until the supervisor has recorded its job process group in the heavy slot and the
/// group has a member.
fn wait_for_job(gov: &Path, slot: usize, front: &mut Child) -> i32 {
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        let pgid = recorded_pgid(gov, slot);
        if pgid > 0 && group_alive(pgid) {
            return pgid;
        }
        if let Some(status) = front.try_wait().unwrap() {
            // ubs:ignore - test code: a front that ended before its job must fail the test.
            panic!("precondition: the front ended before its job started ({status})");
        }
        if Instant::now() >= until {
            let _ = front.kill();
            let _ = front.wait();
            // ubs:ignore - test code: a job that never started must fail the test.
            panic!("precondition: no job process group in slot {slot} within 120 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    /// The job group runs when the front dies.
    Running,
    /// The job group is stopped when the front dies.
    Stopped,
}

/// Freeze the front (SIGSTOP, confirmed with waitpid), put the job group in `phase`, then send
/// `sig` to the front and reap it. SIGTERM is followed by SIGCONT: a stopped process acts on
/// it only once continued, and with the default action it dies before running any code.
fn kill_front(front: &mut Child, pgid: i32, phase: Phase, sig: libc::c_int) {
    let pid = i32::try_from(front.id()).unwrap();
    send(pid, libc::SIGSTOP);
    let mut status: libc::c_int = 0;
    // SAFETY: waitpid on a child of this test with WUNTRACED reports the stop without reaping.
    let rc = unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) };
    assert!(
        rc == pid && libc::WIFSTOPPED(status),
        "precondition: the front did not stop (waitpid {rc}, status {status})"
    );
    match phase {
        Phase::Running => send(-pgid, libc::SIGCONT),
        Phase::Stopped => send(-pgid, libc::SIGSTOP),
    }
    // Lets the group take the stop or continue before the front dies.
    std::thread::sleep(Duration::from_millis(200));
    send(pid, sig);
    // ubs:ignore - compares two signal numbers, not a secret or a token.
    if sig != libc::SIGKILL {
        send(pid, libc::SIGCONT);
    }
    let _ = front.wait();
}

fn wait_with_deadline(mut child: Child, limit: Duration) -> Option<i32> {
    let until = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A new governed command on the same governor dir. There is one heavy slot, so it starts only
/// once the slot of the killed job is free; otherwise it exits 75 after 10 s.
fn next_command(gov: &Path) -> (Option<i32>, Vec<String>) {
    let small = TempDir::new().unwrap();
    write_fixture(small.path(), 1, 3);
    let trace = gov.join("trace-next.log");
    let child = front(gov)
        .env("TLDR_QUEUE_TIMEOUT", "10")
        .env("TLDR_GOVERNOR_TRACE", &trace)
        .args(["structure", small.path().to_str().unwrap(), "-f", "json"])
        .spawn()
        .unwrap();
    let code = wait_with_deadline(child, Duration::from_secs(180));
    (code, trace_kinds(&trace))
}

/// What the test saw after the front died.
struct AfterKill {
    group_gone: bool,
    slot_free: bool,
    next_code: Option<i32>,
    next_trace: Vec<String>,
}

/// Wait for the group to end, check the slot directly, run the next governed command, and only
/// then end the group if it survived: a surviving member that keeps the slot locked must make
/// the next command wait and exit 75, so the cleanup cannot come first. The `OwnGroup` guard of
/// the caller still ends the group on a panic.
fn observe_after_kill(gov: &Path, slot: usize, group: &mut OwnGroup) -> AfterKill {
    let pgid = group.0;
    let group_gone = poll_until(GONE_DEADLINE, || !group_alive(pgid));
    if group_gone {
        group.0 = 0;
    }
    // The guard is a temporary: a slot taken here is released before the next command.
    let slot_free = slots::try_acquire_slot(gov, slot).unwrap().is_some();
    let (next_code, next_trace) = next_command(gov);
    drop(std::mem::replace(group, OwnGroup(0)));
    AfterKill {
        group_gone,
        slot_free,
        next_code,
        next_trace,
    }
}

/// Every observed value, printed in each failure message.
fn seen(after: &AfterKill) -> String {
    format!(
        "group_gone={} slot_free={} next_code={:?} next_trace={:?}",
        after.group_gone, after.slot_free, after.next_code, after.next_trace
    )
}

fn assert_cleaned(after: &AfterKill, what: &str) {
    let seen = seen(after);
    assert!(
        after.group_gone,
        "{what}: the job process group was still alive {GONE_DEADLINE:?} after the front died ({seen})"
    );
    assert!(
        after.slot_free,
        "{what}: the heavy slot was still held after the front died ({seen})"
    );
    assert_eq!(
        after.next_code,
        Some(0),
        "{what}: the next governed command did not run (75 means the slot stayed held) ({seen})"
    );
    assert_eq!(
        after.next_trace.first().map(String::as_str),
        Some("start"),
        "{what}: the next command never started a job ({seen})"
    );
}

/// Tests 1 and 2: the front of a long `tldr structure` dies by `sig` while the job group is in
/// `phase`.
fn kill_the_front_mid_structure(sig: libc::c_int, phase: Phase) {
    let slot = heavy_slot();
    let gov = TempDir::new().unwrap();
    let big = TempDir::new().unwrap();
    write_fixture(big.path(), BIG_FILES, BIG_FNS);
    let trace = gov.path().join("trace.log");
    let mut child = front(gov.path())
        .env("TLDR_GOVERNOR_TRACE", &trace)
        .args(["structure", big.path().to_str().unwrap(), "-f", "json"])
        .spawn()
        .unwrap();
    let pgid = wait_for_job(gov.path(), slot, &mut child);
    let mut group = OwnGroup(pgid);
    // Wait on job CPU time, not wall time, so the kill lands while the job computes. A front
    // killed before the watchdog started used to leave it with a dead parent as baseline; the
    // watchdog now compares with the supervisor pid from the environment (TRDD-YRBG3NZJ, unit
    // tests in tldr-governor job.rs; a real front cannot be killed at that instant on demand).
    let job_pid = u32::try_from(pgid).unwrap();
    let busy = poll_until(Duration::from_secs(120), || {
        gate::child_cpu_secs(job_pid).is_some_and(|s| s >= 0.2)
            || child.try_wait().ok().flatten().is_some()
    });
    assert!(busy, "precondition: the job used no CPU within 120 s");
    assert!(
        child.try_wait().unwrap().is_none() && group_alive(pgid),
        "precondition: the job ended before the kill (enlarge the fixture)"
    );
    assert_eq!(
        trace_kinds(&trace),
        vec!["start"],
        "precondition: the job must be mid-run"
    );
    kill_front(&mut child, pgid, phase, sig);
    let after = observe_after_kill(gov.path(), slot, &mut group);
    assert_cleaned(&after, &format!("signal {sig}, group {phase:?}"));
}

#[test]
fn sigkill_of_the_front_while_the_job_runs_ends_the_job_and_frees_the_slot() {
    kill_the_front_mid_structure(libc::SIGKILL, Phase::Running);
}

#[test]
fn sigkill_of_the_front_while_the_job_is_stopped_ends_the_job_and_frees_the_slot() {
    kill_the_front_mid_structure(libc::SIGKILL, Phase::Stopped);
}

#[test]
fn sigterm_of_the_front_while_the_job_runs_ends_the_job_and_frees_the_slot() {
    kill_the_front_mid_structure(libc::SIGTERM, Phase::Running);
}

#[test]
fn sigterm_of_the_front_while_the_job_is_stopped_ends_the_job_and_frees_the_slot() {
    kill_the_front_mid_structure(libc::SIGTERM, Phase::Stopped);
}

/// The fake `tldr` that `bugbot check` (tldr_differential, `Command::new("tldr")`) finds first on
/// PATH. bugbot hands it the grant (a dup of the slot descriptor). The first call stands for a
/// nested in-grant `tldr` plus a linter: it starts a long `sleep` in the job group, checks that a
/// nested `tldr` runs inside the inherited grant (exit 0; 75 means it queued for the slot of its
/// own parent), records the pids, then becomes a long in-grant `tldr structure` (exec keeps the
/// pid, the process group and the slot descriptor). Later calls run the real `tldr`.
const SHIM: &str = "#!/bin/sh
if mkdir \"$KILL_MARKS/first\" 2>/dev/null; then
  sleep 600 </dev/null >/dev/null 2>&1 &
  echo $! > \"$KILL_MARKS/sleep.tmp\" && mv \"$KILL_MARKS/sleep.tmp\" \"$KILL_MARKS/sleep.pid\"
  TLDR_QUEUE_TIMEOUT=2 \"$REAL_TLDR\" structure \"$SMALL_FX\" -f json >/dev/null 2>&1
  echo $? > \"$KILL_MARKS/rc.tmp\" && mv \"$KILL_MARKS/rc.tmp\" \"$KILL_MARKS/rc\"
  echo $$ > \"$KILL_MARKS/nested.tmp\" && mv \"$KILL_MARKS/nested.tmp\" \"$KILL_MARKS/nested.pid\"
  exec \"$REAL_TLDR\" structure \"$BIG_FX\" -f json
fi
exec \"$REAL_TLDR\" \"$@\"
";

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?} failed");
}

fn read_pid(path: &Path) -> i32 {
    fs::read_to_string(path)
        .unwrap()
        .trim()
        .parse()
        // ubs:ignore - test helper: a pid file without a pid must fail the test.
        .unwrap_or_else(|_| panic!("no pid in {}", path.display()))
}

/// Test 3: the front of `bugbot check` dies by `sig` while its job waits for a nested in-grant
/// `tldr` and a linter-like `sleep` runs in the job group.
fn kill_the_front_with_nested_members(sig: libc::c_int, phase: Phase) {
    let slot = heavy_slot();
    let gov = TempDir::new().unwrap();
    let repo = TempDir::new().unwrap();
    let big = TempDir::new().unwrap();
    let small = TempDir::new().unwrap();
    let marks = TempDir::new().unwrap();
    let shim_dir = TempDir::new().unwrap();
    write_fixture(big.path(), BIG_FILES, BIG_FNS);
    write_fixture(small.path(), 1, 3);
    let src = repo.path().join("a.py");
    fs::write(&src, "def f(a):\n    return a\n").unwrap();
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["add", "a.py"]);
    git(repo.path(), &["commit", "-q", "-m", "init"]);
    fs::write(
        &src,
        "def f(a, b):\n    if a > b:\n        return a - b\n    return a + b\n\n\ndef g(x):\n    return f(x, 1)\n",
    )
    .unwrap();
    let shim = shim_dir.path().join("tldr");
    fs::write(&shim, SHIM).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        shim_dir.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = front(gov.path())
        .env("PATH", path)
        .env("REAL_TLDR", TLDR)
        .env("KILL_MARKS", marks.path())
        .env("BIG_FX", big.path())
        .env("SMALL_FX", small.path())
        .current_dir(repo.path())
        .args(["--lang", "python", "--format", "json", "bugbot", "check"])
        .arg(repo.path())
        .args(["--no-tools", "--quiet"])
        .spawn()
        .unwrap();
    let pgid = wait_for_job(gov.path(), slot, &mut child);
    let mut group = OwnGroup(pgid);
    let nested_file = marks.path().join("nested.pid");
    let reached = poll_until(Duration::from_secs(180), || {
        nested_file.exists() || child.try_wait().ok().flatten().is_some()
    });
    assert!(
        reached && nested_file.exists(),
        "precondition: bugbot check never ran the nested tldr shim"
    );
    let nested = read_pid(&nested_file);
    let sleep = read_pid(&marks.path().join("sleep.pid"));
    let rc = fs::read_to_string(marks.path().join("rc")).unwrap();
    assert_eq!(
        rc.trim(),
        "0",
        "precondition: the nested tldr did not run inside the grant (75 = it queued)"
    );
    // Lets the exec into the long nested `tldr structure` happen.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        gate::queued(gov.path()),
        0,
        "precondition: a nested front is queued"
    );
    assert!(
        child.try_wait().unwrap().is_none() && pid_alive(nested) && pid_alive(sleep),
        "precondition: the job, the nested tldr and the sleep must be running"
    );
    kill_front(&mut child, pgid, phase, sig);
    let nested_gone = poll_until(GONE_DEADLINE, || !pid_alive(nested));
    let sleep_gone = poll_until(GONE_DEADLINE, || !pid_alive(sleep));
    let after = observe_after_kill(gov.path(), slot, &mut group);
    let what = format!(
        "signal {sig}, group {phase:?}, nested members (nested_gone={nested_gone} sleep_gone={sleep_gone} {})",
        seen(&after)
    );
    assert!(
        nested_gone,
        "{what}: the nested in-grant tldr survived the front"
    );
    assert!(
        sleep_gone,
        "{what}: the linter-like sleep of the job group survived the front"
    );
    assert_cleaned(&after, &what);
}

#[test]
fn sigkill_of_the_front_ends_a_nested_in_grant_tldr_and_a_linter_while_the_group_runs() {
    kill_the_front_with_nested_members(libc::SIGKILL, Phase::Running);
}

#[test]
fn sigkill_of_the_front_ends_a_nested_in_grant_tldr_and_a_linter_while_the_group_is_stopped() {
    kill_the_front_with_nested_members(libc::SIGKILL, Phase::Stopped);
}

#[test]
fn sigterm_of_the_front_ends_a_nested_in_grant_tldr_and_a_linter_while_the_group_runs() {
    kill_the_front_with_nested_members(libc::SIGTERM, Phase::Running);
}

/// Tests 4 and 5 (TRDD-YRBG3NZJ): the test plays the supervisor by hand (slot taken, group
/// recorded, barrier released) for a real `tldr __job structure <big fixture>` that leads its
/// own process group, and names `supervisor_pid` in the supervisor-pid variable. Returns the
/// exit status when the job ended within `watch` (and whether its group was gone afterwards),
/// `None` when it was still running (the group is then ended).
fn hand_supervised_job(
    supervisor_pid: u32,
    watch: Duration,
) -> Option<(std::process::ExitStatus, bool)> {
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;

    let slot = heavy_slot();
    let gov = TempDir::new().unwrap();
    let big = TempDir::new().unwrap();
    write_fixture(big.path(), BIG_FILES, BIG_FNS);
    let guard = slots::try_acquire_slot(gov.path(), slot)
        .unwrap()
        .expect("the heavy slot of a fresh dir is free");
    // SAFETY: fcntl reads no memory; the descriptor belongs to `guard`, which outlives the call.
    let slot_fd = unsafe { libc::fcntl(guard.raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    assert!(slot_fd >= 3, "dup of the slot descriptor failed");
    // SAFETY: `slot_fd` is a fresh descriptor that nothing else owns.
    let slot_copy = unsafe { OwnedFd::from_raw_fd(slot_fd) };
    let mut fds = [0i32; 2];
    // SAFETY: pipe writes two descriptors into the array, which has room for two.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: both descriptors are fresh and owned by nothing else.
    let (barrier_read, barrier_write) =
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in fds {
        // SAFETY: fcntl F_SETFD touches only the descriptor flags.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let inherit = [slot_fd, fds[0]];
    let mut cmd = front(gov.path());
    cmd.args([
        "__job",
        "structure",
        big.path().to_str().unwrap(),
        "-f",
        "json",
    ])
    .env("TLDR_GOVERNED_THREADS", "1")
    .env(gate::ENV_SLOT_FD, slot_fd.to_string())
    .env(gate::ENV_BARRIER_FD, fds[0].to_string())
    .env(ENV_SUPERVISOR_PID, supervisor_pid.to_string())
    .process_group(0);
    // SAFETY: the closure runs between fork and exec and only calls fcntl on integers.
    unsafe {
        cmd.pre_exec(move || {
            for fd in inherit {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    let _group = OwnGroup(pid);
    drop(barrier_read);
    drop(slot_copy);
    guard.set_pgid(child.id());
    guard.set_state(0.0, 1.0).unwrap();
    std::fs::File::from(barrier_write).write_all(&[1]).unwrap();
    let ended = poll_until(watch, || child.try_wait().unwrap().is_some());
    if !ended {
        return None;
    }
    let status = child.wait().unwrap();
    let group_gone = poll_until(Duration::from_secs(5), || !group_alive(pid));
    Some((status, group_gone))
}

/// Test 4: a supervisor pid that is not the parent of the job (the front died before the
/// watchdog started) ends the job group at the first poll, long before the big `structure`
/// ends. The leader sends SIGKILL to its group, itself included, and then calls exit(1): which
/// of the two ends the process first is not defined, so both statuses mean "the watchdog
/// fired". Test 5 is the control that shows no other failure of the setup gives that status.
#[test]
fn a_job_whose_supervisor_is_not_its_parent_ends_its_group_at_the_first_poll() {
    use std::os::unix::process::ExitStatusExt;
    let dead = {
        let mut c = Command::new("true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        pid
    };
    let (status, group_gone) = hand_supervised_job(dead, Duration::from_secs(5))
        .expect("the job leader was still running 5 s after its supervisor pid stopped matching");
    assert!(
        status.signal() == Some(libc::SIGKILL) || status.code() == Some(1),
        "status {status:?}"
    );
    assert!(
        group_gone,
        "a member of the job group survived the watchdog"
    );
}

/// Test 5, the control of test 4: the same setup with the real parent as supervisor pid keeps
/// running for the whole watch (the `structure` of the big fixture takes far longer), so the
/// early end of test 4 comes from the pid mismatch, not from a fault of the setup.
#[test]
fn a_job_whose_supervisor_is_its_parent_keeps_running() {
    let ended = hand_supervised_job(std::process::id(), Duration::from_secs(4));
    assert!(ended.is_none(), "the job ended early: {ended:?}");
}
