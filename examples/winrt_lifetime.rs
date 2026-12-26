//! Check on a real machine that the package manager bindings the elevated
//! helper uses can be used again and again in one process, as after an
//! in-use wait. Read-only: nothing is installed, no administrator rights,
//! no registry changes, no file is created.
//!
//! ```powershell
//! # The assistant's own code, several rounds in one process. Passes with
//! # exit code 0.
//! cargo run --example winrt_lifetime
//! # For comparison, the v0.1.25 pattern (enter and leave the apartment
//! # around each call), creating only Uri objects. On an affected machine
//! # round 2 ends the process with 0xC0000005 (STATUS_ACCESS_VIOLATION).
//! cargo run --example winrt_lifetime -- --old
//! ```
//!
//! Run each mode in its own process: once the fixed code has kept the
//! apartment, the old pattern no longer crashes in that process.
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use std::io::Write;

    let old = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--old") => true,
        Some(_) => anyhow::bail!("usage: winrt_lifetime [--old]"),
    };
    let path = std::env::temp_dir().join("codex-windows-cn winrt check.msix");
    for round in 1..=5 {
        print!("第 {round} 轮：");
        std::io::stdout().flush()?;
        if old {
            println!("{}", old_pattern(&path)?);
        } else {
            let bindings = codex_windows_cn::official_package::check_deploy_bindings(&path)?;
            let registered = codex_windows_cn::package_runtime::detect()
                .map(|package| package.map(|package| package.version))
                .map_err(|error| format!("{error:#}"));
            let app_installer = codex_windows_cn::official_package::app_installer_available()
                .map_err(|error| format!("{error:#}"));
            println!(
                "{}；本账户注册 {:?}；detect {:?}；App Installer {:?}",
                bindings.uri, bindings.registered, registered, app_installer
            );
        }
    }
    println!("通过：同一进程内 5 轮均正常返回");
    Ok(())
}

/// v0.1.25's apartment handling, kept here only to reproduce the crash:
/// leaving the last MTA membership lets COM unload the DLL behind the
/// `Uri` factory the `windows` crate has cached.
#[cfg(windows)]
fn old_pattern(path: &std::path::Path) -> windows::core::Result<String> {
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let text = HSTRING::from(codex_windows_cn::official_package::file_uri(path));
    let result = Uri::CreateUri(&text).and_then(|uri| uri.AbsoluteUri());
    unsafe { RoUninitialize() };
    result.map(|uri| uri.to_string())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("winrt_lifetime runs on Windows only");
}
