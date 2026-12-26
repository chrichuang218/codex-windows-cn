//! Launch the desktop app chosen in the installer: the Windows-registered
//! package (official) or a managed portable copy. The saved `AppRuntime`
//! decides; nothing here prefers one source over the other, and a version
//! number alone never identifies which copy is running.

use crate::config::AppRuntime;
use crate::package_runtime::{self, OfficialPackage};
use crate::versions::AppKind;
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const OFFICIAL_MISSING: &str =
    "未找到 Windows 中的官方安装。请打开助手下载官方安装包重新安装，或交给 IT 安装，完成后重新检测";

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    /// Portable installs only: a concrete version directory under `versions`.
    pub version: Option<String>,
    pub switch_running: bool,
    /// The running instances the user agreed to close. A retry never closes
    /// an instance that appeared after the confirmation.
    pub confirmed_running: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOutcome {
    Launched {
        version: String,
        app_kind: AppKind,
    },
    Focused {
        version: String,
        app_kind: AppKind,
    },
    SwitchRequired {
        running_versions: Vec<String>,
        target_version: String,
    },
}

/// Same self-heal as the installer Launch button.
pub fn resolve_codex_exe(root: &Path, use_junction: bool) -> Option<PathBuf> {
    crate::codex_exe::latest_codex_exe(root, use_junction)
}

/// Identity of the process currently holding Codex's chromium ProcessSingleton.
#[derive(Debug, Clone)]
pub struct SingletonHolder {
    pub pid: u32,
    pub image_path: PathBuf,
}

/// Compute the userData path Codex's main process uses, mirroring the logic
/// in `bootstrap.js`:
///   1. `CODEX_ELECTRON_USER_DATA_PATH` env var (resolved absolute) if set,
///   2. otherwise `%APPDATA%\Codex` (production build flavor).
///
/// We don't reproduce the `agent` build-flavor branch — our launcher only
/// runs against the production desktop install.
pub fn codex_user_data_dir() -> Option<PathBuf> {
    if let Ok(v) = std::env::var("CODEX_ELECTRON_USER_DATA_PATH") {
        let v = v.trim();
        if !v.is_empty() {
            return Some(PathBuf::from(v));
        }
    }
    let appdata = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(appdata).join("Codex"))
}

/// Probe Codex's chromium ProcessSingleton. Looks for the hidden
/// message-only window with class `Chrome_MessageWindow` whose title equals
/// the userData path — that window is created by the lock-holding main
/// process on startup. Returns `None` if no responsive holder exists (in
/// which case spawning a fresh main is safe).
#[cfg(windows)]
pub fn find_singleton_holder(user_data_dir: &Path) -> Option<SingletonHolder> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, HWND_MESSAGE,
    };

    let class: Vec<u16> = "Chrome_MessageWindow"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let title: Vec<u16> = user_data_dir
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let hwnd = FindWindowExW(
            HWND_MESSAGE,
            windows::Win32::Foundation::HWND::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
        )
        .ok()?;
        if hwnd.0.is_null() {
            return None;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }

        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(h);
        if r.is_err() {
            return None;
        }
        Some(SingletonHolder {
            pid,
            image_path: PathBuf::from(String::from_utf16_lossy(&buf[..size as usize])),
        })
    }
}

#[cfg(not(windows))]
pub fn find_singleton_holder(_user_data_dir: &Path) -> Option<SingletonHolder> {
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Official,
    Portable(String),
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialStatus {
    pub version: String,
    pub product_name: &'static str,
    pub has_skydive: bool,
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    /// The saved choice, or `None` while the installer is showing.
    pub runtime: Option<AppRuntime>,
    /// Filled only for official installs and the installer.
    pub official: Option<OfficialStatus>,
    pub official_error: Option<String>,
    /// Portable versions of this install that are running. Always empty for
    /// official installs, which have no `versions` directory.
    pub running_versions: Vec<String>,
}

/// Portable installs never query the package registry here: the portable
/// workspace has no official state to show, and a registry failure must not
/// leak into it.
pub fn runtime_status(root: &Path, runtime: Option<AppRuntime>) -> RuntimeStatus {
    let versions_root = root.join("versions");
    if runtime == Some(AppRuntime::Portable) {
        let mut running_versions: Vec<_> = running_versions(&versions_root).into_iter().collect();
        running_versions.sort_unstable();
        return RuntimeStatus {
            runtime,
            official: None,
            official_error: None,
            running_versions,
        };
    }
    let (official, official_error) = match package_runtime::detect() {
        Ok(Some(package)) => {
            let running = desktop_processes(&versions_root, Some(&package))
                .iter()
                .any(|(_, source)| *source == Source::Official);
            (Some(official_status(&package, running)), None)
        }
        Ok(None) => (None, None),
        Err(error) => (
            None,
            Some(format!("无法确认 Windows 中的官方安装：{error:#}")),
        ),
    };
    RuntimeStatus {
        runtime,
        official,
        official_error,
        running_versions: Vec::new(),
    }
}

pub fn official_status(package: &OfficialPackage, running: bool) -> OfficialStatus {
    OfficialStatus {
        version: package.version.clone(),
        product_name: package.app_kind.display_name(),
        has_skydive: package.has_skydive,
        running,
    }
}

fn desktop_processes(
    versions_root: &Path,
    package: Option<&OfficialPackage>,
) -> Vec<(u32, Source)> {
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.is_err() {
        return Vec::new();
    }
    find_codex_pids()
        .into_iter()
        .filter_map(|pid| {
            let mut other = 0;
            unsafe { ProcessIdToSessionId(pid, &mut other) }.ok()?;
            if session != other {
                return None;
            }
            let image = process_image_path(pid)?;
            if package.is_some_and(|p| p.matches_process(pid, &image)) {
                return Some((pid, Source::Official));
            }
            running_version_from_process_path(versions_root, &image)
                .map(|v| (pid, Source::Portable(v)))
        })
        .collect()
}

#[derive(Debug)]
struct Target {
    source: Source,
    version: String,
    kind: AppKind,
    exe: PathBuf,
}

fn portable_target(root: &Path, use_junction: bool, version: Option<&str>) -> Result<Target> {
    let portable = crate::versions::resolve_launch_target(root, use_junction, version)
        .context("找不到可启动的便携版，请刷新版本列表或重新安装")?;
    Ok(Target {
        source: Source::Portable(portable.version.clone()),
        version: portable.version,
        kind: portable.app_kind,
        exe: portable.executable,
    })
}

fn official_target(package: &OfficialPackage) -> Target {
    Target {
        source: Source::Official,
        version: package.version.clone(),
        kind: package.app_kind,
        exe: package.executable.clone(),
    }
}

/// Resolve what the saved runtime is allowed to start. Official installs
/// never fall back to a portable copy, and portable installs never start the
/// registered package.
fn select_target(
    root: &Path,
    runtime: AppRuntime,
    use_junction: bool,
    request: &LaunchRequest,
    forward_args: &[String],
    official: impl FnOnce() -> Result<Option<OfficialPackage>>,
) -> Result<(Target, Option<OfficialPackage>)> {
    match runtime {
        AppRuntime::Portable => {
            let target = portable_target(root, use_junction, request.version.as_deref())?;
            // Only used to recognise a running official app as a conflict. A
            // registry failure must never block a portable launch.
            let package = official().unwrap_or_else(|error| {
                eprintln!("未能识别官方安装，仅按便携版和单实例占用检查冲突：{error:#}");
                None
            });
            Ok((target, package))
        }
        AppRuntime::Official => {
            anyhow::ensure!(
                request.version.is_none(),
                "官方安装方式不管理便携版本，请从概览启动"
            );
            anyhow::ensure!(
                forward_args.is_empty(),
                "官方安装方式不支持附加命令行参数，请从助手、开始菜单或桌面快捷方式启动"
            );
            let package = official()
                .context("无法确认 Windows 中的官方安装")?
                .context(OFFICIAL_MISSING)?;
            Ok((official_target(&package), Some(package)))
        }
    }
}

fn conflicts(
    processes: &[(u32, Source)],
    target: &Source,
    package: Option<&OfficialPackage>,
) -> Vec<String> {
    let mut others: Vec<_> = processes
        .iter()
        .filter(|(_, source)| source != target)
        .map(|(_, source)| match source {
            Source::Official => format!("官方版 {}", package.map_or("", |p| p.version.as_str())),
            Source::Portable(v) => format!("便携版 {v}"),
        })
        .collect();
    others.sort_unstable();
    others.dedup();
    others
}

/// Portable-only entry used by tests and the legacy installer launch path.
pub fn launch_version(
    root: &Path,
    use_current_junction: bool,
    requested_version: Option<&str>,
    switch_running: bool,
    forward_args: &[String],
) -> Result<LaunchOutcome> {
    let request = LaunchRequest {
        version: requested_version.map(str::to_owned),
        switch_running,
        ..Default::default()
    };
    launch_selected(
        root,
        AppRuntime::Portable,
        use_current_junction,
        &request,
        forward_args,
    )
}

/// The workspace, installer, desktop shortcut and `--launch-latest` share
/// this routing. `runtime` must come from the saved configuration.
pub fn launch_selected(
    root: &Path,
    runtime: AppRuntime,
    use_current_junction: bool,
    request: &LaunchRequest,
    forward_args: &[String],
) -> Result<LaunchOutcome> {
    let (target, package) = select_target(
        root,
        runtime,
        use_current_junction,
        request,
        forward_args,
        package_runtime::detect,
    )?;
    let package = package.as_ref();
    let versions_root = root.join("versions");
    let processes = desktop_processes(&versions_root, package);
    let current: HashSet<_> = processes
        .iter()
        .filter(|(_, source)| *source == target.source)
        .map(|(pid, _)| *pid)
        .collect();
    if forward_args.is_empty() && !current.is_empty() && focus_window(&current) {
        return Ok(LaunchOutcome::Focused {
            version: target.version,
            app_kind: target.kind,
        });
    }

    let others = conflicts(&processes, &target.source, package);
    if !others.is_empty() {
        let pending = LaunchOutcome::SwitchRequired {
            running_versions: others.clone(),
            target_version: target.version.clone(),
        };
        if !request.switch_running {
            return Ok(pending);
        }
        // A confirmation for a previous instance must not close another version.
        if let Some(confirmed) = &request.confirmed_running {
            anyhow::ensure!(confirmed == &others, "运行中的应用已变化，请重新确认切换");
        }
        let pids = processes
            .iter()
            .filter(|(_, source)| *source != target.source)
            .map(|(pid, _)| *pid)
            .collect();
        request_exit(&pids)?;
        // Electron may hide to tray on WM_CLOSE. The workspace keeps observing
        // the process and retries without close permission once it exits.
        return Ok(pending);
    }

    // An unknown singleton might be another assistant installation. Never
    // terminate it or silently hand the launch off to the wrong product.
    if let Some(holder) = codex_user_data_dir().and_then(|path| find_singleton_holder(&path)) {
        if !current.contains(&holder.pid) {
            anyhow::bail!(
                "另一份 ChatGPT 或 Codex 正在运行，请先退出再试。位置：{}",
                holder.image_path.display()
            );
        }
    }
    match &target.source {
        Source::Official => {
            let app = package.context(OFFICIAL_MISSING)?;
            let pid = app
                .activate()
                .context("Windows 无法打开官方版，请从开始菜单尝试启动")?;
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut first_seen = None;
            loop {
                let running = process_image_path(pid)
                    .is_some_and(|path| app.matches_process(pid, &path))
                    || desktop_processes(&versions_root, package)
                        .iter()
                        .any(|(_, source)| *source == Source::Official);
                if running {
                    if first_seen.get_or_insert_with(Instant::now).elapsed()
                        >= Duration::from_millis(300)
                    {
                        break;
                    }
                } else {
                    first_seen = None;
                }
                if Instant::now() >= deadline {
                    anyhow::bail!("未检测到官方版进程，请从开始菜单启动后重试");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Source::Portable(_) => {
            let mut child = launch_command(
                &target.exe,
                forward_args,
                std::env::var_os("CODEX_CLI_PATH"),
            )
            .spawn()
            .with_context(|| format!("无法启动便携版，请检查文件 {}", target.exe.display()))?;
            if current.is_empty() {
                wait_for_running_version(
                    &versions_root,
                    &target.version,
                    &mut child,
                    Duration::from_secs(5),
                )?;
            }
        }
    }
    if current.is_empty() {
        Ok(LaunchOutcome::Launched {
            version: target.version,
            app_kind: target.kind,
        })
    } else {
        // An activation request can restore a tray window asynchronously
        // without actually bringing it to the foreground.
        let deadline = Instant::now() + Duration::from_secs(4);
        while !focus_window(&current) {
            if Instant::now() >= deadline {
                anyhow::bail!("应用仍在运行，未能切到窗口。请从任务栏或系统托盘打开。");
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(LaunchOutcome::Focused {
            version: target.version,
            app_kind: target.kind,
        })
    }
}

fn launch_command(
    executable: &Path,
    args: &[String],
    cli_override: Option<std::ffi::OsString>,
) -> std::process::Command {
    let mut command = std::process::Command::new(executable);
    command.args(args);
    if let Some(directory) = executable.parent() {
        command.current_dir(directory);
        let bundled_cli = directory.join("resources").join("codex.exe");
        // Extracted MSIX apps have no package identity. An explicit CLI path
        // selects the bundled runtime instead of the package-only core startup.
        let cli = cli_override
            .filter(|value| !value.to_string_lossy().trim().is_empty())
            .or_else(|| {
                bundled_cli
                    .is_file()
                    .then_some(bundled_cli.into_os_string())
            });
        if let Some(cli) = cli {
            command.env("CODEX_CLI_PATH", cli);
        }
    }
    command
}

/// Case-insensitive `Path::starts_with` for Windows paths. `QueryFullProcessImageNameW`
/// and `current_exe()` may return paths with differing casing (e.g. `C:\Program Files\...`
/// vs `C:\PROGRA~1\...` — though we don't handle short names here, only case).
/// Lowercasing is sufficient for the common collision: `C:\Users\X\...` vs
/// `C:\users\x\...`.
fn path_starts_with_ci(path: &Path, prefix: &Path) -> bool {
    let p = path.to_string_lossy().to_lowercase();
    let pre = prefix.to_string_lossy().to_lowercase();
    // Match on path components, not raw substring — avoid `C:\foo` matching
    // `C:\foobar`. Append a separator to the prefix and check prefix-of, or
    // accept exact equality.
    if p == pre {
        return true;
    }
    let pre_sep = if pre.ends_with('\\') || pre.ends_with('/') {
        pre
    } else {
        format!("{pre}\\")
    };
    p.starts_with(&pre_sep)
}

/// PIDs of every Codex-named process whose image is under `versions_root`
/// (i.e. belongs to *this* install — main, renderers, GPU, utility, the
/// lowercase CLI helper at `resources/codex.exe`, etc.). Used by the
/// uninstaller to terminate only our processes, not foreign installs or
/// unrelated `codex.exe` binaries.
#[cfg(windows)]
pub fn find_our_codex_pids(versions_root: &Path) -> Vec<u32> {
    find_all_process_pids()
        .into_iter()
        .filter(|&pid| {
            process_image_path(pid)
                .map(|img| path_starts_with_ci(&img, versions_root))
                .unwrap_or(false)
        })
        .collect()
}

#[cfg(not(windows))]
pub fn find_our_codex_pids(_versions_root: &Path) -> Vec<u32> {
    Vec::new()
}

pub fn running_versions(versions_root: &Path) -> HashSet<String> {
    running_version_processes(versions_root)
        .map(|(_, version)| version)
        .collect()
}

fn running_version_processes(versions_root: &Path) -> impl Iterator<Item = (u32, String)> + '_ {
    find_codex_pids().into_iter().filter_map(move |pid| {
        let path = process_image_path(pid)?;
        let version = running_version_from_process_path(versions_root, &path)?;
        Some((pid, version))
    })
}

pub(crate) fn main_windows(pids: &HashSet<u32>) -> Vec<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
        GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW,
    };
    struct Search<'a> {
        pids: &'a HashSet<u32>,
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        let search = &mut *(data.0 as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        if search.pids.contains(&pid)
            && IsWindowVisible(window).as_bool()
            && GetWindow(window, GW_OWNER).is_err()
            && GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize == 0
        {
            search.windows.push(window);
        }
        true.into()
    }
    let mut search = Search {
        pids,
        windows: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut _ as isize));
    }
    search.windows
}

fn focus_window(pids: &HashSet<u32>) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, SetForegroundWindow, ShowWindowAsync, SW_RESTORE,
    };
    let Some(window) = main_windows(pids).first().copied() else {
        return false;
    };
    unsafe {
        if IsIconic(window).as_bool() && !ShowWindowAsync(window, SW_RESTORE).as_bool() {
            return false;
        }
        if GetForegroundWindow() != window {
            let _ = SetForegroundWindow(window);
        }
        GetForegroundWindow() == window && !IsIconic(window).as_bool()
    }
}

// A close-to-tray preference or an unsaved-work prompt must be respected.
pub(crate) fn request_exit(pids: &HashSet<u32>) -> Result<()> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let windows = main_windows(pids);
    for window in windows {
        unsafe { PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0)) }
            .context("无法请求关闭当前应用，请手动退出后重试")?;
    }
    Ok(())
}

fn running_version_from_process_path(versions_root: &Path, process_path: &Path) -> Option<String> {
    let root = std::fs::canonicalize(versions_root).ok()?;
    let process = std::fs::canonicalize(process_path).ok()?;
    let relative = process.strip_prefix(root).ok()?;
    let mut components = relative.components();
    let version = components.next()?.as_os_str().to_string_lossy();
    let executable = components
        .next()?
        .as_os_str()
        .to_string_lossy()
        .to_ascii_lowercase();
    if components.next().is_some() || !matches!(executable.as_str(), "codex.exe" | "chatgpt.exe") {
        return None;
    }
    crate::versions::is_version_name(&version).then(|| version.into_owned())
}

fn wait_for_running_version(
    versions_root: &Path,
    target_version: &str,
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut first_seen = None;
    loop {
        if running_versions(versions_root).contains(target_version) {
            let seen_at = first_seen.get_or_insert_with(Instant::now);
            if seen_at.elapsed() >= Duration::from_millis(300) {
                return Ok(());
            }
        } else {
            first_seen = None;
        }

        if let Some(status) = child.try_wait().context("checking launched process")? {
            anyhow::bail!("目标版本启动后立即退出（{status}）");
        }
        if Instant::now() >= deadline {
            anyhow::bail!("未检测到目标版本 {target_version} 正常运行");
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

/// Get the full image path for `pid`, or `None` if we can't query it.
#[cfg(windows)]
fn process_image_path(pid: u32) -> Option<PathBuf> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(h);
        if r.is_err() {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..size as usize],
        )))
    }
}

/// Walk the process table collecting PIDs of Codex or ChatGPT main processes.
/// Electron apps fork multiple processes (main + renderer + GPU + utility),
/// all typically sharing the same exe name — callers that intend to terminate
/// Codex should kill every PID returned here, not just the first.
///
/// We skip our own PID so a hypothetical rename of the launcher to Codex.exe
/// wouldn't self-match.
#[cfg(windows)]
pub fn find_codex_pids() -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let targets = ["codex.exe", "chatgpt.exe"];
    let current_pid = std::process::id();
    let mut pids = Vec::new();

    unsafe {
        let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(h) => h,
            Err(_) => return pids,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID != current_pid {
                    let end = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name =
                        String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
                    if targets.contains(&name.as_str()) {
                        pids.push(entry.th32ProcessID);
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    pids
}

#[cfg(not(windows))]
pub fn find_codex_pids() -> Vec<u32> {
    Vec::new()
}

#[cfg(not(windows))]
fn process_image_path(_pid: u32) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn find_all_process_pids() -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let current_pid = std::process::id();
    let mut pids = Vec::new();
    unsafe {
        let snapshot = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(handle) => handle,
            Err(_) => return pids,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID != current_pid {
                    pids.push(entry.th32ProcessID);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    pids
}

#[cfg(not(windows))]
fn find_all_process_pids() -> Vec<u32> {
    Vec::new()
}

/// Terminate every PID in `pids` and wait up to `wait_ms` total for each to
/// exit so file locks release before we try to delete the exes. Silently
/// skips PIDs that we can't open (already dead, access denied).
#[cfg(windows)]
pub fn terminate_pids(pids: &[u32], wait_ms: u32) {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };

    for &pid in pids {
        unsafe {
            let handle = match OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                Ok(h) => h,
                Err(_) => continue,
            };
            let _ = TerminateProcess(handle, 1);
            let wait_result = WaitForSingleObject(handle, wait_ms);
            if wait_result != WAIT_OBJECT_0 {
                eprintln!("warn: pid {pid} didn't exit within {wait_ms}ms");
            }
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
pub fn terminate_pids(_pids: &[u32], _wait_ms: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn official() -> OfficialPackage {
        OfficialPackage {
            version: "2.0.0".into(),
            executable: PathBuf::from(r"C:\WindowsApps\Example\app\ChatGPT.exe"),
            app_kind: AppKind::ChatGpt,
            full_name: "test_2.0.0_x64__demo".into(),
            aumid: "test_demo!Desktop".into(),
            has_skydive: true,
        }
    }

    fn fixture_root(name: &str, versions: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for version in versions {
            let dir = root.join("versions").join(version);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("ChatGPT.exe"), b"fixture").unwrap();
        }
        root
    }

    fn select(
        root: &Path,
        runtime: AppRuntime,
        version: Option<&str>,
        args: &[String],
        package: Result<Option<OfficialPackage>>,
    ) -> Result<(Target, Option<OfficialPackage>)> {
        let request = LaunchRequest {
            version: version.map(str::to_owned),
            ..Default::default()
        };
        select_target(root, runtime, false, &request, args, || package)
    }

    #[test]
    fn portable_runtime_never_starts_the_registered_package() {
        let root = fixture_root("portable-only", &["1.0.0", "2.0.0", "3.0.0"]);
        // Same version number as the newest portable copy, to make sure the
        // source rather than the version decides.
        let mut package = official();
        package.version = "3.0.0".into();
        let (latest, _) =
            select(&root, AppRuntime::Portable, None, &[], Ok(Some(package))).unwrap();
        assert_eq!(latest.source, Source::Portable("3.0.0".into()));
        assert!(latest.exe.starts_with(&root));
        for version in ["1.0.0", "2.0.0"] {
            let (historical, _) = select(
                &root,
                AppRuntime::Portable,
                Some(version),
                &[],
                Ok(Some(official())),
            )
            .unwrap();
            assert_eq!(historical.source, Source::Portable(version.into()));
            assert!(historical.exe.starts_with(&root));
        }
        assert!(select(
            &root,
            AppRuntime::Portable,
            Some("0.9.0"),
            &[],
            Ok(Some(official()))
        )
        .is_err());
        assert!(!root.join("versions/current").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn portable_launch_survives_an_official_detection_failure() {
        let root = fixture_root("portable-detect-error", &["1.0.0"]);
        let (target, package) = select(
            &root,
            AppRuntime::Portable,
            None,
            &[],
            Err(anyhow::anyhow!("PackageManager unavailable")),
        )
        .unwrap();
        assert_eq!(target.source, Source::Portable("1.0.0".into()));
        assert!(package.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn official_runtime_uses_only_the_registered_package() {
        // Even with portable copies present the official choice never reads
        // them, and a missing package is an error instead of a fallback.
        let root = fixture_root("official-only", &["9.0.0"]);
        let (target, _) =
            select(&root, AppRuntime::Official, None, &[], Ok(Some(official()))).unwrap();
        assert_eq!(target.source, Source::Official);
        assert_eq!(target.version, "2.0.0");
        assert!(!target.exe.starts_with(&root));

        // Missing is an error, never a portable fallback, and it points to
        // the assistant's own download or IT instead of the Store.
        let missing = select(&root, AppRuntime::Official, None, &[], Ok(None)).unwrap_err();
        let missing = format!("{missing:#}");
        assert!(missing.contains("下载官方安装包"), "{missing}");
        assert!(missing.contains("IT"), "{missing}");
        assert!(!missing.contains("Microsoft Store"), "{missing}");
        assert!(!missing.contains("便携"), "{missing}");
        let broken = select(
            &root,
            AppRuntime::Official,
            None,
            &[],
            Err(anyhow::anyhow!("PackageManager unavailable")),
        )
        .unwrap_err();
        assert!(format!("{broken:#}").contains("无法确认"));
        assert!(select(
            &root,
            AppRuntime::Official,
            Some("9.0.0"),
            &[],
            Ok(Some(official()))
        )
        .is_err());
        assert!(select(
            &root,
            AppRuntime::Official,
            None,
            &["--flag".to_string()],
            Ok(Some(official()))
        )
        .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn official_runtime_needs_no_portable_tree() {
        let root =
            std::env::temp_dir().join(format!("codex-official-empty-{}", std::process::id()));
        let (target, _) =
            select(&root, AppRuntime::Official, None, &[], Ok(Some(official()))).unwrap();
        assert_eq!(target.source, Source::Official);
        assert!(!root.exists());
    }

    #[test]
    fn equal_versions_from_different_sources_require_a_switch() {
        let package = official();
        let portable = Source::Portable(package.version.clone());
        let running = [(1, portable.clone()), (2, portable.clone())];
        assert_eq!(
            conflicts(&running, &Source::Official, Some(&package)),
            ["便携版 2.0.0"]
        );
        assert!(conflicts(&running, &portable, Some(&package)).is_empty());
        assert_eq!(
            conflicts(&[(3, Source::Official)], &portable, Some(&package)),
            ["官方版 2.0.0"]
        );
    }

    #[test]
    #[ignore = "Requires the official desktop app running in this Windows session"]
    fn detect_real_official_window() {
        let root = std::env::current_dir().unwrap();
        let start = Instant::now();
        let status = runtime_status(&root, Some(AppRuntime::Official));
        println!(
            "probe {:?}: {}",
            start.elapsed(),
            serde_json::to_string(&status).unwrap()
        );
        assert!(status.official.unwrap().running);
        assert!(status.running_versions.is_empty());
    }

    #[test]
    fn portable_launch_uses_its_own_cli_and_preserves_explicit_override() {
        use std::ffi::{OsStr, OsString};

        let root = std::env::temp_dir().join(format!("codex-portable-cli-{}", std::process::id()));
        std::fs::create_dir_all(root.join("resources")).unwrap();
        let executable = root.join("ChatGPT.exe");
        let bundled = root.join("resources").join("codex.exe");
        let args = vec!["--user-data-dir=test profile".to_owned()];
        let cli_env = |command: &std::process::Command| {
            command
                .get_envs()
                .find(|(key, _)| *key == "CODEX_CLI_PATH")
                .and_then(|(_, value)| value.map(OsStr::to_os_string))
        };

        let missing = super::launch_command(&executable, &args, None);
        assert_eq!(cli_env(&missing), None);
        std::fs::write(&bundled, b"cli fixture").unwrap();
        for inherited in [None, Some(OsString::from("   "))] {
            let command = super::launch_command(&executable, &args, inherited);
            assert_eq!(cli_env(&command), Some(bundled.clone().into_os_string()));
            assert_eq!(command.get_program(), executable.as_os_str());
            assert_eq!(command.get_current_dir(), Some(root.as_path()));
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                vec![OsStr::new(&args[0])]
            );
        }
        let explicit = OsString::from("C:/custom CLI/codex.exe");
        let command = super::launch_command(&executable, &args, Some(explicit.clone()));
        assert_eq!(cli_env(&command), Some(explicit));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn running_version_counts_only_root_entrypoints() {
        let root = std::env::temp_dir().join(format!(
            "codex-windows-cn-running-version-{}",
            std::process::id()
        ));
        let versions = root.join("versions");
        let version = versions.join("26.707.3748.0");
        let resources = version.join("resources");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&resources).expect("create process fixture");
        let main = version.join("ChatGPT.exe");
        let helper = resources.join("codex.exe");
        std::fs::write(&main, b"main").expect("write main fixture");
        std::fs::write(&helper, b"helper").expect("write helper fixture");

        assert_eq!(
            running_version_from_process_path(&versions, &main).as_deref(),
            Some("26.707.3748.0")
        );
        assert_eq!(running_version_from_process_path(&versions, &helper), None);

        let _ = std::fs::remove_dir_all(root);
    }
}
