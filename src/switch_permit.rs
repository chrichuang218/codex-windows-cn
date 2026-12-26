//! One question with one answer: is the update cancelled, or does it switch?
//!
//! The window and the administrator helper are two processes, so a "cancel"
//! and the start of the switch can happen in the same moment. A small file
//! decides it. The window creates it; deleting it is the cancel. The helper
//! holds it open without allowing its deletion while it switches. Windows
//! lets only one of the two succeed, so the window never says "cancelled"
//! about an update that goes on, and never the other way round.
//!
//! The helper only ever opens the file for reading: with administrator
//! rights it creates and changes nothing at a path the request names.
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Result};
use std::path::Path;
use std::time::Duration;

/// Something else, such as a virus scanner, can have the file open for a
/// moment. That is no answer yet.
const RETRY: Duration = Duration::from_millis(40);

/// The window allows the switch. Fails if the file already exists.
pub fn grant(path: &Path) -> Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
}

/// The window cancels. `true`: the switch cannot start any more. `false`: it
/// has started.
pub fn withdraw(path: &Path) -> Result<bool> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    for attempt in 0.. {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(true),
            Err(cause) if cause.kind() == ErrorKind::NotFound => return Ok(true),
            Err(cause) if cause.raw_os_error() != Some(ERROR_SHARING_VIOLATION) => {
                return Err(cause)
            }
            Err(_) if attempt == 4 => return Ok(false),
            Err(_) => std::thread::sleep(RETRY),
        }
    }
    unreachable!()
}

/// Whether the window has cancelled. An error reading it is no cancel.
pub fn withdrawn(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|cause| cause.kind() == ErrorKind::NotFound)
}

/// The helper starts the switch: while the returned file is open, `withdraw`
/// answers `false`. `None` when the window was faster.
pub fn claim(path: &Path) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    for attempt in 0.. {
        match options.open(path) {
            Ok(file) => return Ok(Some(file)),
            Err(cause) if cause.kind() == ErrorKind::NotFound => return Ok(None),
            Err(cause) if attempt == 25 => return Err(cause),
            Err(_) => std::thread::sleep(RETRY),
        }
    }
    unreachable!()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Barrier};

    fn path() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "codex-permit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn a_cancel_before_the_switch_stops_it_for_good() {
        let path = path();
        grant(&path).unwrap();
        assert!(!withdrawn(&path));
        assert!(withdraw(&path).unwrap());
        assert!(withdrawn(&path));
        assert!(claim(&path).unwrap().is_none());
        // Clicking again gives the same answer.
        assert!(withdraw(&path).unwrap());
    }

    #[test]
    fn a_cancel_during_the_switch_is_refused_until_it_waits_again() {
        let path = path();
        grant(&path).unwrap();
        let held = claim(&path).unwrap().expect("allowed");
        assert!(!withdraw(&path).unwrap());
        assert!(!withdrawn(&path));
        drop(held);
        assert!(withdraw(&path).unwrap());
        assert!(claim(&path).unwrap().is_none());
    }

    #[test]
    fn in_the_same_moment_exactly_one_wins() {
        for _ in 0..20 {
            let path = path();
            grant(&path).unwrap();
            let start = Arc::new(Barrier::new(2));
            let helper = {
                let (path, start) = (path.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    claim(&path).unwrap()
                })
            };
            start.wait();
            let cancelled = withdraw(&path).unwrap();
            // Still held here, if it was claimed.
            let claimed = helper.join().unwrap();
            assert_ne!(cancelled, claimed.is_some());
            drop(claimed);
            let _ = std::fs::remove_file(&path);
        }
    }
}
