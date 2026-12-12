//! tldr-governor (TRDD-H5A8IN11): machine-wide CPU governor.
//!
//! Phase 1 holds the pure admission formulas, the per-core load sampler, the flock slot
//! files and the duty-cycle supervisor; phase 2 adds `gate` (queue, admission loop, supervised run,
//! status) and is wired into the `tldr` binary; phase 3a adds `job` (trace, busy message, job
//! prologue) for the servers that run their compute as governed children.
//!
//! Unix only: the Windows LockFileEx variant is not implemented, so the crate body is empty
//! on Windows and the workspace keeps building there.
#![cfg(unix)]

pub mod admission;
pub mod gate;
pub mod job;
pub mod load;
pub mod ram;
pub mod slots;
pub mod supervisor;

#[cfg(test)]
pub(crate) mod testutil {
    use std::ops::Deref;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    static SERIAL: Mutex<()> = Mutex::new(());

    /// Serialises the tests that hold flocks or spawn children. A child forked by another
    /// test thread briefly holds a copy of every open descriptor (until its exec closes it),
    /// and a flock lasts until the last copy closes, so a lock released by a drop could
    /// still look held. One test at a time in these groups removes the race.
    pub fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Fresh empty directory under the system temp dir, unique per process and call. It
    /// holds the [`serial`] lock until dropped, so every test that owns a dir is serialised.
    pub struct TestDir {
        path: PathBuf,
        _serial: MutexGuard<'static, ()>,
    }

    impl Deref for TestDir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.path
        }
    }

    impl AsRef<Path> for TestDir {
        fn as_ref(&self) -> &Path {
            &self.path
        }
    }

    pub fn temp_dir(tag: &str) -> TestDir {
        let serial = serial();
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "tldr-governor-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        TestDir {
            path,
            _serial: serial,
        }
    }
}
