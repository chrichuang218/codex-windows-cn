//! Deletion primitives for uninstall / update cleanup.
//!
//! Three things this module provides:
//!
//! 1. `retry_delete_file` / `retry_delete_dir_all` — bounded-retry delete that
//!    absorbs transient sharing violations (AV scan, thumbnail gen, indexer)
//!    but gives up quickly when a lock is persistent (Explorer window,
//!    another app actually using a file). Hard budget per op so we never
//!    spin like `rmdir /s /q` did.
//!
//! 2. `delete_self_exe` — tiered self-delete of the running launcher.
//!    Tier (a): POSIX semantics (Win10 1809+, NTFS) via
//!    `SetFileInformationByHandle` with `FileDispositionInfoEx` +
//!    `FILE_DISPOSITION_POSIX_SEMANTICS`. Unlinks immediately while we
//!    still execute; data vanishes when the loader's handle closes on
//!    process exit. No admin, no reboot.
//!    Tier (b): hand-off to a temporary copy of the launcher in %TEMP%. It
//!    inherits handles to this process, this exe and its folder (no shell,
//!    no path arguments), waits for this process to exit, deletes exactly
//!    that exe through the handle and then the folder only if it is empty.
//!    No admin needed. Reported as pending, never as already deleted. The
//!    copy is created under a new unique name. Windows cannot delete an exe
//!    while it runs and nothing is left to delete the copy after it exits
//!    (no shell, no further copies), so it stays in %TEMP%; its exact path
//!    is reported for manual deletion. Nothing ever scans %TEMP%.
//!    Not used when elevated: the elevated helper runs beside the assistant
//!    window, which keeps running this same exe after the helper exits.
//!    Tier (c): elevated only — rename the exe to a unique name in its own
//!    folder, then `MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT)` on that name
//!    (writes HKLM's PendingFileRenameOperations). Queuing the original
//!    name would delete whatever a later install puts there.
//!    Tier (d): give up — return `LeftBehind`; caller logs it.
//!
//! 3. `CleanupReport` — per-path deleted/skipped record, plus the
//!    self-delete outcome. Caller writes this to a log file.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RETRY_BUDGET: Duration = Duration::from_millis(2500);
const RETRY_STEPS_MS: &[u64] = &[50, 100, 250, 500, 1000];

/// ERROR_SHARING_VIOLATION. File is open by another process without FILE_SHARE_DELETE.
const ERROR_SHARING_VIOLATION: i32 = 32;
/// ERROR_ACCESS_DENIED. Often raised for the same reason as above in practice.
const ERROR_ACCESS_DENIED: i32 = 5;
/// ERROR_LOCK_VIOLATION. Region of file is locked.
const ERROR_LOCK_VIOLATION: i32 = 33;
/// ERROR_DIR_NOT_EMPTY. Expected during intermediate rmdir passes.
const ERROR_DIR_NOT_EMPTY: i32 = 145;

#[derive(Debug)]
pub struct CleanupReport {
    pub deleted: Vec<PathBuf>,
    /// Paths that should have been removed but could not be.
    pub skipped: Vec<(PathBuf, String)>,
    /// Paths deliberately left in place (another install's entry, a folder
    /// that still holds files the assistant did not create).
    pub kept: Vec<(PathBuf, String)>,
    pub self_delete: SelfDeleteOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfDeleteOutcome {
    /// POSIX unlink succeeded — file is already gone, handle still valid until exit.
    PosixUnlinked,
    /// Handed to a temporary copy that deletes this exe (and the folder, if
    /// then empty) after this process exits. The exe still exists when this
    /// is reported, so it must be shown as pending, not as deleted. `copy`
    /// is the temporary copy this run created. It remains in %TEMP% after it
    /// finishes, so the result names it for the user to delete.
    HandedOff { copy: PathBuf },
    /// Renamed to a unique name in its folder (the path given) and queued
    /// for delete at next boot via PendingFileRenameOperations. Admin only.
    ScheduledForReboot(PathBuf),
    /// Couldn't delete by any mechanism. The exe lingers at `path` (empty:
    /// where it was started from); the user must delete it manually.
    LeftBehind { path: PathBuf, reason: String },
}

impl std::fmt::Display for SelfDeleteOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SelfDeleteOutcome::PosixUnlinked => f.write_str("PosixUnlinked"),
            SelfDeleteOutcome::HandedOff { copy } => write!(
                f,
                "HandedOff (pending until the window closes; cleanup copy left at {})",
                copy.display()
            ),
            SelfDeleteOutcome::ScheduledForReboot(path) => {
                write!(f, "ScheduledForReboot ({})", path.display())
            }
            SelfDeleteOutcome::LeftBehind { path, reason } => {
                write!(f, "LeftBehind ({}: {reason})", path.display())
            }
        }
    }
}

impl CleanupReport {
    pub fn new() -> Self {
        Self {
            deleted: Vec::new(),
            skipped: Vec::new(),
            kept: Vec::new(),
            self_delete: SelfDeleteOutcome::LeftBehind {
                path: PathBuf::new(),
                reason: "not attempted".into(),
            },
        }
    }

    pub fn to_log_string(&self, root: &Path) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        out.push_str("Codex uninstaller cleanup report\n");
        let _ = writeln!(out, "Install root: {}", root.display());
        let _ = writeln!(out, "Deleted: {} entries", self.deleted.len());
        for p in &self.deleted {
            let _ = writeln!(out, "  - {}", p.display());
        }
        let _ = writeln!(out, "Skipped: {} entries", self.skipped.len());
        for (p, reason) in &self.skipped {
            let _ = writeln!(out, "  - {}  [{reason}]", p.display());
        }
        let _ = writeln!(out, "Kept: {} entries", self.kept.len());
        for (p, reason) in &self.kept {
            let _ = writeln!(out, "  - {}  [{reason}]", p.display());
        }
        let _ = writeln!(out, "Self-delete: {}", self.self_delete);
        out
    }
}

impl Default for CleanupReport {
    fn default() -> Self {
        Self::new()
    }
}

/// Try to delete `path`. Retries on ERROR_SHARING_VIOLATION / ACCESS_DENIED
/// with exponential backoff up to `RETRY_BUDGET`. ENOENT counts as success.
pub fn retry_delete_file(path: &Path) -> std::io::Result<()> {
    let start = Instant::now();
    let mut step_idx = 0usize;
    loop {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if is_transient_lock(&e) => {
                if start.elapsed() >= RETRY_BUDGET {
                    return Err(e);
                }
                let ms = RETRY_STEPS_MS[step_idx.min(RETRY_STEPS_MS.len() - 1)];
                std::thread::sleep(Duration::from_millis(ms));
                step_idx += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Remove a directory and all its contents, applying `retry_delete_file`
/// semantics to every entry. Files that can't be deleted are recorded in
/// `report.skipped` and we keep going — partial cleanup is better than
/// infinite spin.
pub fn retry_delete_dir_all(path: &Path, report: &mut CleanupReport) {
    if !path.exists() {
        return;
    }
    // If it's a reparse point (junction/symlink), delete the link itself —
    // do NOT recurse into the target.
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            match retry_delete_dir_only(path) {
                Ok(()) => report.deleted.push(path.to_path_buf()),
                Err(e) => report.skipped.push((path.to_path_buf(), format!("{e}"))),
            }
            return;
        }
    }

    let read = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) => {
            report
                .skipped
                .push((path.to_path_buf(), format!("read_dir: {e}")));
            return;
        }
    };

    for entry in read.flatten() {
        let p = entry.path();
        let is_dir = entry
            .file_type()
            .map(|t| t.is_dir() && !t.is_symlink())
            .unwrap_or(false);
        if is_dir {
            retry_delete_dir_all(&p, report);
        } else {
            match retry_delete_file(&p) {
                Ok(()) => report.deleted.push(p),
                Err(e) => report.skipped.push((p, format!("{e}"))),
            }
        }
    }

    match retry_delete_dir_only(path) {
        Ok(()) => report.deleted.push(path.to_path_buf()),
        Err(e) => report.skipped.push((path.to_path_buf(), format!("{e}"))),
    }
}

/// Like `retry_delete_file` but calls `remove_dir` (must be empty).
pub fn retry_delete_dir_only(path: &Path) -> std::io::Result<()> {
    let start = Instant::now();
    let mut step_idx = 0usize;
    loop {
        match std::fs::remove_dir(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if is_transient_lock(&e) || is_not_empty(&e) => {
                if start.elapsed() >= RETRY_BUDGET {
                    return Err(e);
                }
                let ms = RETRY_STEPS_MS[step_idx.min(RETRY_STEPS_MS.len() - 1)];
                std::thread::sleep(Duration::from_millis(ms));
                step_idx += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

fn is_transient_lock(e: &std::io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_SHARING_VIOLATION) | Some(ERROR_ACCESS_DENIED) | Some(ERROR_LOCK_VIOLATION)
    )
}

fn is_not_empty(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(ERROR_DIR_NOT_EMPTY))
}

// ---------------------------------------------------------------------------
// Self-delete tiers (in order, fall through on failure):
//   1. POSIX unlink (Win10 1809+, NTFS). No admin, vanishes on process exit.
//   2. Hand-off: a temporary copy of the launcher inherits three handles —
//      this process, this exe and its folder. Once this process has exited
//      it deletes exactly that exe through the handle, then the folder only
//      if it is empty. No shell, no path arguments, no retries by path. The
//      copy is only ever the new file this run created and stays in %TEMP%
//      afterwards (reported); %TEMP% is never searched. Not elevated only.
//   3. Elevated only: rename to a unique name, queue that for restart.
//   4. Give up; report LeftBehind so the user is told what to delete.
// ---------------------------------------------------------------------------

/// Flag of the hand-off mode, followed by three inherited handle values.
pub const FINISH_UNINSTALL_FLAG: &str = "--finish-uninstall";
/// The only file name the hand-off ever deletes.
pub const LAUNCHER_FILE_NAME: &str = "codex-launcher.exe";
/// Name prefix of the temporary copy. Only such a copy, directly inside the
/// temp folder, may run the hand-off mode.
const HANDOFF_COPY_PREFIX: &str = "codex-windows-cn-uninstall-";

/// Handle values a hand-off copy inherits. A value means something only
/// when the creator passed that exact open handle down, so no caller can
/// name a path for this mode to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handoff {
    pub process: usize,
    pub launcher: usize,
    pub folder: usize,
}

impl Handoff {
    /// Parse the three decimal values after [`FINISH_UNINSTALL_FLAG`].
    pub fn parse(process: &str, launcher: &str, folder: &str) -> Option<Self> {
        fn value(text: &str) -> Option<usize> {
            let digits =
                !text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit());
            digits
                .then(|| text.parse::<usize>().ok())
                .flatten()
                .filter(|value| *value != 0)
        }
        let handoff = Self {
            process: value(process)?,
            launcher: value(launcher)?,
            folder: value(folder)?,
        };
        let distinct = handoff.process != handoff.launcher
            && handoff.process != handoff.folder
            && handoff.launcher != handoff.folder;
        distinct.then_some(handoff)
    }

    pub fn args(&self) -> [String; 4] {
        [
            FINISH_UNINSTALL_FLAG.to_string(),
            self.process.to_string(),
            self.launcher.to_string(),
            self.folder.to_string(),
        ]
    }
}

/// True when `exe` is a hand-off copy: `codex-windows-cn-uninstall-*.exe`
/// directly inside `temp_dir`.
pub fn is_handoff_copy(exe: &Path, temp_dir: &Path) -> bool {
    let Some(name) = exe.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    exe.parent() == Some(temp_dir)
        && name.len() > HANDOFF_COPY_PREFIX.len() + ".exe".len()
        && name.starts_with(HANDOFF_COPY_PREFIX)
        && name.ends_with(".exe")
}

/// File name of a new hand-off copy; `attempt` keeps retries distinct.
pub fn handoff_copy_name(pid: u32, nanos: u128, attempt: u32) -> String {
    format!("{HANDOFF_COPY_PREFIX}{pid}-{nanos}-{attempt}.exe")
}

/// Unique name the launcher gets before it is queued for restart delete,
/// so the queue never names a path a later install could reuse.
pub fn reboot_delete_name(pid: u32, nanos: u128) -> String {
    format!("{LAUNCHER_FILE_NAME}.{pid}-{nanos}.pending-delete")
}

/// A name made by [`reboot_delete_name`] (any letter case).
pub fn is_reboot_delete_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .strip_prefix(LAUNCHER_FILE_NAME)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".pending-delete"))
        .is_some_and(is_number_pair)
}

/// `<digits>-<digits>`, as the unique names above use.
fn is_number_pair(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    text.split_once('-')
        .is_some_and(|(left, right)| digits(left) && digits(right))
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0)
}

/// Drop the `\\?\` prefix GetFinalPathNameByHandleW adds.
fn strip_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// The inherited handles must name `codex-launcher.exe` directly inside the
/// inherited folder, and that folder must not be a drive root. Both strings
/// come from GetFinalPathNameByHandleW, so the shared part is identical.
pub fn handoff_targets_match(launcher: &str, folder: &str) -> bool {
    let launcher = strip_verbatim(launcher);
    let folder = strip_verbatim(folder);
    let folder = folder.trim_end_matches('\\');
    let Some((parent, name)) = launcher.rsplit_once('\\') else {
        return false;
    };
    folder.contains('\\') && name.eq_ignore_ascii_case(LAUNCHER_FILE_NAME) && parent == folder
}

/// Identity and content stamp of the handed-off exe. The hand-off keeps the
/// file when the stamp changed after it took over (for example because a
/// new install wrote over it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub volume: u32,
    pub index: u64,
    pub size: u64,
    pub last_write: u64,
}

/// Delete the running launcher. `folder` is the install folder to remove
/// afterwards when, and only when, nothing else is left in it. It must be
/// the launcher's own folder.
#[cfg(windows)]
pub fn delete_self_exe(folder: Option<&Path>) -> SelfDeleteOutcome {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            return SelfDeleteOutcome::LeftBehind {
                path: PathBuf::new(),
                reason: format!("current_exe: {e}"),
            }
        }
    };

    // Tier 1: POSIX unlink.
    let posix_error = match posix_unlink_self(&exe) {
        Ok(()) => return SelfDeleteOutcome::PosixUnlinked,
        Err(e) => e,
    };

    // Tier 2: hand the exe over to a temporary copy that finishes after exit.
    // Elevated, this process is the helper started next to the still-open
    // assistant window, which runs this same exe; waiting for the helper
    // alone would never free the file, so go to the restart queue instead.
    let elevated = crate::elevate::is_elevated();
    let handoff_error = if elevated {
        anyhow::anyhow!("not used when elevated")
    } else {
        match handoff::start(&exe, folder) {
            Ok(copy) => return SelfDeleteOutcome::HandedOff { copy },
            Err(e) => e,
        }
    };

    // Tier 3: restart delete under a unique name. Without admin rights the
    // queue cannot be written (0x80070005), so do not even rename.
    let (path, reboot_error) = if elevated {
        match schedule_reboot_delete(&exe) {
            (queued, Ok(())) => return SelfDeleteOutcome::ScheduledForReboot(queued),
            (path, Err(e)) => (path, format!("{e:#}")),
        }
    } else {
        (exe, "needs administrator rights".to_string())
    };
    SelfDeleteOutcome::LeftBehind {
        path,
        reason: format!(
            "posix delete failed: {posix_error:#}; hand-off failed: {handoff_error:#}; \
             reboot-delete skipped or failed: {reboot_error}"
        ),
    }
}

/// Entry of the hand-off copy (`--finish-uninstall`). Returns the exit code.
/// Refuses to run unless this exe is a hand-off copy in the temp folder and
/// the handles name `codex-launcher.exe` inside its own folder.
#[cfg(windows)]
pub fn finish_uninstall(handoff: Handoff) -> i32 {
    match handoff::finish(handoff) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[cfg(windows)]
mod handoff {
    use super::{
        handoff_copy_name, handoff_targets_match, is_handoff_copy, FileStamp, Handoff,
        LAUNCHER_FILE_NAME,
    };
    use anyhow::{anyhow, bail, ensure, Context, Result};
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use windows::core::{HRESULT, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, BOOLEAN, ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_SHARING_VIOLATION,
        HANDLE, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FileDispositionInfo, FileDispositionInfoEx, GetFileInformationByHandle,
        GetFinalPathNameByHandleW, ReOpenFile, SetFileInformationByHandle,
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO,
        FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAGS_AND_ATTRIBUTES,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, GETFINALPATHNAMEBYHANDLE_FLAGS,
        OPEN_EXISTING, SYNCHRONIZE, VOLUME_NAME_DOS,
    };
    use windows::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcessId, GetProcessId,
        InitializeProcThreadAttributeList, OpenProcess, UpdateProcThreadAttribute,
        WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW,
        EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        STARTUPINFOEXW,
    };

    /// Retry steps for transient locks on the handed-off exe right after the
    /// uninstaller exits (antivirus scan, image teardown). Always by handle.
    const DELETE_RETRY_MS: &[u64] = &[0, 200, 400, 800, 1600, 3200];

    struct Owned(HANDLE);

    impl Owned {
        fn raw(&self) -> usize {
            self.0 .0 as usize
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn is_win32(error: &windows::core::Error, code: u32) -> bool {
        error.code() == HRESULT::from_win32(code)
    }

    fn open(
        path: &Path,
        access: u32,
        share: FILE_SHARE_MODE,
        flags: FILE_FLAGS_AND_ATTRIBUTES,
    ) -> windows::core::Result<Owned> {
        let name = wide(path.as_os_str());
        // Inheritable, but only handed to the one child listed explicitly in
        // PROC_THREAD_ATTRIBUTE_HANDLE_LIST.
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: true.into(),
        };
        unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                access,
                share,
                Some(&attributes as *const _),
                OPEN_EXISTING,
                flags,
                None,
            )
        }
        .map(Owned)
    }

    fn info(handle: &Owned) -> Result<BY_HANDLE_FILE_INFORMATION> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(handle.0, &mut info) }
            .context("GetFileInformationByHandle")?;
        Ok(info)
    }

    fn is_dir(info: &BY_HANDLE_FILE_INFORMATION) -> bool {
        info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    fn stamp(info: &BY_HANDLE_FILE_INFORMATION) -> FileStamp {
        let join = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
        FileStamp {
            volume: info.dwVolumeSerialNumber,
            index: join(info.nFileIndexHigh, info.nFileIndexLow),
            size: join(info.nFileSizeHigh, info.nFileSizeLow),
            last_write: join(
                info.ftLastWriteTime.dwHighDateTime,
                info.ftLastWriteTime.dwLowDateTime,
            ),
        }
    }

    fn final_path(handle: &Owned) -> Result<String> {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
        let mut buffer = vec![0u16; 1024];
        loop {
            let len = unsafe { GetFinalPathNameByHandleW(handle.0, &mut buffer, flags) } as usize;
            if len == 0 {
                bail!(
                    "GetFinalPathNameByHandleW: {}",
                    windows::core::Error::from_win32()
                );
            }
            if len < buffer.len() {
                return String::from_utf16(&buffer[..len]).context("final path is not UTF-16");
            }
            ensure!(len <= 32_768, "final path is too long");
            buffer.resize(len + 1, 0);
        }
    }

    /// Mark `handle` deleted. POSIX semantics first, so the name disappears
    /// at once; the classic disposition where the volume lacks it. A
    /// non-empty folder is refused by the file system either way.
    fn mark_deleted(handle: &Owned) -> windows::core::Result<()> {
        let posix = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
                FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0,
            ),
        };
        let result = unsafe {
            SetFileInformationByHandle(
                handle.0,
                FileDispositionInfoEx,
                &posix as *const _ as *const c_void,
                std::mem::size_of_val(&posix) as u32,
            )
        };
        match result {
            Err(error) if !is_win32(&error, ERROR_DIR_NOT_EMPTY.0) => {
                let classic = FILE_DISPOSITION_INFO {
                    DeleteFile: BOOLEAN(1),
                };
                unsafe {
                    SetFileInformationByHandle(
                        handle.0,
                        FileDispositionInfo,
                        &classic as *const _ as *const c_void,
                        std::mem::size_of_val(&classic) as u32,
                    )
                }
            }
            other => other,
        }
    }

    // ----- uninstaller side ------------------------------------------------

    /// Start the hand-off. Returns the path of the temporary copy it created.
    pub(super) fn start(exe: &Path, folder: Option<&Path>) -> Result<PathBuf> {
        let folder = folder.ok_or_else(|| anyhow!("no install folder given"))?;
        ensure!(
            exe.parent() == Some(folder),
            "{} is not the launcher's own folder",
            folder.display()
        );
        ensure!(
            exe.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(LAUNCHER_FILE_NAME)),
            "the running exe is not {LAUNCHER_FILE_NAME}"
        );
        let temp = std::env::temp_dir();
        ensure!(
            !temp.starts_with(folder),
            "the temp folder is inside the install folder"
        );
        // A working directory inside the folder would keep it busy.
        if std::env::current_dir().is_ok_and(|cwd| cwd.starts_with(folder)) {
            std::env::set_current_dir(&temp).context("leaving the install folder")?;
        }

        // SYNCHRONIZE to wait on it; query rights for GetProcessId.
        let process = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                true,
                GetCurrentProcessId(),
            )
        }
        .map(Owned)
        .context("OpenProcess")?;
        let launcher = open_launcher(exe)?;
        let folder_handle = open_folder(folder)?;
        // The copy repeats exactly these checks before touching anything.
        ensure!(
            !is_dir(&info(&launcher)?) && is_dir(&info(&folder_handle)?),
            "unexpected file types"
        );
        ensure!(
            handoff_targets_match(&final_path(&launcher)?, &final_path(&folder_handle)?),
            "launcher and folder do not match"
        );

        let (copy_path, copy) = create_copy(exe, &temp)?;
        let handoff = Handoff {
            process: process.raw(),
            launcher: launcher.raw(),
            folder: folder_handle.raw(),
        };
        // This process's handles close on return; the copy keeps its own.
        // The copy's file is not inherited: once it runs, Windows keeps the
        // file until after it exits and nothing deletes it then, so it stays
        // and is reported. Only if it never started is it removed here,
        // through the handle opened on the file this call just created.
        if let Err(error) = spawn(
            &copy_path,
            &temp,
            handoff,
            &[process.0, launcher.0, folder_handle.0],
        ) {
            let _ = mark_deleted(&copy);
            return Err(error);
        }
        Ok(copy_path)
    }

    /// Open the running exe for deletion. Without FILE_SHARE_WRITE while the
    /// copy holds it, nobody can write a new launcher over this file in the
    /// meantime; fall back to sharing writes only if a writer already has it.
    fn open_launcher(exe: &Path) -> Result<Owned> {
        let access = DELETE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0;
        let flags = FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_NORMAL.0);
        match open(exe, access, FILE_SHARE_READ | FILE_SHARE_DELETE, flags) {
            Err(error) if is_win32(&error, ERROR_SHARING_VIOLATION.0) => open(
                exe,
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                flags,
            ),
            other => other,
        }
        .context("opening the launcher")
    }

    /// Open the install folder, with DELETE access when nothing blocks it.
    /// A process whose working directory is the folder (a shortcut's "start
    /// in", inherited by WebView2 helpers) holds it without sharing deletes;
    /// then the handle only reads attributes and the copy reopens this same
    /// folder object for deletion once those processes are gone.
    fn open_folder(folder: &Path) -> Result<Owned> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let access = FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0;
        match open(folder, DELETE.0 | access, share, FILE_FLAG_BACKUP_SEMANTICS) {
            Err(error)
                if is_win32(&error, ERROR_SHARING_VIOLATION.0)
                    || is_win32(&error, ERROR_ACCESS_DENIED.0) =>
            {
                open(folder, access, share, FILE_FLAG_BACKUP_SEMANTICS)
            }
            other => other,
        }
        .context("opening the install folder")
    }

    /// Copy the launcher to a new, uniquely named file in the temp folder and
    /// reopen it for deletion. Never overwrites or removes an existing
    /// file: `create_new` fails on a taken name, and only a file this call
    /// created is removed again on failure.
    fn create_copy(exe: &Path, temp: &Path) -> Result<(PathBuf, Owned)> {
        let nanos = super::now_nanos();
        for attempt in 0..4 {
            let path = temp.join(handoff_copy_name(std::process::id(), nanos, attempt));
            let mut output = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("creating {}", path.display()))
                }
            };
            let copied = std::fs::File::open(exe)
                .and_then(|mut input| std::io::copy(&mut input, &mut output))
                .map(drop);
            drop(output);
            let handle = copied.map_err(anyhow::Error::from).and_then(|()| {
                open_copy(&path).map_err(|error| anyhow!("reopening the copy: {error}"))
            });
            return match handle {
                Ok(handle) => Ok((path, handle)),
                Err(error) => {
                    // Created above by this process; nothing else uses it yet.
                    let _ = std::fs::remove_file(&path);
                    Err(error.context("preparing the cleanup copy"))
                }
            };
        }
        bail!("no free name for the cleanup copy in {}", temp.display())
    }

    /// DELETE access only, sharing reads and deletes, so the loader can still
    /// map the copy while this handle is open; nobody can write to it.
    fn open_copy(path: &Path) -> windows::core::Result<Owned> {
        let flags = FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_NORMAL.0);
        let mut result = open(path, DELETE.0, FILE_SHARE_READ | FILE_SHARE_DELETE, flags);
        // A freshly written exe is often scanned by antivirus for a moment.
        for delay in [200, 400, 800] {
            match &result {
                Err(error) if is_win32(error, ERROR_SHARING_VIOLATION.0) => {
                    std::thread::sleep(Duration::from_millis(delay));
                    result = open(path, DELETE.0, FILE_SHARE_READ | FILE_SHARE_DELETE, flags);
                }
                _ => break,
            }
        }
        result
    }

    /// Start the copy without a window, inheriting only `inherit`.
    fn spawn(copy: &Path, cwd: &Path, handoff: Handoff, inherit: &[HANDLE]) -> Result<()> {
        ensure!(
            !copy
                .as_os_str()
                .encode_wide()
                .any(|unit| unit == u16::from(b'"')),
            "the temp path contains a quote"
        );
        let application = wide(copy.as_os_str());
        let directory = wide(cwd.as_os_str());
        // The application name is passed separately; the command line only
        // repeats it (quoted) as argv[0] followed by decimal handle values.
        let mut line = OsString::from("\"");
        line.push(copy.as_os_str());
        line.push("\" ");
        line.push(handoff.args().join(" "));
        let mut line = wide(&line);

        let mut size = 0usize;
        unsafe {
            let _ = InitializeProcThreadAttributeList(
                LPPROC_THREAD_ATTRIBUTE_LIST(std::ptr::null_mut()),
                1,
                0,
                &mut size,
            );
        }
        ensure!(size > 0, "InitializeProcThreadAttributeList size");
        let mut storage = vec![0u64; size.div_ceil(8)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut size) }
            .context("InitializeProcThreadAttributeList")?;
        struct List(LPPROC_THREAD_ATTRIBUTE_LIST);
        impl Drop for List {
            fn drop(&mut self) {
                unsafe { DeleteProcThreadAttributeList(self.0) };
            }
        }
        let _list = List(list);
        unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(inherit.as_ptr().cast()),
                std::mem::size_of_val(inherit),
                None,
                None,
            )
        }
        .context("UpdateProcThreadAttribute")?;

        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = list;
        let base = CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT;
        // Leave a kill-on-close job if allowed, so closing the window does
        // not also end the copy; stay in it when breakaway is not permitted.
        let mut last_error = None;
        for flags in [base | CREATE_BREAKAWAY_FROM_JOB, base] {
            let mut process = PROCESS_INFORMATION::default();
            let created = unsafe {
                CreateProcessW(
                    PCWSTR(application.as_ptr()),
                    PWSTR(line.as_mut_ptr()),
                    None,
                    None,
                    true,
                    flags,
                    None,
                    PCWSTR(directory.as_ptr()),
                    &startup.StartupInfo,
                    &mut process,
                )
            };
            match created {
                Ok(()) => {
                    unsafe {
                        let _ = CloseHandle(process.hThread);
                        let _ = CloseHandle(process.hProcess);
                    }
                    return Ok(());
                }
                Err(error) if is_win32(&error, ERROR_ACCESS_DENIED.0) => last_error = Some(error),
                Err(error) => return Err(anyhow!("CreateProcessW: {error}")),
            }
        }
        Err(anyhow!(
            "CreateProcessW: {}",
            last_error
                .map(|error| error.to_string())
                .unwrap_or_default()
        ))
    }

    // ----- hand-off copy side ------------------------------------------------

    pub(super) fn finish(handoff: Handoff) -> Result<()> {
        let exe = std::env::current_exe().context("current_exe")?;
        ensure!(
            is_handoff_copy(&exe, &std::env::temp_dir()),
            "not a cleanup copy in the temp folder"
        );
        let as_handle = |value: usize| Owned(HANDLE(value as *mut c_void));
        let process = as_handle(handoff.process);
        let launcher = as_handle(handoff.launcher);
        let folder = as_handle(handoff.folder);

        ensure!(
            unsafe { GetProcessId(process.0) } != 0,
            "the process handle is not valid"
        );
        let launcher_info = info(&launcher)?;
        ensure!(
            !is_dir(&launcher_info) && is_dir(&info(&folder)?),
            "unexpected file types"
        );
        ensure!(
            handoff_targets_match(&final_path(&launcher)?, &final_path(&folder)?),
            "launcher and folder do not match"
        );
        let before = stamp(&launcher_info);

        // Wait for the uninstaller window to close. No polling.
        ensure!(
            unsafe { WaitForSingleObject(process.0, INFINITE) } == WAIT_OBJECT_0,
            "waiting for the uninstaller failed"
        );
        drop(process);

        // Same file object as handed over; keep it if it changed since.
        ensure!(
            stamp(&info(&launcher)?) == before,
            "the launcher changed after the hand-off; keeping it"
        );
        let mut deleted = Err(anyhow!("not attempted"));
        for delay in DELETE_RETRY_MS {
            std::thread::sleep(Duration::from_millis(*delay));
            match mark_deleted(&launcher) {
                Ok(()) => {
                    deleted = Ok(());
                    break;
                }
                Err(error)
                    if is_win32(&error, ERROR_ACCESS_DENIED.0)
                        || is_win32(&error, ERROR_SHARING_VIOLATION.0) =>
                {
                    deleted = Err(anyhow!("{error}"));
                }
                Err(error) => {
                    deleted = Err(anyhow!("{error}"));
                    break;
                }
            }
        }
        deleted.context("deleting the launcher")?;
        // Closing the handle completes a classic (non-POSIX) delete.
        drop(launcher);

        // Only an empty folder: the file system refuses a non-empty one.
        match remove_folder(&folder) {
            Ok(()) => Ok(()),
            Err(error) if is_win32(&error, ERROR_DIR_NOT_EMPTY.0) => Ok(()),
            Err(error) => Err(anyhow!("removing the empty folder: {error}")),
        }
    }

    /// Delete the inherited folder. When it was handed over without DELETE
    /// access, reopen the same folder object through the handle (never by
    /// path); a working directory still closing there is retried briefly.
    fn remove_folder(folder: &Owned) -> windows::core::Result<()> {
        match mark_deleted(folder) {
            Err(error) if is_win32(&error, ERROR_ACCESS_DENIED.0) => {}
            other => return other,
        }
        let mut last = Err(windows::core::Error::from(HRESULT::from_win32(
            ERROR_ACCESS_DENIED.0,
        )));
        for delay in DELETE_RETRY_MS {
            std::thread::sleep(Duration::from_millis(*delay));
            let reopened = unsafe {
                ReOpenFile(
                    folder.0,
                    DELETE.0 | SYNCHRONIZE.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    FILE_FLAG_BACKUP_SEMANTICS,
                )
            }
            .map(Owned);
            match reopened {
                Ok(handle) => return mark_deleted(&handle),
                Err(error) if is_win32(&error, ERROR_SHARING_VIOLATION.0) => last = Err(error),
                Err(error) => return Err(error),
            }
        }
        last
    }
}

#[cfg(windows)]
fn posix_unlink_self(exe: &Path) -> anyhow::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_NORMAL,
        FILE_DISPOSITION_INFO_EX, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfoEx, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };

    let wide: Vec<u16> = exe
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let handle = CreateFileW(
            PCWSTR(wide.as_ptr()),
            DELETE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_NORMAL.0),
            None,
        )
        .map_err(|e| anyhow::anyhow!("CreateFileW: {e}"))?;
        let _ = GENERIC_READ; // silence unused

        let info = FILE_DISPOSITION_INFO_EX {
            Flags: windows::Win32::Storage::FileSystem::FILE_DISPOSITION_INFO_EX_FLAGS(
                FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0,
            ),
        };

        let res = SetFileInformationByHandle(
            handle,
            FileDispositionInfoEx,
            &info as *const _ as *const _,
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        );

        let _ = CloseHandle(handle);
        res.map_err(|e| anyhow::anyhow!("SetFileInformationByHandle: {e}"))?;
    }
    Ok(())
}

/// Rename `exe` to a unique name in its own folder, then queue that name for
/// deletion at restart. Returns where the file is afterwards.
#[cfg(windows)]
fn schedule_reboot_delete(exe: &Path) -> (PathBuf, anyhow::Result<()>) {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MOVE_FILE_FLAGS};

    let Some(folder) = exe.parent() else {
        return (exe.to_path_buf(), Err(anyhow::anyhow!("no parent folder")));
    };
    let queued = folder.join(reboot_delete_name(std::process::id(), now_nanos()));
    // No REPLACE_EXISTING: never overwrite anything at the new name.
    if let Err(e) = move_file(exe, Some(&queued), MOVE_FILE_FLAGS(0)) {
        return (
            exe.to_path_buf(),
            Err(e.context("renaming before restart delete")),
        );
    }
    match move_file(&queued, None, MOVEFILE_DELAY_UNTIL_REBOOT) {
        Ok(()) => (queued, Ok(())),
        // Put the original name back so the leftover is where it was.
        Err(e) => match move_file(&queued, Some(exe), MOVE_FILE_FLAGS(0)) {
            Ok(()) => (exe.to_path_buf(), Err(e)),
            Err(_) => (queued, Err(e)),
        },
    }
}

#[cfg(windows)]
fn move_file(
    from: &Path,
    to: Option<&Path>,
    flags: windows::Win32::Storage::FileSystem::MOVE_FILE_FLAGS,
) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::MoveFileExW;

    let wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let from = wide(from);
    let to = to.map(wide);
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            to.as_ref().map_or(PCWSTR::null(), |to| PCWSTR(to.as_ptr())),
            flags,
        )
    }
    .map_err(|e| anyhow::anyhow!("MoveFileExW: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_takes_only_three_distinct_nonzero_handle_values() {
        assert_eq!(
            Handoff::parse("100", "104", "108"),
            Some(Handoff {
                process: 100,
                launcher: 104,
                folder: 108
            })
        );
        for (process, launcher, folder) in [
            ("", "104", "108"),
            ("0", "104", "108"),
            ("-1", "104", "108"),
            ("+100", "104", "108"),
            ("0x64", "104", "108"),
            ("100", "100", "108"),
            ("100", "104", "104"),
            (r"C:\Users\A\codex-launcher.exe", "104", "108"),
            ("100", "104", "999999999999999999999999"),
        ] {
            assert_eq!(
                Handoff::parse(process, launcher, folder),
                None,
                "{process} {launcher} {folder}"
            );
        }
    }

    #[test]
    fn handoff_arguments_carry_no_paths() {
        let args = Handoff {
            process: 1,
            launcher: 2,
            folder: 3,
        }
        .args();
        assert_eq!(args, ["--finish-uninstall", "1", "2", "3"]);
        let parsed = Handoff::parse(&args[1], &args[2], &args[3]).unwrap();
        assert_eq!(parsed.args(), args);
    }

    #[test]
    fn only_a_copy_in_the_temp_folder_may_finish_an_uninstall() {
        let temp = std::env::temp_dir();
        let copy = temp.join(handoff_copy_name(42, 7, 0));
        assert!(is_handoff_copy(&copy, &temp));
        // The installed launcher, another name, or a copy elsewhere refuse.
        assert!(!is_handoff_copy(&temp.join(LAUNCHER_FILE_NAME), &temp));
        assert!(!is_handoff_copy(
            &temp.join("codex-windows-cn-uninstall-.exe"),
            &temp
        ));
        assert!(!is_handoff_copy(
            &temp.join("codex-windows-cn-uninstall-1.dll"),
            &temp
        ));
        let nested = temp.join("Codex 中文 100%");
        assert!(!is_handoff_copy(
            &nested.join(handoff_copy_name(42, 7, 0)),
            &temp
        ));
    }

    #[test]
    fn handoff_copy_names_differ_between_attempts() {
        assert_ne!(handoff_copy_name(1, 2, 0), handoff_copy_name(1, 2, 1));
        assert!(handoff_copy_name(1, 2, 0).starts_with(HANDOFF_COPY_PREFIX));
    }

    #[test]
    fn handoff_targets_are_the_launcher_inside_its_own_folder() {
        for folder in [
            r"\\?\C:\Users\A\AppData\Local\Programs\CodexWindowsCN",
            r"\\?\D:\Tools (x86)\Codex 中文助手",
            r"\\?\D:\100% 测试\A&B ^C",
            r"\\?\UNC\server\share\Codex",
        ] {
            let launcher = format!(r"{folder}\codex-launcher.exe");
            assert!(handoff_targets_match(&launcher, folder), "{folder}");
            assert!(
                handoff_targets_match(&launcher, &format!(r"{folder}\")),
                "{folder}"
            );
            assert!(handoff_targets_match(
                &launcher.replace("codex-launcher", "Codex-Launcher"),
                folder
            ));
        }
    }

    #[test]
    fn handoff_refuses_other_files_other_folders_and_drive_roots() {
        let folder = r"\\?\C:\Apps\Codex";
        for launcher in [
            r"\\?\C:\Apps\Codex\updater.json",
            r"\\?\C:\Apps\Codex\codex-launcher.exe.bak",
            r"\\?\C:\Apps\Codex\sub\codex-launcher.exe",
            r"\\?\C:\Apps\Codex2\codex-launcher.exe",
            r"\\?\C:\Apps\codex-launcher.exe",
            "codex-launcher.exe",
        ] {
            assert!(!handoff_targets_match(launcher, folder), "{launcher}");
        }
        assert!(!handoff_targets_match(
            r"\\?\C:\codex-launcher.exe",
            r"\\?\C:\"
        ));
    }
}
