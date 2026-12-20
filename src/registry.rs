//! Add/Remove Programs registration — writes our `Uninstall\<key>` so
//! Windows Settings → Apps lists us and runs our `--uninstall`. Key name
//! is unique to this project to avoid colliding with anything OpenAI ships.
//!
//! User-mode installs write to HKCU (no admin needed). System-mode writes
//! to HKLM and therefore requires elevation — caller must already be
//! running elevated.

use crate::config::{AppRuntime, InstallMode};
use anyhow::{Context, Result};
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_CREATE_KEY_DISPOSITION, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

pub const UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\CodexUnofficialUpdater";
/// A separate entry for the official-runtime assistant, so installing or
/// removing it never rewrites or deletes a portable install's entry.
pub const OFFICIAL_UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\CodexWindowsCnOfficial";

pub fn uninstall_subkey(runtime: AppRuntime) -> &'static str {
    match runtime {
        AppRuntime::Portable => UNINSTALL_SUBKEY,
        AppRuntime::Official => OFFICIAL_UNINSTALL_SUBKEY,
    }
}

fn root_key(mode: InstallMode) -> HKEY {
    match mode {
        InstallMode::System => HKEY_LOCAL_MACHINE,
        _ => HKEY_CURRENT_USER,
    }
}

pub struct UninstallEntry<'a> {
    pub display_name: &'a str,
    pub display_version: &'a str,
    pub publisher: &'a str,
    pub install_location: &'a Path,
    pub uninstall_string: String,
    pub display_icon: &'a Path,
}

pub fn write(mode: InstallMode, runtime: AppRuntime, entry: &UninstallEntry) -> Result<()> {
    unsafe {
        let subkey = wide(uninstall_subkey(runtime));
        let mut hkey = HKEY::default();
        let mut disp = REG_CREATE_KEY_DISPOSITION::default();
        let rc = RegCreateKeyExW(
            root_key(mode),
            PCWSTR(subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            Some(&mut disp),
        );
        rc.ok().context("RegCreateKeyExW")?;

        let r = (|| -> Result<()> {
            set_sz(hkey, "DisplayName", entry.display_name)?;
            set_sz(hkey, "DisplayVersion", entry.display_version)?;
            set_sz(hkey, "Publisher", entry.publisher)?;
            set_sz(
                hkey,
                "InstallLocation",
                &entry.install_location.to_string_lossy(),
            )?;
            set_sz(hkey, "UninstallString", &entry.uninstall_string)?;
            set_sz(hkey, "DisplayIcon", &entry.display_icon.to_string_lossy())?;
            set_dword(hkey, "NoModify", 1)?;
            set_dword(hkey, "NoRepair", 1)?;
            Ok(())
        })();
        let _ = RegCloseKey(hkey);
        r
    }
}

/// Who an existing uninstall entry belongs to, judged by its `InstallLocation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryOwner {
    /// No entry under our key.
    Missing,
    /// The entry points at the given assistant folder.
    This,
    /// The entry belongs to another assistant folder (or records none).
    Other(String),
}

/// Decide ownership from the recorded `InstallLocation`. A missing value is
/// never treated as ours: the entry is left for its real owner.
pub fn entry_owner(recorded: Option<Option<&str>>, root: &Path) -> EntryOwner {
    match recorded {
        None => EntryOwner::Missing,
        Some(Some(location)) if install_location_matches(location, root) => EntryOwner::This,
        Some(location) => EntryOwner::Other(location.unwrap_or_default().to_string()),
    }
}

/// Compare a recorded `InstallLocation` with an assistant folder the way
/// Windows does: case-insensitive, either separator, no trailing separator,
/// with or without the `\\?\` prefix. Falls back to canonical paths so
/// short names and junctions still match.
pub fn install_location_matches(recorded: &str, root: &Path) -> bool {
    fn normalize(path: &str) -> String {
        let path = path.trim().trim_matches('"').replace('/', "\\");
        let path = path
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!(r"\\{rest}"))
            .or_else(|| path.strip_prefix(r"\\?\").map(str::to_string))
            .unwrap_or(path);
        path.trim_end_matches('\\').to_lowercase()
    }
    let recorded_trimmed = recorded.trim();
    if recorded_trimmed.is_empty() {
        return false;
    }
    if normalize(recorded_trimmed) == normalize(&root.to_string_lossy()) {
        return true;
    }
    match (
        std::fs::canonicalize(normalize(recorded_trimmed)),
        std::fs::canonicalize(root),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Read who currently owns our uninstall entry.
pub fn owner(mode: InstallMode, runtime: AppRuntime, root: &Path) -> Result<EntryOwner> {
    let recorded = read_install_location(mode, runtime)?;
    Ok(entry_owner(
        recorded.as_ref().map(|location| location.as_deref()),
        root,
    ))
}

/// Remove our uninstall entry only when it points at `root`. An entry written
/// by another assistant folder (for example a separate portable install or a
/// temporary copy) is left untouched.
pub fn remove_owned(mode: InstallMode, runtime: AppRuntime, root: &Path) -> Result<EntryOwner> {
    let owner = owner(mode, runtime, root)?;
    if owner == EntryOwner::This {
        unsafe {
            let subkey = wide(uninstall_subkey(runtime));
            RegDeleteTreeW(root_key(mode), PCWSTR(subkey.as_ptr()))
                .ok()
                .context("RegDeleteTreeW")?;
        }
    }
    Ok(owner)
}

/// `None` when the key does not exist, `Some(None)` when it exists without an
/// `InstallLocation` value.
fn read_install_location(mode: InstallMode, runtime: AppRuntime) -> Result<Option<Option<String>>> {
    let subkey = wide(uninstall_subkey(runtime));
    let value = wide("InstallLocation");
    unsafe {
        let mut size = 0u32;
        let rc = RegGetValueW(
            root_key(mode),
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if rc == ERROR_FILE_NOT_FOUND || rc == ERROR_PATH_NOT_FOUND {
            // Tell a missing value apart from a missing key.
            return Ok(key_exists(mode, runtime).then_some(None));
        }
        rc.ok().context("RegGetValueW(InstallLocation)")?;
        let mut buffer = vec![0u16; (size as usize).div_ceil(2).max(1)];
        RegGetValueW(
            root_key(mode),
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .context("RegGetValueW(InstallLocation)")?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Ok(Some(Some(String::from_utf16_lossy(&buffer[..len]))))
    }
}

fn key_exists(mode: InstallMode, runtime: AppRuntime) -> bool {
    use windows::Win32::System::Registry::{RegOpenKeyExW, KEY_READ};
    let subkey = wide(uninstall_subkey(runtime));
    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            root_key(mode),
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        );
        if rc.is_ok() {
            let _ = RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}

unsafe fn set_sz(hkey: HKEY, name: &str, value: &str) -> Result<()> {
    let name_w = wide(name);
    let value_w: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = std::slice::from_raw_parts(value_w.as_ptr() as *const u8, value_w.len() * 2);
    RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_SZ, Some(bytes))
        .ok()
        .with_context(|| format!("RegSetValueExW({name})"))
}

unsafe fn set_dword(hkey: HKEY, name: &str, value: u32) -> Result<()> {
    let name_w = wide(name);
    let bytes = value.to_le_bytes();
    RegSetValueExW(
        hkey,
        PCWSTR(name_w.as_ptr()),
        0,
        REG_DWORD,
        Some(&bytes[..]),
    )
    .ok()
    .with_context(|| format!("RegSetValueExW({name})"))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_and_portable_entries_never_share_a_key() {
        assert_eq!(uninstall_subkey(AppRuntime::Portable), UNINSTALL_SUBKEY);
        assert_ne!(
            uninstall_subkey(AppRuntime::Official),
            uninstall_subkey(AppRuntime::Portable)
        );
        assert!(uninstall_subkey(AppRuntime::Official).ends_with(r"\CodexWindowsCnOfficial"));
    }

    #[test]
    fn install_location_matches_windows_spellings_of_the_same_folder() {
        let root = Path::new(r"C:\Users\tester\AppData\Local\Codex");
        for recorded in [
            r"C:\Users\tester\AppData\Local\Codex",
            r"c:\users\TESTER\appdata\local\codex\",
            "C:/Users/tester/AppData/Local/Codex",
            r"\\?\C:\Users\tester\AppData\Local\Codex",
            r#""C:\Users\tester\AppData\Local\Codex""#,
        ] {
            assert!(install_location_matches(recorded, root), "{recorded}");
        }
    }

    #[test]
    fn install_location_rejects_other_folders_and_blank_values() {
        let root = Path::new(r"C:\Users\tester\AppData\Local\Programs\CodexWindowsCN");
        for recorded in [
            r"E:\Develop\codex",
            r"C:\Users\tester\AppData\Local\Programs\CodexWindowsCN-copy",
            r"C:\Users\tester\AppData\Local\Programs",
            r"C:\Users\tester\AppData\Local\Temp\CodexWindowsCN",
            "",
            "   ",
        ] {
            assert!(!install_location_matches(recorded, root), "{recorded:?}");
        }
    }

    #[test]
    fn entries_without_a_matching_location_belong_to_someone_else() {
        let root = Path::new(r"C:\Temp\assistant-copy");
        assert_eq!(entry_owner(None, root), EntryOwner::Missing);
        assert_eq!(
            entry_owner(Some(Some(r"C:\Temp\assistant-copy\")), root),
            EntryOwner::This
        );
        assert_eq!(
            entry_owner(Some(Some(r"E:\Develop\codex")), root),
            EntryOwner::Other(r"E:\Develop\codex".into())
        );
        // A key with no InstallLocation is never claimed.
        assert_eq!(
            entry_owner(Some(None), root),
            EntryOwner::Other(String::new())
        );
    }
}
