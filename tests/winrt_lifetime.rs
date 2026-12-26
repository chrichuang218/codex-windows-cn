//! The elevated helper deploys, waits and deploys again in one process, and
//! the window reads the registration again and again. The `windows` crate
//! caches activation factories for the life of the process, so every round
//! must still find their DLLs loaded (see `src/winrt.rs`): before the fix the
//! second round crashed with 0xC0000005 instead of failing a test.
//!
//! Read-only: nothing is installed, no rights are needed. One test in its own
//! binary, so no other test keeps the apartment alive meanwhile. On Windows:
//! `cargo test --test winrt_lifetime`.
#![cfg(windows)]

use codex_windows_cn::{official_package, package_runtime};

#[test]
fn package_manager_bindings_survive_repeated_use_in_one_process() {
    // Only a URI is made from the path; no file is created or read.
    let path = std::env::temp_dir().join("codex-windows-cn winrt check.msix");
    let first = official_package::check_deploy_bindings(&path).expect("first round");
    assert!(first.uri.starts_with("file:///"), "{}", first.uri);
    let registered = || {
        package_runtime::detect()
            .map(|package| package.map(|package| package.version))
            .map_err(|error| format!("{error:#}"))
    };
    let app_installer =
        || official_package::app_installer_available().map_err(|error| format!("{error:#}"));
    let (detected, available) = (registered(), app_installer());
    for round in 2..=4 {
        // The helper calls from its main thread; the window from workers.
        assert_eq!(
            official_package::check_deploy_bindings(&path).expect("same thread"),
            first,
            "round {round}"
        );
        let worker = std::thread::spawn({
            let path = path.clone();
            move || official_package::check_deploy_bindings(&path)
        });
        assert_eq!(
            worker.join().unwrap().expect("worker"),
            first,
            "round {round}"
        );
        assert_eq!(registered(), detected, "round {round}");
        assert_eq!(app_installer(), available, "round {round}");
    }
}
