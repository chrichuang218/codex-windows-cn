#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use codex_windows_cn::{
    app_exit::Act,
    bridge::{
        self, AppStatus, BridgeInstallMode, DesktopShortcutActionResult, InstallEvent,
        InstallRequest, InstallStart, InstallerDefaults, LaunchInstalledRequest, LaunchRequest,
        LauncherUpdateAction, LauncherUpdateActionResult, LauncherUpdateStart,
        LauncherUpdateStatus, ProxyLaunchResult, ProxyLaunchStatus, UninstallConfirmation,
        UninstallEvent, UninstallStart, UninstallStatus, UpdateAction, UpdateActionResult,
        UpdateStart, UpdateStatus, VersionActionResult, VersionInventory, VersionSettingsRequest,
    },
    browser_connection, cleanup,
    config::{AppRuntime, Config, InstallMode},
    dialogs, elevate,
    elevated_progress::{ProgressReader, ProgressWriter},
    installer, launcher_update, mode,
    official_exit::{OfficialExit, Reopened},
    official_install, official_location, official_package,
    package_in_use::{self, Step},
    package_runtime, package_service, path_dialog, proxy, registry, safety, switch_permit,
    uninstall, updater, versions,
    window_size::{self, Size, WindowSizeInput},
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, OnceLock,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager};
#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
#[cfg(windows)]
use windows::Win32::System::Threading::CreateMutexW;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

static INSTALL_EVENT: OnceLock<Mutex<Option<InstallEvent>>> = OnceLock::new();
static INSTALL_CANCEL: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
static UPDATE_EVENT: OnceLock<Mutex<Option<bridge::UpdateEvent>>> = OnceLock::new();
static LAUNCHER_UPDATE_EVENT: OnceLock<Mutex<Option<bridge::LauncherUpdateEvent>>> =
    OnceLock::new();
static LAUNCHER_RESTART_EXE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static UNINSTALL_EVENT: OnceLock<Mutex<Option<UninstallEvent>>> = OnceLock::new();
static RUNTIME_CONFIG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
/// Latest package job event and the folder the job worked in.
static OFFICIAL_PACKAGE_EVENT: OnceLock<Mutex<Option<(PathBuf, official_install::PackageEvent)>>> =
    OnceLock::new();
static OFFICIAL_PACKAGE_CANCEL: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
/// The administrator install in progress: where its cancel marker goes, and
/// its latest progress (for example the programs it waits for).
static OFFICIAL_DEPLOY: OnceLock<Mutex<Option<OfficialDeployState>>> = OnceLock::new();
static OFFICIAL_CHOSEN_ROOTS: OnceLock<Mutex<Vec<ChosenRoot>>> = OnceLock::new();

#[cfg(windows)]
struct SingleInstanceGuard(HANDLE);

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn install_event_state() -> &'static Mutex<Option<InstallEvent>> {
    INSTALL_EVENT.get_or_init(|| Mutex::new(None))
}

fn install_cancel_state() -> &'static Mutex<Option<Arc<AtomicBool>>> {
    INSTALL_CANCEL.get_or_init(|| Mutex::new(None))
}

fn update_event_state() -> &'static Mutex<Option<bridge::UpdateEvent>> {
    UPDATE_EVENT.get_or_init(|| Mutex::new(None))
}

fn launcher_update_event_state() -> &'static Mutex<Option<bridge::LauncherUpdateEvent>> {
    LAUNCHER_UPDATE_EVENT.get_or_init(|| Mutex::new(None))
}

fn uninstall_event_state() -> &'static Mutex<Option<UninstallEvent>> {
    UNINSTALL_EVENT.get_or_init(|| Mutex::new(None))
}

fn official_package_event_state(
) -> &'static Mutex<Option<(PathBuf, official_install::PackageEvent)>> {
    OFFICIAL_PACKAGE_EVENT.get_or_init(|| Mutex::new(None))
}

fn official_deploy_state() -> &'static Mutex<Option<OfficialDeployState>> {
    OFFICIAL_DEPLOY.get_or_init(|| Mutex::new(None))
}

fn official_package_cancel_state() -> &'static Mutex<Option<Arc<AtomicBool>>> {
    OFFICIAL_PACKAGE_CANCEL.get_or_init(|| Mutex::new(None))
}

fn runtime_config_lock() -> &'static Mutex<()> {
    RUNTIME_CONFIG_LOCK.get_or_init(|| Mutex::new(()))
}

fn lock_runtime_config() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    runtime_config_lock()
        .lock()
        .map_err(|_| "配置状态锁已损坏，请重启中文助手".to_string())
}

fn publish_install_event(app: &tauri::AppHandle, event: InstallEvent) {
    if let Ok(mut current) = install_event_state().lock() {
        *current = Some(event.clone());
    }
    let _ = app.emit("install://event", event);
}

fn publish_update_event(app: &tauri::AppHandle, event: bridge::UpdateEvent) {
    if let Ok(mut current) = update_event_state().lock() {
        *current = Some(event.clone());
    }
    let _ = app.emit("update://event", event);
}

fn publish_official_package_event(
    app: &tauri::AppHandle,
    root: &Path,
    event: official_install::PackageEvent,
) {
    if let Ok(mut current) = official_package_event_state().lock() {
        *current = Some((root.to_path_buf(), event.clone()));
    }
    let _ = app.emit("official-package://event", event);
}

fn publish_uninstall_event(app: &tauri::AppHandle, event: UninstallEvent) {
    if let Ok(mut current) = uninstall_event_state().lock() {
        *current = Some(event.clone());
    }
    let _ = app.emit("uninstall://event", event);
}

#[tauri::command]
fn app_status() -> AppStatus {
    bridge::app_status()
}

#[tauri::command]
fn installer_defaults() -> InstallerDefaults {
    bridge::installer_defaults()
}

#[tauri::command]
fn start_install(app: tauri::AppHandle, request: InstallRequest) -> Result<InstallStart, String> {
    let options = bridge::install_options_from_request(request.clone())?;
    // Completion events describe this target, not the installer's folder.
    let target = options.root.clone();
    let needs_elevation =
        matches!(request.mode, BridgeInstallMode::System) && !elevate::is_elevated();

    if let Ok(mut current) = install_event_state().lock() {
        *current = None;
    }

    if needs_elevation {
        let (request_path, result_path) = write_elevated_install_request(&request)?;
        if let Ok(mut current) = install_cancel_state().lock() {
            *current = None;
        }
        publish_install_event(
            &app,
            bridge::install_event_from_msg(installer::InstallMsg::Phase {
                phase: "Elevating".into(),
                detail: "请在 Windows 提示中允许管理员权限。".into(),
            }),
        );
        std::thread::spawn(move || {
            let result = run_elevated_task_with_progress(
                &format!(
                    "--install-system {} {}",
                    quote_cli_path(&request_path),
                    quote_cli_path(&result_path)
                ),
                &result_path,
                "系统安装",
                |msg| publish_install_event(&app, bridge::install_event_for_root(&target, msg)),
            );
            let _ = std::fs::remove_file(&request_path);
            let _ = std::fs::remove_file(&result_path);
            let event = match result {
                Ok(version) => {
                    bridge::install_event_for_root(&target, installer::InstallMsg::Done { version })
                }
                Err(message) => {
                    bridge::install_event_from_msg(installer::InstallMsg::Error(message))
                }
            };
            publish_install_event(&app, event);
        });
        return Ok(InstallStart {
            accepted: true,
            cancellable: false,
        });
    }

    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut current) = install_cancel_state().lock() {
        *current = Some(cancel.clone());
    }

    std::thread::spawn(move || {
        installer::run_cancellable(options, cancel, move |msg| {
            let event = bridge::install_event_for_root(&target, msg);
            publish_install_event(&app, event);
        });
        if let Ok(mut current) = install_cancel_state().lock() {
            *current = None;
        }
    });

    Ok(InstallStart {
        accepted: true,
        cancellable: true,
    })
}

/// The official runtime needs a package Windows already registered. Setup only
/// installs the assistant beside it, in the folder chosen in the wizard;
/// nothing is downloaded or extracted.
#[tauri::command]
fn start_official_setup(
    app: tauri::AppHandle,
    request: bridge::OfficialSetupRequest,
) -> Result<InstallStart, String> {
    let root = official_root(request.root.as_deref())?;
    if let Ok(mut current) = install_event_state().lock() {
        *current = None;
    }
    if let Ok(mut current) = install_cancel_state().lock() {
        *current = None;
    }
    std::thread::spawn(move || {
        let report = |msg| {
            publish_install_event(&app, bridge::install_event_from_msg(msg));
            Ok(())
        };
        let result = (|| -> Result<installer::OfficialSetupReport, String> {
            let _ = report(installer::InstallMsg::Phase {
                phase: "Detecting".into(),
                detail: "正在读取 Windows 应用注册信息。".into(),
            });
            let package = package_runtime::detect()
                .map_err(|cause| format!("无法确认 Windows 中的官方安装：{cause:#}"))?
                .ok_or_else(|| bridge::OFFICIAL_NOT_REGISTERED.to_string())?;
            if root.chosen {
                prepare_chosen_root(&root.path)?;
            }
            let options = bridge::official_setup_options(root.path.clone(), &request);
            installer::setup_official(&options, &package.version, &report)
                .map_err(|cause| format!("{cause:#}"))
        })();
        let event = match result {
            Ok(report) => {
                if root.chosen {
                    release_other_chosen_roots(&root.path);
                }
                bridge::official_setup_done_event(report)
            }
            Err(message) => bridge::install_event_from_msg(installer::InstallMsg::Error(message)),
        };
        publish_install_event(&app, event);
    });
    Ok(InstallStart {
        accepted: true,
        cancellable: false,
    })
}

/// File picker for the portable installer's local MSIX option.
#[tauri::command]
async fn pick_local_msix() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        path_dialog::pick_msix_file()
            .map(|path| path.map(|path| path.to_string_lossy().into_owned()))
            .map_err(|cause| format!("无法打开文件选择窗口：{cause:#}"))
    })
    .await
    .map_err(|cause| format!("文件选择任务失败：{cause}"))?
}

/// Check a folder typed in the wizard. Returns it as the assistant will use
/// it; nothing is created or written.
#[tauri::command]
async fn check_official_root_path(root: String) -> Result<bridge::OfficialRootChoice, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (path, existing) = installer::resolve_official_root(&root, &official_root_policy())
            .map_err(|cause| format!("{cause:#}"))?;
        let is_default = installer::official_assistant_root()
            .is_ok_and(|default| official_location::same(&default, &path));
        Ok(bridge::OfficialRootChoice {
            root: path.to_string_lossy().into_owned(),
            is_default,
            existing: existing.is_some(),
        })
    })
    .await
    .map_err(|cause| format!("检查助手安装位置任务失败：{cause}"))?
}

/// Windows folder dialog for the assistant's location, opened at the folder
/// currently typed (or its nearest existing parent).
#[tauri::command]
async fn pick_official_root(current: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let start = current
            .as_deref()
            .and_then(|text| official_location::parse(text).ok())
            .and_then(|path| {
                path.ancestors()
                    .find(|dir| dir.is_dir())
                    .map(Path::to_path_buf)
            });
        let picked = path_dialog::pick_folder(start.as_deref(), "选择助手安装位置")
            .map_err(|cause| format!("无法打开文件夹选择窗口：{cause:#}"))?;
        Ok(picked.map(|dir| {
            installer::suggest_official_root(&dir)
                .to_string_lossy()
                .into_owned()
        }))
    })
    .await
    .map_err(|cause| format!("文件夹选择任务失败：{cause}"))?
}

/// The folder an official command works in.
struct OfficialRoot {
    path: PathBuf,
    /// Chosen in the installer wizard, not the running assistant's own folder.
    chosen: bool,
}

/// An installed official assistant always works in its own folder, whatever
/// the window sent. The installer works in the folder chosen in the wizard,
/// checked again on every call; without one nothing is read or written, so
/// the default folder is never used behind the user's back.
fn official_root(requested: Option<&str>) -> Result<OfficialRoot, String> {
    let here = mode::install_root().map_err(|cause| format!("无法读取助手所在目录：{cause:#}"))?;
    if let Ok(cfg) = Config::load_runtime(&here) {
        return match cfg.runtime {
            AppRuntime::Official => Ok(OfficialRoot {
                path: here,
                chosen: false,
            }),
            AppRuntime::Portable => Err("便携版安装不使用官方安装包".into()),
        };
    }
    let text = requested
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "请先选择助手安装位置".to_string())?;
    let (path, _) = installer::resolve_official_root(text, &official_root_policy())
        .map_err(|cause| format!("{cause:#}"))?;
    Ok(OfficialRoot { path, chosen: true })
}

fn official_root_policy() -> installer::OfficialRootPolicy {
    let default_root = installer::official_assistant_root().unwrap_or_default();
    safety::official_root_policy(default_root, elevate::is_elevated())
}

/// A folder the wizard wrote into during this run, with the folders it
/// created for it.
struct ChosenRoot {
    path: PathBuf,
    created: Vec<PathBuf>,
}

fn official_chosen_roots() -> &'static Mutex<Vec<ChosenRoot>> {
    OFFICIAL_CHOSEN_ROOTS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Create the wizard's folder if needed and check that it can be written
/// without administrator rights; remember it so it can be cleaned up if the
/// user finishes setup somewhere else.
fn prepare_chosen_root(root: &Path) -> Result<(), String> {
    let created =
        installer::ensure_official_root_writable(root).map_err(|cause| format!("{cause:#}"))?;
    if let Ok(mut roots) = official_chosen_roots().lock() {
        match roots
            .iter_mut()
            .find(|known| official_location::same(&known.path, root))
        {
            Some(known) => known.created.extend(created),
            None => roots.push(ChosenRoot {
                path: root.to_path_buf(),
                created,
            }),
        }
    }
    Ok(())
}

/// Setup finished in `kept`: the other folders chosen during this run lose
/// the packages and empty folders the assistant left there.
fn release_other_chosen_roots(kept: &Path) {
    let Ok(mut roots) = official_chosen_roots().lock() else {
        return;
    };
    for known in roots.drain(..) {
        if !official_location::same(&known.path, kept) {
            installer::release_official_root(&known.path, &known.created);
        }
    }
}

// -- Official package: download or take over, verify, hand to Windows -----

/// Windows side of [`official_install::PackageEnv`].
struct WindowsPackageEnv;

impl official_install::PackageEnv for WindowsPackageEnv {
    fn registered(&self) -> anyhow::Result<Option<String>> {
        Ok(package_runtime::detect()?.map(|package| package.version))
    }

    fn architectures(&self) -> &'static [&'static str] {
        official_package::platform_architectures()
    }

    fn signature(&self) -> &dyn official_package::SignatureCheck {
        &official_package::WindowsTrust
    }

    fn download(
        &self,
        dir: &Path,
        accept: &dyn Fn(&str) -> anyhow::Result<()>,
        progress: &mut dyn FnMut(u64, Option<u64>) -> anyhow::Result<()>,
    ) -> anyhow::Result<PathBuf> {
        codex_windows_cn::store::download_latest_if(
            codex_windows_cn::store::PRODUCT_ID_CODEX,
            dir,
            accept,
            progress,
        )
        .map(|result| result.msix_path)
    }

    fn app_installer_available(&self) -> bool {
        official_package::app_installer_available().unwrap_or(false)
    }

    fn can_elevate(&self) -> bool {
        official_package::can_elevate_same_user()
    }

    fn launch_app_installer(&self, path: &Path) -> Result<(), u32> {
        official_package::launch_app_installer(path).map_err(|error| error.code().0 as u32)
    }

    fn deploy_elevated(
        &self,
        package: &official_package::VerifiedPackage,
    ) -> Result<official_install::ElevatedDeploy, String> {
        run_official_deploy(package)
    }

    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Frees the job slot when the worker ends, and reports a failure instead of
/// leaving the window on "working" if it ended by panicking.
struct OfficialPackageJob(tauri::AppHandle, PathBuf);

impl Drop for OfficialPackageJob {
    fn drop(&mut self) {
        if std::thread::panicking() {
            publish_official_package_event(
                &self.0,
                &self.1,
                official_install::PackageEvent::failed(
                    "处理安装包时出现内部错误，没有安装任何内容，请重试".into(),
                    None,
                ),
            );
        }
        if let Ok(mut current) = official_package_cancel_state().lock() {
            *current = None;
        }
    }
}

fn official_package_job_running() -> bool {
    official_package_cancel_state()
        .lock()
        .map(|current| current.is_some())
        .unwrap_or(true)
}

/// Download from Microsoft or take over a picked file, then verify it.
/// Nothing is installed; the result is a verified file waiting for the user.
#[tauri::command]
fn start_official_package(
    app: tauri::AppHandle,
    source: official_install::PackageSource,
    root: Option<String>,
) -> Result<bool, String> {
    let root = official_root(root.as_deref())?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut current = official_package_cancel_state()
            .lock()
            .map_err(|_| "安装包任务状态已损坏，请重启中文助手".to_string())?;
        if current.is_some() {
            return Err("正在处理安装包，请等它完成或先取消".into());
        }
        *current = Some(cancel.clone());
    }
    // The wizard's folder may not exist yet; it is created (and checked to
    // be writable without administrator rights) before anything is saved.
    let prepared = if root.chosen {
        prepare_chosen_root(&root.path)
    } else {
        installer::check_official_root(&root.path)
            .map(|_| ())
            .map_err(|cause| format!("{cause:#}"))
    };
    if let Err(message) = prepared {
        if let Ok(mut current) = official_package_cancel_state().lock() {
            *current = None;
        }
        return Err(message);
    }
    let root = root.path;
    publish_official_package_event(
        &app,
        &root,
        official_install::PackageEvent::working(
            official_install::PackagePhase::Checking,
            "正在读取 Windows 中的版本",
        ),
    );
    std::thread::spawn(move || {
        let _job = OfficialPackageJob(app.clone(), root.clone());
        let last =
            official_install::prepare(&root, &source, &WindowsPackageEnv, &cancel, &mut |event| {
                publish_official_package_event(&app, &root, event)
            });
        publish_official_package_event(&app, &root, last);
    });
    Ok(true)
}

/// Latest job event for this folder, or a verified package left there from
/// an earlier run. A finished "ready" event is recomputed so it never
/// outlives the file or a registration that has since caught up; an event
/// from a job in another folder the wizard chose earlier is never shown.
#[tauri::command]
async fn official_package_status(
    root: Option<String>,
) -> Result<Option<official_install::PackageEvent>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = official_root(root.as_deref())?.path;
        let current = official_package_event_state()
            .lock()
            .ok()
            .and_then(|current| current.clone());
        if let Some((event_root, event)) = current {
            if official_location::same(&event_root, &root)
                && event.kind != official_install::PackageEventKind::Ready
            {
                return Ok(Some(event));
            }
        }
        Ok(official_install::cached_status(&root, &WindowsPackageEnv))
    })
    .await
    .map_err(|cause| format!("读取安装包状态失败：{cause}"))?
}

/// After Windows reports the installed version: remove the assistant's own
/// packages that are not newer. Never runs as part of reading the status.
#[tauri::command]
async fn forget_installed_official_packages(root: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = official_root(root.as_deref())?.path;
        official_install::forget_installed(&root, &WindowsPackageEnv);
        Ok(())
    })
    .await
    .map_err(|cause| format!("清理安装包失败：{cause}"))?
}

#[tauri::command]
fn cancel_official_package() -> Result<bool, String> {
    let Some(cancel) = official_package_cancel_state()
        .lock()
        .ok()
        .and_then(|current| current.clone())
    else {
        return Ok(false);
    };
    cancel.store(true, Ordering::SeqCst);
    Ok(true)
}

/// Hand the verified package to Windows on the user's explicit request.
/// Whether it took effect is confirmed afterwards from the registration.
#[tauri::command]
async fn install_official_package(
    method: official_package::InstallMethod,
    root: Option<String>,
) -> Result<official_install::InstallResult, String> {
    if official_package_job_running() {
        return Err("正在处理安装包，请等它完成后再安装".into());
    }
    if let Ok(mut current) = official_package_event_state().lock() {
        *current = None;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let root = official_root(root.as_deref())?.path;
        Ok(official_install::install(&root, method, &WindowsPackageEnv))
    })
    .await
    .map_err(|cause| format!("安装任务失败：{cause}"))?
}

/// Folder with the verified file and its receipt, for handing over to IT.
#[tauri::command]
fn open_official_package_folder(root: Option<String>) -> Result<(), String> {
    let root = official_root(root.as_deref())?.path;
    let dir = official_package::cache_dir(&root);
    if !dir.is_dir() {
        return Err("还没有已校验的安装包".into());
    }
    shell_open(&dir.to_string_lossy(), "无法打开安装包所在文件夹")
}

/// The running administrator install, as this window knows it.
struct OfficialDeployState {
    /// Decides between "cancel" and "switch"; see `switch_permit`.
    permit: PathBuf,
    progress: Option<OfficialInstallProgress>,
    /// The cancel won: nothing will be installed.
    cancelled: bool,
    /// The user chose not to wait for ChatGPT's work or its question.
    may_interrupt: bool,
    /// ChatGPT was asked to close or ended, and has to be opened again.
    app_touched: bool,
    /// The user closed the window meanwhile: quit once all is given back.
    quit: Option<tauri::AppHandle>,
}

/// What the administrator install is doing, for the window to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct OfficialInstallProgress {
    /// `checking`, `preparing`, `waiting`, `closing`, `releasing`,
    /// `installing` or `restoring`.
    step: &'static str,
    /// While closing ChatGPT: why it waits for the user. `busy`: it works on
    /// something; `window`: it asks something; `stuck`: it cannot be ended.
    hold: Option<&'static str>,
    /// The switch has not begun, as far as this window knows. Whether a
    /// cancel is in time is only decided by its answer.
    cancellable: bool,
    message: String,
    cancelling: bool,
}

/// Show `step` in the window. A cancel that won stays visible.
fn show_official_deploy_step(step: Step, message: String) {
    if let Ok(mut current) = official_deploy_state().lock() {
        if let Some(state) = current.as_mut() {
            state.show(step, None, message);
        }
    }
}

impl OfficialDeployState {
    fn show(&mut self, step: Step, hold: Option<&'static str>, message: String) {
        self.progress = Some(OfficialInstallProgress {
            step: match step {
                Step::Waiting { .. } => "waiting",
                step => step.name(),
            },
            hold,
            cancellable: step.cancellable(),
            message,
            cancelling: self.cancelled && step.cancellable(),
        });
    }

    /// `true`: nothing will be installed. `false`: the switch has begun, or
    /// Windows still asks for permission and "no" is the way to cancel.
    fn cancel(&mut self) -> std::io::Result<bool> {
        let Some(progress) = self.progress.as_mut() else {
            return Ok(false);
        };
        if self.cancelled {
            return Ok(true);
        }
        if !progress.cancellable {
            return Ok(false);
        }
        self.cancelled = switch_permit::withdraw(&self.permit)?;
        progress.cancelling = self.cancelled;
        progress.cancellable = self.cancelled;
        Ok(self.cancelled)
    }
}

fn deploy_permit_path(request_path: &Path) -> PathBuf {
    request_path.with_extension("permit")
}

/// Clears the progress and the permit when the install ends. If the user
/// closed the window meanwhile, the assistant quits now.
struct OfficialDeployGuard(PathBuf);

impl Drop for OfficialDeployGuard {
    fn drop(&mut self) {
        let ended = official_deploy_state()
            .lock()
            .ok()
            .and_then(|mut current| current.take());
        let _ = std::fs::remove_file(&self.0);
        if let Some(app) = ended.and_then(|state| state.quit) {
            app.exit(0);
        }
    }
}

/// One look at the official app while it has to quit, and what follows from
/// it. The decision and the act happen under the same lock as a cancel, so
/// that nothing more is closed or ended once "cancelled" was answered.
fn close_official_app(exit: &mut OfficialExit) {
    let may_interrupt = match official_deploy_state().lock() {
        Ok(current) => match current.as_ref() {
            Some(state) if !state.cancelled => state.may_interrupt,
            _ => return,
        },
        Err(_) => return,
    };
    let (view, act) = exit.look(may_interrupt);
    let Ok(mut current) = official_deploy_state().lock() else {
        return;
    };
    let Some(state) = current.as_mut().filter(|state| !state.cancelled) else {
        return;
    };
    state.app_touched |= act != Act::Nothing;
    exit.act(act);
    let message = view.message(exit.product());
    state.show(Step::Closing, view.hold(), message);
}

/// The window is being closed while ChatGPT is closed or the switch runs.
/// `true`: finish and give everything back first, then quit.
fn finish_official_deploy_first(app: &tauri::AppHandle) -> bool {
    let Ok(mut current) = official_deploy_state().lock() else {
        return false;
    };
    let Some(state) = current.as_mut() else {
        return false;
    };
    let switching = state.progress.as_ref().is_some_and(|p| !p.cancellable);
    if !switching && !state.app_touched {
        // Nothing to give back: the helper notices and stops.
        return false;
    }
    if let Err(cause) = state.cancel() {
        eprintln!("无法取消更新：{cause}");
    }
    state.quit = Some(app.clone());
    true
}

/// Run the administrator helper for this account and return what Windows'
/// package manager said. The helper copies and verifies the file again and
/// handles the package's service. What belongs to the user's own session,
/// ChatGPT and the browser connections, is handled from here without its
/// rights, and given back whatever the result is.
fn run_official_deploy(
    package: &official_package::VerifiedPackage,
) -> Result<official_install::ElevatedDeploy, String> {
    if official_deploy_state()
        .lock()
        .map_or(true, |current| current.is_some())
    {
        return Err("管理员安装正在进行，请等它结束".into());
    }
    let user_sid = official_package::current_user_sid().map_err(|cause| format!("{cause:#}"))?;
    let request = official_install::DeployRequest {
        path: package.path.clone(),
        sha256: package.sha256.clone(),
        user_sid,
        launcher_pid: std::process::id(),
    };
    let request_path = elevated_temp_path("official-deploy-request");
    let result_path = elevated_temp_path("official-deploy-result");
    let permit = deploy_permit_path(&request_path);
    let raw = serde_json::to_vec(&request).map_err(|cause| format!("准备安装请求失败：{cause}"))?;
    std::fs::write(&request_path, raw).map_err(|cause| format!("写入安装请求失败：{cause}"))?;
    let mut reader = match ProgressReader::create(&result_path) {
        Ok(reader) => reader,
        Err(cause) => {
            let _ = std::fs::remove_file(&request_path);
            return Err(format!("{cause:#}"));
        }
    };
    match official_deploy_state().lock() {
        Ok(mut current) if current.is_none() => {
            *current = Some(OfficialDeployState {
                permit: permit.clone(),
                progress: None,
                cancelled: false,
                may_interrupt: false,
                app_touched: false,
                quit: None,
            });
        }
        _ => {
            let _ = std::fs::remove_file(&request_path);
            return Err("管理员安装正在进行，请等它结束".into());
        }
    }
    let _guard = OfficialDeployGuard(permit.clone());
    if let Err(cause) = switch_permit::grant(&permit) {
        let _ = std::fs::remove_file(&request_path);
        return Err(format!("准备安装请求失败：{cause}"));
    }
    let args = format!(
        "--deploy-official-package {} {}",
        quote_cli_path(&request_path),
        quote_cli_path(&result_path)
    );
    // Only what the registration names is known to be the app. Until it can
    // be read nothing is closed.
    let installed_app = || {
        let package = package_runtime::detect().ok().flatten()?;
        Some(OfficialExit::new(&package))
    };
    let mut app = installed_app();
    let mut connections = browser_connection::Released::default();
    let mut switching = false;
    let mut current = None;
    let waited = elevate::respawn_elevated_wait_with_progress(&args, || {
        if let Ok(Some(installer::InstallMsg::Phase { phase, detail })) = reader.read_latest() {
            if let Some(step) = Step::from_name(&phase) {
                current = Some(step);
                switching |= !step.cancellable();
                if step == Step::Releasing {
                    connections.ask_all();
                }
                show_official_deploy_step(step, detail);
            }
        }
        if current == Some(Step::Closing) {
            if app.is_none() {
                app = installed_app();
            }
            if let Some(app) = app.as_mut() {
                close_official_app(app);
            }
        }
    });
    let reopened = match (&waited, &app) {
        (Ok(_), Some(app)) if app.was_running() => {
            let message = format!("正在重新打开 {}", app.product());
            show_official_deploy_step(Step::Restoring, message);
            app.reopen()
        }
        _ => Reopened::default(),
    };
    let outcome = match waited {
        Err(cause) => {
            let text = format!("{cause:#}");
            // ERROR_CANCELLED: the user declined the UAC prompt.
            let detail = if text.contains("0x800704C7") {
                "已在 Windows 提示中取消".to_string()
            } else {
                text
            };
            Ok(official_install::ElevatedDeploy::NotStarted(detail))
        }
        Ok(exit_code) => read_elevated_task_result(&result_path, "管理员安装", exit_code)
            .map_err(|message| {
                if message == abnormal_exit("管理员安装", exit_code) {
                    format!(
                        "{message}已校验的安装包仍保留；是否已更新以 Windows 中的实际版本为准。{}",
                        if switching {
                            stopped_service_note()
                        } else {
                            String::new()
                        }
                    )
                } else {
                    message
                }
            })
            .and_then(|value| {
                serde_json::from_str::<official_install::DeployReport>(&value)
                    .map_err(|cause| format!("管理员安装结果无效：{cause}"))
            })
            .map_err(|message| {
                // No report to put it in, but the user has to know.
                let mut lines = vec![message];
                lines.extend(reopened.unrestored.iter().cloned());
                lines.join("\n")
            })
            .map(|mut report| {
                report.recovery.restored.extend(reopened.restored.clone());
                report
                    .recovery
                    .unrestored
                    .extend(reopened.unrestored.clone());
                add_browser_recovery(&mut connections, &mut report.recovery);
                official_install::ElevatedDeploy::Finished(report)
            }),
    };
    let _ = std::fs::remove_file(&request_path);
    let _ = std::fs::remove_file(&result_path);
    outcome
}

/// The helper ended without a report during the switch, so it may not have
/// started the service again. Only what Windows says now is reported.
fn stopped_service_note() -> String {
    if package_service::look().is_some_and(|service| !service.running) {
        format!(
            "官方的沙箱服务（{}）现在没有运行，请重启电脑，或在 Windows“服务”中启动它。",
            package_service::NAME
        )
    } else {
        String::new()
    }
}

/// Watch the browsers start the connections again that were asked to end.
fn add_browser_recovery(
    connections: &mut browser_connection::Released,
    recovery: &mut official_install::Recovery,
) {
    if connections.is_empty() {
        return;
    }
    show_official_deploy_step(
        Step::Restoring,
        "正在等待浏览器扩展重新连接，通常几秒".into(),
    );
    let (back, missing) = connections.wait_for_return();
    recovery
        .restored
        .extend(back.iter().map(|browser| format!("{browser} 的扩展连接")));
    recovery.unrestored.extend(missing.iter().map(|browser| {
        format!(
            "{browser} 的扩展还没有重新连接。如果更新时停用过它，请重新启用；否则重新打开该浏览器"
        )
    }));
}

/// The user chose not to wait: ChatGPT may be ended although it works on
/// something or asks about unsaved content. Only for the running update.
#[tauri::command]
fn interrupt_official_app() -> Result<bool, String> {
    let mut current = official_deploy_state()
        .lock()
        .map_err(|_| "安装状态已损坏，请重启中文助手".to_string())?;
    Ok(match current.as_mut() {
        Some(state) if !state.cancelled => {
            state.may_interrupt = true;
            true
        }
        _ => false,
    })
}

/// Latest progress of the administrator install, polled by the window.
#[tauri::command]
fn official_install_progress() -> Option<OfficialInstallProgress> {
    official_deploy_state()
        .lock()
        .ok()
        .and_then(|current| current.as_ref().and_then(|state| state.progress.clone()))
}

/// Cancel the administrator install. `true` only if it certainly installs
/// nothing; ChatGPT is opened again if it was closed for it. `false` once the
/// switch began: it finishes within seconds and gives back what it stopped.
#[tauri::command]
fn cancel_official_install() -> Result<bool, String> {
    let mut current = official_deploy_state()
        .lock()
        .map_err(|_| "安装状态已损坏，请重启中文助手".to_string())?;
    match current.as_mut() {
        Some(state) => state.cancel().map_err(|cause| format!("无法取消：{cause}")),
        None => Ok(false),
    }
}

/// Entry points (shortcuts, uninstall entry) another installation already
/// uses. The installer leaves them unchecked; setup keeps them as they are.
#[tauri::command]
async fn get_official_setup_conflicts(
    root: Option<String>,
) -> Result<Vec<installer::OfficialEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = official_root(root.as_deref())?.path;
        Ok(installer::official_entry_conflicts(&root))
    })
    .await
    .map_err(|cause| format!("检查快捷方式任务失败：{cause}"))?
}

#[tauri::command]
fn cancel_install() -> Result<InstallStart, String> {
    let Some(cancel) = install_cancel_state()
        .lock()
        .ok()
        .and_then(|current| current.clone())
    else {
        return Err("当前没有正在运行的安装任务".into());
    };
    cancel.store(true, Ordering::SeqCst);
    Ok(InstallStart {
        accepted: true,
        cancellable: true,
    })
}

#[tauri::command]
fn install_status() -> Option<InstallEvent> {
    install_event_state()
        .lock()
        .ok()
        .and_then(|current| current.clone())
}

#[tauri::command]
fn proxy_launch_status() -> Result<ProxyLaunchStatus, String> {
    let (root, cfg) = proxy_context()?;
    Ok(bridge::proxy_launch_status(&root, &cfg))
}

#[tauri::command]
async fn launch_codex(request: Option<LaunchRequest>) -> Result<ProxyLaunchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let request = request.unwrap_or_default();
        // Never launch anything without a saved choice: the runtime decides
        // between the registered package and the portable copies.
        let (root, cfg) = proxy_context()?;
        proxy::launch_selected(&root, cfg.runtime, cfg.use_current_junction, &request, &[])
            .map(bridge::launch_result_from_outcome)
            .map_err(|cause| format!("启动应用失败：{cause:#}"))
    })
    .await
    .map_err(|cause| format!("启动任务失败：{cause}"))?
}

#[tauri::command]
async fn launch_installed_codex(
    request: LaunchInstalledRequest,
) -> Result<ProxyLaunchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = request.root.trim();
        if root.is_empty() {
            return Err("请选择安装位置".into());
        }
        let root = Path::new(root);
        // The finished install wrote its choice; read it back instead of
        // trusting the wizard state.
        let cfg =
            Config::load_runtime(root).map_err(|cause| format!("无法读取安装配置：{cause:#}"))?;
        proxy::launch_selected(
            root,
            cfg.runtime,
            cfg.use_current_junction,
            &LaunchRequest::default(),
            &[],
        )
        .map(bridge::launch_result_from_outcome)
        .map_err(|cause| format!("启动应用失败：{cause:#}"))
    })
    .await
    .map_err(|cause| format!("启动任务失败：{cause}"))?
}

#[tauri::command]
async fn get_version_inventory() -> Result<VersionInventory, String> {
    tauri::async_runtime::spawn_blocking(get_version_inventory_blocking)
        .await
        .map_err(|cause| format!("读取已安装版本任务失败：{cause}"))?
}

fn get_version_inventory_blocking() -> Result<VersionInventory, String> {
    let (root, cfg) = proxy_context()?;
    bridge::version_inventory(&root, &cfg).map_err(|cause| format!("读取已安装版本失败：{cause:#}"))
}

#[tauri::command]
fn open_project_repository() -> Result<(), String> {
    shell_open(
        &format!("https://github.com/{}", updater::LAUNCHER_REPO),
        "无法在浏览器中打开项目仓库",
    )
}

/// Portable workspace polling. Never queries the package registry.
#[tauri::command]
async fn get_running_versions() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let root = mode::install_root().map_err(|cause| format!("无法读取安装目录：{cause:#}"))?;
        let mut versions: Vec<_> = proxy::running_versions(&root.join("versions"))
            .into_iter()
            .collect();
        versions.sort_unstable();
        Ok(versions)
    })
    .await
    .map_err(|cause| format!("读取运行状态任务失败：{cause}"))?
}

#[tauri::command]
async fn get_runtime_status() -> Result<proxy::RuntimeStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let root = mode::install_root().map_err(|cause| format!("无法读取安装目录：{cause:#}"))?;
        // Without a valid config the installer is showing and needs the
        // official probe for its first step.
        let runtime = match mode::detect() {
            Ok(mode::Mode::Proxy(cfg)) => Some(cfg.runtime),
            _ => None,
        };
        Ok(proxy::runtime_status(&root, runtime))
    })
    .await
    .map_err(|cause| format!("读取运行状态任务失败：{cause}"))?
}

#[tauri::command]
fn save_version_settings(request: VersionSettingsRequest) -> Result<VersionActionResult, String> {
    let _guard = lock_runtime_config()?;
    let (root, mut cfg) = proxy_context()?;
    bridge::persist_version_settings(&root, &mut cfg, request)
        .map_err(|cause| format!("保存版本策略失败：{cause:#}"))
}

#[tauri::command]
fn set_desktop_shortcut(enabled: bool) -> Result<DesktopShortcutActionResult, String> {
    let (root, cfg) = proxy_context()?;
    if matches!(cfg.install_mode, InstallMode::System) && !elevate::is_elevated() {
        let action = if enabled { "create" } else { "remove" };
        let exit_code = elevate::respawn_elevated_wait(&format!("--set-desktop-shortcut {action}"))
            .map_err(|_| "管理公共桌面快捷方式需要管理员权限，授权未完成".to_string())?;
        if exit_code != 0 {
            return Err("管理员快捷方式进程执行失败，未修改桌面入口".into());
        }
    } else {
        apply_desktop_shortcut(&root, &cfg, enabled)?;
    }

    let inventory = bridge::version_inventory(&root, &cfg)
        .map_err(|cause| format!("刷新桌面快捷方式状态失败：{cause:#}"))?;
    Ok(DesktopShortcutActionResult {
        applied: true,
        message: if enabled {
            "已创建 ChatGPT 桌面快捷方式"
        } else {
            "已移除 ChatGPT 桌面快捷方式"
        }
        .into(),
        inventory,
    })
}

fn apply_desktop_shortcut(
    root: &std::path::Path,
    cfg: &Config,
    enabled: bool,
) -> Result<(), String> {
    if enabled {
        installer::create_or_update_desktop_shortcut(
            root,
            cfg.install_mode,
            cfg.runtime,
            cfg.use_current_junction,
        )
        .map_err(|cause| format!("创建 ChatGPT 桌面快捷方式失败：{cause:#}"))
    } else {
        installer::remove_desktop_shortcut(root, cfg.install_mode)
            .map_err(|cause| format!("移除 ChatGPT 桌面快捷方式失败：{cause:#}"))
    }
}

#[tauri::command]
fn set_assistant_desktop_shortcut(enabled: bool) -> Result<DesktopShortcutActionResult, String> {
    let (root, cfg) = proxy_context()?;
    if matches!(cfg.install_mode, InstallMode::System) && !elevate::is_elevated() {
        let action = if enabled { "create" } else { "remove" };
        let exit_code = elevate::respawn_elevated_wait(&format!(
            "--set-assistant-desktop-shortcut {action}"
        ))
        .map_err(|_| "管理公共桌面的中文助手快捷方式需要管理员权限，授权未完成".to_string())?;
        if exit_code != 0 {
            return Err("管理员快捷方式进程执行失败，未修改中文助手桌面入口".into());
        }
    } else {
        apply_assistant_desktop_shortcut(&root, &cfg, enabled)?;
    }

    let inventory = bridge::version_inventory(&root, &cfg)
        .map_err(|cause| format!("刷新中文助手桌面快捷方式状态失败：{cause:#}"))?;
    Ok(DesktopShortcutActionResult {
        applied: true,
        message: if enabled {
            "已创建中文助手桌面快捷方式"
        } else {
            "已移除中文助手桌面快捷方式"
        }
        .into(),
        inventory,
    })
}

fn apply_assistant_desktop_shortcut(
    root: &std::path::Path,
    cfg: &Config,
    enabled: bool,
) -> Result<(), String> {
    if enabled {
        installer::create_or_update_assistant_desktop_shortcut(root, cfg.install_mode)
            .map_err(|cause| format!("创建中文助手桌面快捷方式失败：{cause:#}"))
    } else {
        installer::remove_assistant_desktop_shortcut(root, cfg.install_mode)
            .map_err(|cause| format!("移除中文助手桌面快捷方式失败：{cause:#}"))
    }
}

#[tauri::command]
fn delete_installed_version(version: String) -> Result<VersionActionResult, String> {
    let _guard = lock_runtime_config()?;
    let (root, mut cfg) = proxy_context()?;
    if !versions::is_version_name(&version) {
        return Err("版本号格式无效".into());
    }
    if matches!(cfg.install_mode, InstallMode::System) && !elevate::is_elevated() {
        let exit_code =
            elevate::respawn_elevated_wait(&format!("--delete-installed-version {version}"))
                .map_err(|_| "删除系统版本需要管理员权限，授权未完成".to_string())?;
        if exit_code != 0 {
            return Err("管理员删除进程执行失败，版本未删除".into());
        }
        cfg = Config::load_runtime(&root)
            .map_err(|cause| format!("重新读取版本状态失败：{cause:#}"))?;
        let inventory = bridge::version_inventory(&root, &cfg)
            .map_err(|cause| format!("刷新已安装版本失败：{cause:#}"))?;
        return Ok(VersionActionResult {
            applied: true,
            message: format!("已删除版本 {version}"),
            inventory,
        });
    }

    delete_installed_version_inner(&root, &mut cfg, &version)
}

fn delete_installed_version_inner(
    root: &std::path::Path,
    cfg: &mut Config,
    version: &str,
) -> Result<VersionActionResult, String> {
    let running = proxy::running_versions(&root.join("versions"));
    let repair = versions::delete_and_repair(root, cfg, version, &running)
        .map_err(|cause| format!("删除版本失败：{cause:#}"))?;
    let inventory = bridge::version_inventory(root, cfg)
        .map_err(|cause| format!("刷新已安装版本失败：{cause:#}"))?;
    Ok(VersionActionResult {
        applied: true,
        message: if repair.current_repaired {
            format!("已删除版本 {version}")
        } else {
            format!(
                "已删除版本 {version}；current 入口将在下次启动时重试修复到 {}",
                repair.default_version
            )
        },
        inventory,
    })
}

#[tauri::command]
async fn check_update_status(manual: Option<bool>) -> Result<UpdateStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        check_update_status_blocking(manual.unwrap_or(false))
    })
    .await
    .map_err(|cause| format!("检查应用更新任务失败：{cause}"))?
}

fn check_update_status_blocking(manual: bool) -> Result<UpdateStatus, String> {
    let _guard = lock_runtime_config()?;
    let (root, mut cfg) = proxy_context()?;
    if cfg.runtime == AppRuntime::Official {
        return check_official_update_status(&root, &mut cfg, manual);
    }
    let product_name = versions::scan_installed(&root)
        .ok()
        .and_then(|installed| {
            installed
                .first()
                .map(|item| item.app_kind.display_name().to_string())
        })
        .unwrap_or_else(|| "Codex".into());
    let will_query = manual || updater::auto_check_will_query(&cfg);
    let decision = if manual {
        updater::check_now(&cfg, codex_windows_cn::store::PRODUCT_ID_CODEX)
    } else if will_query {
        updater::check_auto(&cfg, codex_windows_cn::store::PRODUCT_ID_CODEX)
    } else {
        updater::cached_update_decision(&cfg, &product_name)
            .unwrap_or_else(|| updater::check_auto(&cfg, codex_windows_cn::store::PRODUCT_ID_CODEX))
    };
    if will_query {
        updater::record_auto_check(&mut cfg, &decision);
        cfg.save_runtime(&root)
            .map_err(|cause| format!("保存更新检查状态失败：{cause:#}"))?;
    }
    Ok(bridge::update_status_from_decision(decision))
}

/// Official installs compare the live registration with the Store and are
/// updated through the Store page; the frequency, skip and snooze settings
/// are the same as for portable installs.
fn check_official_update_status(
    root: &Path,
    cfg: &mut Config,
    manual: bool,
) -> Result<UpdateStatus, String> {
    let package = match package_runtime::detect() {
        Ok(Some(package)) => package,
        Ok(None) => return Ok(bridge::official_missing_update_status()),
        Err(cause) => {
            return Ok(bridge::update_status_from_decision(
                updater::UpdateDecision::Error(format!("无法确认官方安装的版本：{cause:#}")),
            ))
        }
    };
    let product_name = package.app_kind.display_name();
    let mut changed = updater::record_official_version(cfg, &package.version);
    let will_query = manual || updater::auto_check_will_query(cfg);
    let decision = if will_query {
        updater::check_now(cfg, codex_windows_cn::store::PRODUCT_ID_CODEX)
    } else {
        updater::cached_update_decision(cfg, product_name)
            .unwrap_or_else(|| updater::check_auto(cfg, codex_windows_cn::store::PRODUCT_ID_CODEX))
    };
    let decision = updater::official_decision(cfg, decision, manual);
    if will_query {
        updater::record_auto_check(cfg, &decision);
        changed = true;
    }
    if changed {
        cfg.save_runtime(root)
            .map_err(|cause| format!("保存更新检查状态失败：{cause:#}"))?;
    }
    Ok(bridge::official_update_status_from_decision(decision))
}

/// Open the Store page. When a target version is given and the registration
/// already reached it (for example through a background Store update), the
/// Store is not opened and nothing is reported as updated by the assistant.
#[tauri::command]
async fn open_official_store(
    target_version: Option<String>,
) -> Result<bridge::OfficialStoreResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let registered = match package_runtime::detect() {
            Ok(package) => package.map(|package| package.version),
            // Opening the Store page is still the right recovery action.
            Err(cause) => {
                eprintln!("打开商店前无法读取官方安装：{cause:#}");
                None
            }
        };
        if let (Some(target), Some(current)) = (target_version.as_deref(), registered.as_deref()) {
            if updater::reconcile_official_update(current, target, Some(current))
                == (updater::OfficialUpdateOutcome::AlreadyCurrent {
                    version: current.to_string(),
                })
            {
                return Ok(bridge::OfficialStoreResult::already_current(current));
            }
        }
        shell_open(updater::OFFICIAL_STORE_URI, "无法打开 Microsoft Store")?;
        Ok(bridge::OfficialStoreResult::opened(registered))
    })
    .await
    .map_err(|cause| format!("打开 Microsoft Store 任务失败：{cause}"))?
}

/// Re-read the registration after the user returns from the Store.
#[tauri::command]
async fn confirm_official_update(
    baseline_version: String,
    target_version: String,
) -> Result<bridge::OfficialUpdateResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let registered = package_runtime::detect()
            .map_err(|cause| format!("无法确认官方安装的版本：{cause:#}"))?
            .map(|package| package.version);
        let outcome = updater::reconcile_official_update(
            &baseline_version,
            &target_version,
            registered.as_deref(),
        );
        if let Some(version) = registered.as_deref() {
            let _guard = lock_runtime_config()?;
            let (root, mut cfg) = proxy_context()?;
            if cfg.runtime == AppRuntime::Official
                && updater::record_official_version(&mut cfg, version)
            {
                cfg.save_runtime(&root)
                    .map_err(|cause| format!("保存官方版本信息失败：{cause:#}"))?;
            }
        }
        Ok(bridge::official_update_result(outcome))
    })
    .await
    .map_err(|cause| format!("重新检测任务失败：{cause}"))?
}

fn shell_open(target: &str, failure: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_NORMAL};

    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_NORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!("{failure}（Windows 错误码 {code}）"));
    }
    Ok(())
}

#[tauri::command]
fn apply_update_action(
    action: UpdateAction,
    latest_version: String,
) -> Result<UpdateActionResult, String> {
    let _guard = lock_runtime_config()?;
    let (root, mut cfg) = proxy_context()?;
    bridge::apply_update_action(&mut cfg, action, &latest_version);
    cfg.save_runtime(&root)
        .map_err(|cause| format!("保存更新设置失败：{cause:#}"))?;
    Ok(UpdateActionResult {
        applied: true,
        message: "已保存更新提醒设置".into(),
    })
}

#[tauri::command]
fn start_update(app: tauri::AppHandle) -> Result<UpdateStart, String> {
    let (root, cfg) = proxy_context()?;
    if cfg.runtime == AppRuntime::Official {
        return Err("官方安装通过“下载更新”交给 Windows 安装，助手不会改为下载便携版".into());
    }

    if let Ok(mut current) = update_event_state().lock() {
        *current = None;
    }

    if matches!(cfg.install_mode, InstallMode::System) && !elevate::is_elevated() {
        let result_path = elevated_temp_path("update-result");
        publish_update_event(
            &app,
            bridge::update_event_from_msg(installer::InstallMsg::Phase {
                phase: "Elevating".into(),
                detail: "请在 Windows 提示中允许管理员权限。".into(),
            }),
        );
        std::thread::spawn(move || {
            let result = run_elevated_task_with_progress(
                &format!("--update-system {}", quote_cli_path(&result_path)),
                &result_path,
                "系统更新",
                |msg| publish_update_event(&app, bridge::update_event_from_msg(msg)),
            );
            let _ = std::fs::remove_file(&result_path);
            let event = match result {
                Ok(version) => {
                    bridge::update_event_from_msg(installer::InstallMsg::Done { version })
                }
                Err(message) => {
                    bridge::update_event_from_msg(installer::InstallMsg::Error(message))
                }
            };
            publish_update_event(&app, event);
        });
        return Ok(UpdateStart { accepted: true });
    }

    std::thread::spawn(move || {
        installer::update(root, move |msg| {
            let event = bridge::update_event_from_msg(msg);
            publish_update_event(&app, event);
        });
    });

    Ok(UpdateStart { accepted: true })
}

#[tauri::command]
fn update_status() -> Option<bridge::UpdateEvent> {
    update_event_state()
        .lock()
        .ok()
        .and_then(|current| current.clone())
}

#[tauri::command]
async fn check_launcher_update_status(
    manual: Option<bool>,
) -> Result<LauncherUpdateStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        check_launcher_update_status_blocking(manual.unwrap_or(false))
    })
    .await
    .map_err(|cause| format!("检查助手更新任务失败：{cause}"))?
}

fn check_launcher_update_status_blocking(manual: bool) -> Result<LauncherUpdateStatus, String> {
    let _guard = lock_runtime_config()?;
    let Ok((root, mut cfg)) = proxy_context() else {
        return Ok(bridge::launcher_update_status_from_decision(
            updater::LauncherDecision::Skipped {
                reason: "尚未完成安装".into(),
            },
        ));
    };

    if !manual {
        if let Some(decision) = updater::pending_launcher_from_state(&cfg) {
            return Ok(bridge::launcher_update_status_from_decision(decision));
        }
    }

    let will_query = manual || updater::launcher_auto_check_will_query(&cfg);
    let decision = if manual {
        updater::check_launcher_now()
    } else {
        updater::check_launcher_auto(&cfg)
    };
    if will_query {
        updater::record_launcher_check(&mut cfg, &decision);
        cfg.save_runtime(&root)
            .map_err(|cause| format!("保存启动器更新检查状态失败：{cause:#}"))?;
    }

    Ok(bridge::launcher_update_status_from_decision(decision))
}

#[tauri::command]
fn apply_launcher_update_action(
    action: LauncherUpdateAction,
    latest_version: String,
) -> Result<LauncherUpdateActionResult, String> {
    let _guard = lock_runtime_config()?;
    let (root, mut cfg) = proxy_context()?;
    bridge::apply_launcher_update_action(&mut cfg, action, &latest_version);
    cfg.save_runtime(&root)
        .map_err(|cause| format!("保存自更新设置失败：{cause:#}"))?;
    Ok(LauncherUpdateActionResult {
        applied: true,
        message: "已保存自更新提醒设置".into(),
    })
}

#[tauri::command]
fn start_launcher_update(
    app: tauri::AppHandle,
    latest_version: String,
) -> Result<LauncherUpdateStart, String> {
    let latest_version = latest_version.trim().to_string();
    if latest_version.is_empty() {
        return Err("缺少启动器目标版本".into());
    }

    if let Ok(mut current) = launcher_update_event_state().lock() {
        *current = None;
    }
    // Captured before the swap renames the running file to `.old.exe`; after a
    // successful update this path holds the new launcher.
    let running_exe =
        std::env::current_exe().map_err(|cause| format!("无法定位当前启动器：{cause}"))?;

    std::thread::spawn(move || {
        launcher_update::apply(&latest_version, move |msg| {
            if matches!(msg, launcher_update::LauncherUpdateMsg::Done { .. }) {
                if let Ok(mut restart) = launcher_restart_exe_state().lock() {
                    *restart = Some(running_exe.clone());
                }
            }
            let event = bridge::launcher_update_event_from_msg(msg);
            if let Ok(mut current) = launcher_update_event_state().lock() {
                *current = Some(event.clone());
            }
            let _ = app.emit("launcher-update://event", event);
        });
    });

    Ok(LauncherUpdateStart { accepted: true })
}

#[tauri::command]
fn restart_launcher(app: tauri::AppHandle) -> Result<(), String> {
    let exe = launcher_restart_exe_state()
        .lock()
        .map_err(|_| "读取重启状态失败".to_string())?
        .clone()
        .ok_or_else(|| "启动器尚未完成更新，无需重启".to_string())?;
    launcher_update::spawn_restart(&exe)
        .map_err(|cause| format!("启动新版启动器失败：{cause:#}"))?;
    app.exit(0);
    Ok(())
}

fn launcher_restart_exe_state() -> &'static Mutex<Option<PathBuf>> {
    LAUNCHER_RESTART_EXE.get_or_init(|| Mutex::new(None))
}

#[tauri::command]
fn launcher_update_progress() -> Option<bridge::LauncherUpdateEvent> {
    launcher_update_event_state()
        .lock()
        .ok()
        .and_then(|current| current.clone())
}

#[tauri::command]
fn uninstall_confirmation() -> Result<UninstallConfirmation, String> {
    let ctx =
        uninstall::load_context().map_err(|cause| format!("无法读取卸载上下文：{cause:#}"))?;
    let entry = if ctx.cfg.register_uninstall {
        registry::owner(ctx.cfg.install_mode, ctx.cfg.runtime, &ctx.root)
            .unwrap_or(registry::EntryOwner::Missing)
    } else {
        registry::EntryOwner::Missing
    };
    Ok(bridge::uninstall_confirmation(
        &ctx.root,
        ctx.cfg.runtime,
        &entry,
    ))
}

#[tauri::command]
fn uninstall_status() -> Result<UninstallStatus, String> {
    let ctx =
        uninstall::load_context().map_err(|cause| format!("无法读取卸载上下文：{cause:#}"))?;
    Ok(bridge::uninstall_status_for_root(&ctx.root))
}

#[tauri::command]
fn start_uninstall(app: tauri::AppHandle) -> Result<UninstallStart, String> {
    let ctx =
        uninstall::load_context().map_err(|cause| format!("无法读取卸载上下文：{cause:#}"))?;

    if let Ok(mut current) = uninstall_event_state().lock() {
        *current = None;
    }

    if uninstall::need_elevation(&ctx) {
        let result_path = elevated_temp_path("uninstall-result");
        publish_uninstall_event(
            &app,
            bridge::uninstall_event_from_msg(uninstall::UninstallMsg::Phase {
                phase: "Elevating".into(),
                detail: "请在 Windows 提示中允许管理员权限。".into(),
            }),
        );
        std::thread::spawn(move || {
            let result = run_elevated_task(
                &format!("--uninstall-system {}", quote_cli_path(&result_path)),
                &result_path,
                "系统卸载",
            );
            let _ = std::fs::remove_file(&result_path);
            // The elevated helper returns its summary as JSON so a launcher
            // left behind is not reported as a completed uninstall.
            let message = match result.and_then(|raw| {
                serde_json::from_str::<uninstall::UninstallSummary>(&raw).map_err(|cause| {
                    format!("系统卸载已结束，但无法读取结果：{cause}。请查看 %TEMP% 中的 codex-uninstall 日志")
                })
            }) {
                Ok(summary) => uninstall::UninstallMsg::Done(summary),
                Err(message) => uninstall::UninstallMsg::Error(message),
            };
            publish_uninstall_event(&app, bridge::uninstall_event_from_msg(message));
        });
        return Ok(UninstallStart { accepted: true });
    }

    std::thread::spawn(move || {
        uninstall::run_worker(ctx, move |msg| {
            publish_uninstall_event(&app, bridge::uninstall_event_from_msg(msg));
        });
    });

    Ok(UninstallStart { accepted: true })
}

#[tauri::command]
fn uninstall_progress() -> Option<UninstallEvent> {
    uninstall_event_state()
        .lock()
        .ok()
        .and_then(|current| current.clone())
}

fn proxy_context() -> Result<(std::path::PathBuf, Config), String> {
    let root = mode::install_root().map_err(|cause| format!("无法读取安装目录：{cause:#}"))?;
    let cfg = Config::load_runtime(&root).map_err(|cause| format!("尚未完成安装：{cause:#}"))?;
    Ok((root, cfg))
}

/// 在主窗口首次显示前同步执行，避免与前端 show() 和 700ms 兜底竞争。
fn compensate_main_window_for_text_scale(app: &tauri::App) -> Result<(), String> {
    let text_scale = window_size::system_text_scale()?;
    if text_scale == 1.0 {
        return Ok(());
    }

    let window = app
        .get_webview_window("main")
        .ok_or("找不到主窗口".to_string())?;
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|config| config.label == "main")
        .ok_or("找不到主窗口配置".to_string())?;
    let monitor = match window
        .current_monitor()
        .map_err(|cause| format!("查询窗口所在显示器失败：{cause}"))?
    {
        Some(monitor) => monitor,
        None => window
            .primary_monitor()
            .map_err(|cause| format!("查询主显示器失败：{cause}"))?
            .ok_or("找不到可用显示器".to_string())?,
    };
    let dpi_scale = window
        .scale_factor()
        .map_err(|cause| format!("读取窗口 DPI 缩放失败：{cause}"))?;
    let inner = window
        .inner_size()
        .map_err(|cause| format!("读取窗口内容区尺寸失败：{cause}"))?;
    let outer = window
        .outer_size()
        .map_err(|cause| format!("读取窗口外框尺寸失败：{cause}"))?;
    let work_area = monitor.work_area().size;

    let input = WindowSizeInput {
        base: Size::new(config.width, config.height),
        min: Size::new(
            config.min_width.unwrap_or(config.width),
            config.min_height.unwrap_or(config.height),
        ),
        text_scale,
        dpi_scale,
        work_area: Size::new(f64::from(work_area.width), f64::from(work_area.height)),
        frame: Size::new(
            f64::from(outer.width.saturating_sub(inner.width)),
            f64::from(outer.height.saturating_sub(inner.height)),
        ),
    };
    let Some(plan) = window_size::compensated_window_size(&input)? else {
        return Ok(());
    };

    // 先放宽或收紧最小尺寸，再设目标尺寸：tao 设置最小尺寸时会立即按它约束当前窗口。
    window
        .set_min_size(Some(tauri::LogicalSize::new(
            plan.min.width,
            plan.min.height,
        )))
        .map_err(|cause| format!("设置窗口最小尺寸失败：{cause}"))?;
    window
        .set_size(tauri::LogicalSize::new(plan.size.width, plan.size.height))
        .map_err(|cause| format!("设置窗口尺寸失败：{cause}"))?;
    window
        .center()
        .map_err(|cause| format!("窗口居中失败：{cause}"))?;
    Ok(())
}

fn install_main_window_show_fallback(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.set_focus();
        }
    });
}

#[cfg(windows)]
fn claim_single_instance_or_focus_existing() -> Option<SingleInstanceGuard> {
    let mutex = unsafe {
        CreateMutexW(
            None,
            true,
            w!("Local\\io.github.chrichuang218.codex-windows-cn.launcher"),
        )
    };
    let Ok(mutex) = mutex else {
        return Some(SingleInstanceGuard(HANDLE::default()));
    };

    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            if let Ok(hwnd) = FindWindowW(None, w!("Codex Windows 中文助手")) {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = CloseHandle(mutex);
        }
        return None;
    }

    Some(SingleInstanceGuard(mutex))
}

#[cfg(not(windows))]
fn claim_single_instance_or_focus_existing() -> Option<()> {
    Some(())
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum ElevatedTaskResult {
    Success { value: String },
    Error { message: String },
}

fn elevated_temp_path(kind: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "codex-windows-cn-{kind}-{}-{nonce}.json",
        std::process::id()
    ))
}

fn write_elevated_install_request(request: &InstallRequest) -> Result<(PathBuf, PathBuf), String> {
    let request_path = elevated_temp_path("install-request");
    let result_path = elevated_temp_path("install-result");
    let raw =
        serde_json::to_vec(request).map_err(|cause| format!("准备系统安装请求失败：{cause}"))?;
    std::fs::write(&request_path, raw).map_err(|cause| format!("写入系统安装请求失败：{cause}"))?;
    Ok((request_path, result_path))
}

fn quote_cli_path(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

fn run_elevated_task(args: &str, result_path: &Path, operation: &str) -> Result<String, String> {
    let exit_code = elevate::respawn_elevated_wait(args)
        .map_err(|cause| format!("{operation}未获得管理员权限，操作未开始：{cause:#}"))?;
    read_elevated_task_result(result_path, operation, exit_code)
}

fn run_elevated_task_with_progress(
    args: &str,
    result_path: &Path,
    operation: &str,
    mut on_msg: impl FnMut(installer::InstallMsg),
) -> Result<String, String> {
    let mut reader = ProgressReader::create(result_path).map_err(|cause| format!("{cause:#}"))?;
    let mut read_error_reported = false;
    let exit_code =
        elevate::respawn_elevated_wait_with_progress(args, || match reader.read_latest() {
            Ok(Some(msg)) => {
                read_error_reported = false;
                on_msg(msg);
            }
            Ok(None) => {}
            Err(cause) if !read_error_reported => {
                read_error_reported = true;
                on_msg(installer::InstallMsg::Phase {
                    phase: "Working".into(),
                    detail: format!("暂时无法读取{operation}进度，仍在等待操作结果：{cause:#}"),
                });
            }
            Err(_) => {}
        })
        .map_err(|cause| format!("无法完成{operation}：{cause:#}"))?;
    read_elevated_task_result(result_path, operation, exit_code)
}

/// The helper's result. A helper that ended without writing one is reported
/// by its exit code (a crash, for example), not by the missing file.
fn read_elevated_task_result(
    result_path: &Path,
    operation: &str,
    exit_code: u32,
) -> Result<String, String> {
    let abnormal = || abnormal_exit(operation, exit_code);
    let raw = match std::fs::read(result_path) {
        Ok(raw) => raw,
        Err(_) if exit_code != 0 => return Err(abnormal()),
        Err(cause) => return Err(format!("{operation}进程未返回结果（退出代码 0）：{cause}")),
    };
    let result: ElevatedTaskResult = match serde_json::from_slice(&raw) {
        Ok(result) => result,
        Err(_) if exit_code != 0 => return Err(abnormal()),
        Err(cause) => return Err(format!("{operation}结果无效（退出代码 0）：{cause}")),
    };
    match result {
        ElevatedTaskResult::Success { value } if exit_code == 0 => Ok(value),
        ElevatedTaskResult::Success { .. } => Err(abnormal()),
        ElevatedTaskResult::Error { message } => Err(message),
    }
}

fn abnormal_exit(operation: &str, exit_code: u32) -> String {
    format!(
        "{operation}进程异常退出（退出代码 {}），没有返回结果。",
        exit_code_text(exit_code)
    )
}

/// A process exit code as Windows tools show it: NTSTATUS and HRESULT values
/// in hexadecimal, with the reason for the common crash codes.
fn exit_code_text(code: u32) -> String {
    let reason = match code {
        0xC000_0005 => "，内存访问冲突",
        0xC000_0409 => "，程序检测到错误后立即终止",
        0xC000_00FD => "，栈溢出",
        _ => "",
    };
    if code >= 0x8000_0000 {
        format!("0x{code:08X}{reason}")
    } else {
        code.to_string()
    }
}

fn write_elevated_task_result(path: &Path, result: &ElevatedTaskResult) -> Result<(), String> {
    let raw = serde_json::to_vec(result).map_err(|cause| format!("序列化执行结果失败：{cause}"))?;
    std::fs::write(path, raw).map_err(|cause| format!("写入执行结果失败：{cause}"))
}

fn finish_elevated_task(result_path: &Path, result: Result<String, String>) -> i32 {
    let succeeded = result.is_ok();
    let payload = match result {
        Ok(value) => ElevatedTaskResult::Success { value },
        Err(message) => ElevatedTaskResult::Error { message },
    };
    if let Err(message) = write_elevated_task_result(result_path, &payload) {
        dialogs::error(&format!(
            "管理员操作已结束，但无法把结果返回给中文助手：{message}"
        ));
        return 1;
    }
    if succeeded {
        0
    } else {
        1
    }
}

fn run_system_install_helper(request_path: &Path, result_path: &Path) -> i32 {
    let result = (|| -> Result<String, String> {
        if !elevate::is_elevated() {
            return Err("系统安装需要管理员权限".into());
        }
        let raw = std::fs::read(request_path)
            .map_err(|cause| format!("读取系统安装请求失败：{cause}"))?;
        let request: InstallRequest = serde_json::from_slice(&raw)
            .map_err(|cause| format!("解析系统安装请求失败：{cause}"))?;
        if !matches!(request.mode, BridgeInstallMode::System) {
            return Err("系统安装请求的安装范围无效".into());
        }
        let options = bridge::install_options_from_request(request)?;
        let progress =
            RefCell::new(ProgressWriter::open(result_path).map_err(|cause| format!("{cause:#}"))?);
        installer::run_elevated(options, |msg| progress.borrow_mut().publish(msg))
            .map_err(|cause| format!("系统安装失败：{cause:#}"))
    })();
    finish_elevated_task(result_path, result)
}

fn run_system_update_helper(result_path: &Path) -> i32 {
    let result = (|| -> Result<String, String> {
        if !elevate::is_elevated() {
            return Err("系统更新需要管理员权限".into());
        }
        let (root, cfg) = proxy_context()?;
        if !matches!(cfg.install_mode, InstallMode::System) {
            return Err("当前安装不是所有用户安装，无法执行系统更新".into());
        }
        let progress =
            RefCell::new(ProgressWriter::open(result_path).map_err(|cause| format!("{cause:#}"))?);
        installer::update_elevated(root, |msg| progress.borrow_mut().publish(msg))
            .map_err(|cause| format!("系统更新失败：{cause:#}"))
    })();
    finish_elevated_task(result_path, result)
}

fn run_system_uninstall_helper(result_path: &Path) -> i32 {
    let result = (|| -> Result<String, String> {
        if !elevate::is_elevated() {
            return Err("系统卸载需要管理员权限".into());
        }
        let ctx = uninstall::load_context()
            .map_err(|cause| format!("读取系统卸载上下文失败：{cause:#}"))?;
        if !matches!(ctx.cfg.install_mode, InstallMode::System) {
            return Err("当前安装不是所有用户安装，无法执行系统卸载".into());
        }

        let final_result = Mutex::new(None);
        uninstall::run_worker(ctx, |message| match message {
            uninstall::UninstallMsg::Done(summary) => {
                if let Ok(mut current) = final_result.lock() {
                    *current = Some(
                        serde_json::to_string(&summary)
                            .map_err(|cause| format!("无法返回系统卸载结果：{cause}")),
                    );
                }
            }
            uninstall::UninstallMsg::Error(message) => {
                if let Ok(mut current) = final_result.lock() {
                    *current = Some(Err(message));
                }
            }
            _ => {}
        });
        final_result
            .into_inner()
            .map_err(|_| "读取系统卸载结果失败".to_string())?
            .unwrap_or_else(|| Err("系统卸载进程未返回最终结果".into()))
    })();
    finish_elevated_task(result_path, result)
}

/// Elevated helper for the administrator install path. It trusts nothing in
/// the request: it refuses another account, copies the file into a folder
/// only administrators can change, verifies that copy against the live
/// registration and the hash the user saw, and only then asks Windows'
/// package manager, without force options. Of the running programs it only
/// touches the package's own service, after confirming whose it is.
fn run_official_deploy_helper(request_path: &Path, result_path: &Path) -> i32 {
    let result = (|| -> Result<String, String> {
        if !elevate::is_elevated() {
            return Err("管理员安装需要管理员权限".into());
        }
        let raw =
            std::fs::read(request_path).map_err(|cause| format!("读取安装请求失败：{cause}"))?;
        let request: official_install::DeployRequest =
            serde_json::from_slice(&raw).map_err(|cause| format!("解析安装请求失败：{cause}"))?;
        official_package::ensure_same_account(&request.user_sid)
            .map_err(|cause| format!("{cause:#}"))?;
        // The assistant folder may be anywhere the user chose; only a package
        // the assistant placed there is read with administrator rights.
        official_package::check_deploy_source(&request.path)?;
        let installed = package_runtime::detect()
            .map_err(|cause| format!("无法读取 Windows 中的官方安装：{cause:#}"))?;
        let registered = installed.as_ref().map(|package| package.version.clone());
        let expect = official_package::Expectation {
            registered: registered.as_deref(),
            architectures: official_package::platform_architectures(),
        };
        let desktop = installed
            .as_ref()
            .map(package_runtime::OfficialPackage::desktop_programs)
            .unwrap_or_default();
        let context = package_in_use::Context {
            product: installed
                .as_ref()
                .map_or("ChatGPT", |package| package.app_kind.display_name()),
            main_app: installed
                .as_ref()
                .and_then(|package| package.aumid.split_once('!'))
                .map(|(_, app)| app),
            desktop: &desktop,
        };
        let mut progress = ProgressWriter::open(result_path).ok();
        publish_step(&mut progress, Step::Checking, "正在复核安装包");
        let dir = official_package::admin_staging_dir().map_err(|cause| format!("{cause:#}"))?;
        let outcome = official_install::verified_copy(
            &request.path,
            &dir,
            &request.sha256,
            &expect,
            &official_package::WindowsTrust,
        )
        .and_then(|copy| {
            let mut env = HelperDeploy {
                package: &copy,
                updating: installed.is_some(),
                permit: deploy_permit_path(request_path),
                claim: None,
                launcher: official_package::WatchedProcess::open(request.launcher_pid),
                progress,
                started: std::time::Instant::now(),
            };
            let outcome =
                package_in_use::update_in_place(&mut env, &context, package_in_use::LIMITS);
            let report = official_install::DeployReport::from(outcome);
            serde_json::to_string(&report).map_err(|cause| format!("无法返回安装结果：{cause}"))
        });
        let _ = std::fs::remove_dir_all(&dir);
        outcome
    })();
    finish_elevated_task(result_path, result)
}

fn publish_step(progress: &mut Option<ProgressWriter>, step: Step, message: &str) {
    if let Some(progress) = progress.as_mut() {
        let _ = progress.publish(installer::InstallMsg::Phase {
            phase: step.name().into(),
            detail: message.into(),
        });
    }
}

/// Windows' side of the administrator install: unpack and deploy the verified
/// copy, stop and start the package's service, and watch the programs that
/// keep the old version in use and the window.
struct HelperDeploy<'a> {
    package: &'a official_package::VerifiedPackage,
    /// An installed version is replaced; a first install has nothing running.
    updating: bool,
    permit: PathBuf,
    /// Held open while the switch runs, so that the window cannot cancel.
    claim: Option<std::fs::File>,
    launcher: Option<official_package::WatchedProcess>,
    progress: Option<ProgressWriter>,
    started: std::time::Instant,
}

impl package_in_use::DeployEnv for HelperDeploy<'_> {
    fn stage(&mut self) -> Option<(u32, String)> {
        use official_package::InstallBlock;
        let error = official_package::stage(&self.package.path).err()?;
        match official_package::classify_install_error(error.code) {
            InstallBlock::Policy | InstallBlock::DiskFull | InstallBlock::Downgrade => {
                Some((error.code, error.text))
            }
            // Unpacking ahead only shortens the switch. The install itself
            // unpacks too and gives the answer that counts.
            _ => None,
        }
    }

    fn already_current(&mut self) -> bool {
        matches!(
            package_runtime::detect(),
            Ok(Some(now)) if !official_package::is_newer(&self.package.version, &now.version)
        )
    }

    fn deploy(&mut self) -> (u32, String) {
        match official_package::deploy(&self.package.path) {
            Ok(()) => (0, String::new()),
            Err(error) => (error.code, error.text),
        }
    }

    fn processes(&mut self) -> Vec<package_in_use::ProcessInfo> {
        official_package::session_processes()
    }

    fn service_commands(&mut self) -> Vec<String> {
        if self.updating {
            package_service::commands()
        } else {
            Vec::new()
        }
    }

    fn pause_service(&mut self) -> package_in_use::ServicePause {
        if self.updating {
            package_service::pause()
        } else {
            package_in_use::ServicePause::NotRunning
        }
    }

    fn resume_service(&mut self) -> Result<(), String> {
        package_service::resume()
    }

    fn stop(&mut self) -> Option<package_in_use::Stop> {
        if self.claim.is_none() && switch_permit::withdrawn(&self.permit) {
            return Some(package_in_use::Stop::Cancelled);
        }
        self.launcher
            .as_ref()
            .is_some_and(|launcher| launcher.exited())
            .then_some(package_in_use::Stop::Closed)
    }

    fn claim_switch(&mut self) -> Result<(), package_in_use::Stop> {
        match switch_permit::claim(&self.permit) {
            Ok(Some(held)) => {
                self.claim = Some(held);
                Ok(())
            }
            Ok(None) => Err(package_in_use::Stop::Cancelled),
            Err(_) => Err(package_in_use::Stop::Unclear),
        }
    }

    fn release_claim(&mut self) {
        self.claim = None;
    }

    fn report(&mut self, step: Step, message: &str) {
        publish_step(&mut self.progress, step, message);
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CliHelperAction {
    Uninstall,
    DeleteInstalledVersion(String),
    SetDesktopShortcut(bool),
    SetAssistantDesktopShortcut(bool),
    InstallSystem {
        request_path: String,
        result_path: String,
    },
    UpdateSystem {
        result_path: String,
    },
    UninstallSystem {
        result_path: String,
    },
    DeployOfficialPackage {
        request_path: String,
        result_path: String,
    },
    LaunchLatest,
    /// Run for one browser connection that has to end for an update; checked
    /// again before anything is sent to it.
    AskBrowserHostExit {
        pid: u32,
        created: u64,
    },
    /// Run by the temporary uninstall copy only; carries inherited handle
    /// values, never a path.
    FinishUninstall(cleanup::Handoff),
}

fn parse_cli_helper(mut args: impl Iterator<Item = String>) -> Result<Option<CliHelperAction>, ()> {
    let Some(flag) = args.next() else {
        return Ok(None);
    };
    let action = match flag.as_str() {
        "--uninstall" => CliHelperAction::Uninstall,
        "--delete-installed-version" => {
            let version = args.next().ok_or(())?;
            CliHelperAction::DeleteInstalledVersion(version)
        }
        "--set-desktop-shortcut" => match args.next().as_deref() {
            Some("create") => CliHelperAction::SetDesktopShortcut(true),
            Some("remove") => CliHelperAction::SetDesktopShortcut(false),
            _ => return Err(()),
        },
        "--set-assistant-desktop-shortcut" => match args.next().as_deref() {
            Some("create") => CliHelperAction::SetAssistantDesktopShortcut(true),
            Some("remove") => CliHelperAction::SetAssistantDesktopShortcut(false),
            _ => return Err(()),
        },
        "--install-system" => CliHelperAction::InstallSystem {
            request_path: args.next().ok_or(())?,
            result_path: args.next().ok_or(())?,
        },
        "--update-system" => CliHelperAction::UpdateSystem {
            result_path: args.next().ok_or(())?,
        },
        "--uninstall-system" => CliHelperAction::UninstallSystem {
            result_path: args.next().ok_or(())?,
        },
        "--deploy-official-package" => CliHelperAction::DeployOfficialPackage {
            request_path: args.next().ok_or(())?,
            result_path: args.next().ok_or(())?,
        },
        "--launch-latest" => CliHelperAction::LaunchLatest,
        browser_connection::ASK_EXIT_FLAG => {
            let mut number = || args.next().ok_or(())?.parse::<u64>().map_err(|_| ());
            CliHelperAction::AskBrowserHostExit {
                pid: u32::try_from(number()?).map_err(|_| ())?,
                created: number()?,
            }
        }
        cleanup::FINISH_UNINSTALL_FLAG => {
            let (process, launcher, folder) = (
                args.next().ok_or(())?,
                args.next().ok_or(())?,
                args.next().ok_or(())?,
            );
            CliHelperAction::FinishUninstall(
                cleanup::Handoff::parse(&process, &launcher, &folder).ok_or(())?,
            )
        }
        _ => return Ok(None),
    };
    if args.next().is_some() {
        return Err(());
    }
    Ok(Some(action))
}

fn run_cli_helper() -> Option<i32> {
    let action = match parse_cli_helper(std::env::args().skip(1)) {
        Ok(Some(action)) => action,
        Ok(None) => return None,
        Err(()) => return Some(2),
    };

    match action {
        CliHelperAction::Uninstall => Some(if uninstall::run().is_ok() { 0 } else { 1 }),
        CliHelperAction::FinishUninstall(handoff) => Some(cleanup::finish_uninstall(handoff)),
        CliHelperAction::DeleteInstalledVersion(version) => {
            let result = proxy_context().and_then(|(root, mut cfg)| {
                delete_installed_version_inner(&root, &mut cfg, &version).map(|_| ())
            });
            Some(if result.is_ok() { 0 } else { 1 })
        }
        CliHelperAction::SetDesktopShortcut(enabled) => {
            let result = proxy_context()
                .and_then(|(root, cfg)| apply_desktop_shortcut(&root, &cfg, enabled));
            Some(if result.is_ok() { 0 } else { 1 })
        }
        CliHelperAction::SetAssistantDesktopShortcut(enabled) => {
            let result = proxy_context()
                .and_then(|(root, cfg)| apply_assistant_desktop_shortcut(&root, &cfg, enabled));
            Some(if result.is_ok() { 0 } else { 1 })
        }
        CliHelperAction::InstallSystem {
            request_path,
            result_path,
        } => Some(run_system_install_helper(
            Path::new(&request_path),
            Path::new(&result_path),
        )),
        CliHelperAction::UpdateSystem { result_path } => {
            Some(run_system_update_helper(Path::new(&result_path)))
        }
        CliHelperAction::UninstallSystem { result_path } => {
            Some(run_system_uninstall_helper(Path::new(&result_path)))
        }
        CliHelperAction::DeployOfficialPackage {
            request_path,
            result_path,
        } => Some(run_official_deploy_helper(
            Path::new(&request_path),
            Path::new(&result_path),
        )),
        CliHelperAction::AskBrowserHostExit { pid, created } => {
            Some(if browser_connection::ask_to_exit(pid, created).is_ok() {
                0
            } else {
                1
            })
        }
        CliHelperAction::LaunchLatest => {
            let result = proxy_context().and_then(|(root, cfg)| {
                proxy::launch_selected(
                    &root,
                    cfg.runtime,
                    cfg.use_current_junction,
                    &LaunchRequest::default(),
                    &[],
                )
                .map_err(|cause| format!("启动应用失败：{cause:#}"))
            });
            match result {
                Ok(
                    proxy::LaunchOutcome::Launched { .. } | proxy::LaunchOutcome::Focused { .. },
                ) => Some(0),
                Ok(proxy::LaunchOutcome::SwitchRequired { .. }) => None,
                Err(message) => {
                    dialogs::error(&format!(
                        "无法通过桌面快捷方式启动 ChatGPT：{message}\n\n将打开中文助手，你可以在概览页重试。"
                    ));
                    None
                }
            }
        }
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--self-test") {
        return;
    }
    if let Some(exit_code) = run_cli_helper() {
        std::process::exit(exit_code);
    }

    // After a self-update restart the old launcher may still be shutting down
    // and holding the single-instance mutex; wait for it instead of focusing it.
    if let Some(pid) = launcher_update::restart_after_pid(std::env::args().skip(1)) {
        launcher_update::wait_for_process_exit(pid, Duration::from_secs(10));
    }

    let Some(_single_instance_guard) = claim_single_instance_or_focus_existing() else {
        return;
    };

    if let Ok(running) = std::env::current_exe() {
        if let Some(dir) = running.parent() {
            launcher_update::cleanup_stale_launchers(dir);
        }
    }

    tauri::Builder::default()
        .setup(|app| {
            if let Err(message) = compensate_main_window_for_text_scale(app) {
                eprintln!("warn: 未完成按系统文本大小调整窗口：{message}");
            }
            install_main_window_show_fallback(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if finish_official_deploy_first(window.app_handle()) {
                    api.prevent_close();
                    let _ = window.minimize();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_status,
            installer_defaults,
            start_install,
            start_official_setup,
            check_official_root_path,
            pick_official_root,
            get_official_setup_conflicts,
            pick_local_msix,
            open_official_store,
            confirm_official_update,
            start_official_package,
            official_package_status,
            forget_installed_official_packages,
            cancel_official_package,
            install_official_package,
            official_install_progress,
            cancel_official_install,
            interrupt_official_app,
            open_official_package_folder,
            cancel_install,
            install_status,
            proxy_launch_status,
            launch_codex,
            launch_installed_codex,
            get_version_inventory,
            get_running_versions,
            get_runtime_status,
            open_project_repository,
            save_version_settings,
            set_desktop_shortcut,
            set_assistant_desktop_shortcut,
            delete_installed_version,
            check_update_status,
            apply_update_action,
            start_update,
            update_status,
            check_launcher_update_status,
            apply_launcher_update_action,
            start_launcher_update,
            restart_launcher,
            launcher_update_progress,
            uninstall_confirmation,
            uninstall_status,
            uninstall_progress,
            start_uninstall
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Codex Windows 中文助手");
}

#[cfg(test)]
mod cli_tests {
    use super::{parse_cli_helper, CliHelperAction};

    #[test]
    fn a_helper_that_ends_without_a_result_is_reported_by_its_exit_code() {
        use super::{exit_code_text, read_elevated_task_result};
        assert_eq!(exit_code_text(0xC000_0005), "0xC0000005，内存访问冲突");
        assert_eq!(exit_code_text(0x8007_3D02), "0x80073D02");
        assert_eq!(exit_code_text(1), "1");

        let dir = std::env::temp_dir().join(format!("codex-cn-result-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.json");
        let crashed = read_elevated_task_result(&missing, "管理员安装", 0xC000_0005).unwrap_err();
        assert_eq!(
            crashed,
            "管理员安装进程异常退出（退出代码 0xC0000005，内存访问冲突），没有返回结果。"
        );
        // A clean exit without a result still names the missing file.
        assert!(read_elevated_task_result(&missing, "管理员安装", 0)
            .unwrap_err()
            .contains("未返回结果"));
        // Progress lines or a cut-off file are not a result either.
        let partial = dir.join("partial.json");
        std::fs::write(&partial, b"{\"kind\":").unwrap();
        assert!(
            read_elevated_task_result(&partial, "管理员安装", 3221225477)
                .unwrap_err()
                .starts_with("管理员安装进程异常退出（退出代码 0xC0000005")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_checks_yield_while_runtime_config_is_locked() {
        use std::future::Future;
        use std::sync::{mpsc, Arc};
        use std::task::{Context, Poll, Wake, Waker};

        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }

        // The test executable has no installation; completing the commands must not query the network.
        assert!(super::proxy_context().is_err());
        let checks: Vec<std::pin::Pin<Box<dyn Future<Output = ()>>>> = vec![
            Box::pin(async {
                let _ = super::check_update_status(None).await;
            }),
            Box::pin(async {
                let _ = super::check_launcher_update_status(None).await;
            }),
        ];
        for mut check in checks {
            let (ready_tx, ready_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let holder = std::thread::spawn(move || {
                let _guard = super::lock_runtime_config().unwrap();
                ready_tx.send(()).unwrap();
                let _ = release_rx.recv_timeout(std::time::Duration::from_secs(2));
            });
            ready_rx.recv().unwrap();
            let waker = Waker::from(Arc::new(NoopWake));
            let result = check.as_mut().poll(&mut Context::from_waker(&waker));
            let _ = release_tx.send(());
            holder.join().unwrap();
            assert!(
                matches!(result, Poll::Pending),
                "refresh blocked the caller waiting for the config lock"
            );
            tauri::async_runtime::block_on(check);
        }
    }

    #[test]
    fn official_commands_need_the_wizard_folder_and_never_fall_back_to_the_default() {
        // The test executable has no installation, so this is the installer.
        assert!(super::proxy_context().is_err());
        for missing in [None, Some(""), Some("   ")] {
            assert_eq!(
                super::official_root(missing).err().as_deref(),
                Some("请先选择助手安装位置")
            );
        }
        assert!(super::official_root(Some(r"relative\CodexWindowsCN")).is_err());
        // The real rules apply: the temporary folder is refused, and nothing
        // is created by checking it.
        let temp =
            std::env::temp_dir().join(format!("codex-windows-cn-cli-root-{}", std::process::id()));
        let error = super::official_root(Some(&temp.to_string_lossy()))
            .err()
            .expect("temporary folder refused");
        assert!(
            error.contains("临时文件夹") || error.contains("管理员"),
            "{error}"
        );
        assert!(!temp.exists());
    }

    fn parse(args: &[&str]) -> Result<Option<CliHelperAction>, ()> {
        parse_cli_helper(args.iter().map(|arg| (*arg).to_string()))
    }

    #[test]
    fn parses_desktop_shortcut_and_launch_helpers() {
        assert_eq!(
            parse(&["--set-desktop-shortcut", "create"]),
            Ok(Some(CliHelperAction::SetDesktopShortcut(true)))
        );
        assert_eq!(
            parse(&["--set-desktop-shortcut", "remove"]),
            Ok(Some(CliHelperAction::SetDesktopShortcut(false)))
        );
        assert_eq!(
            parse(&["--set-assistant-desktop-shortcut", "create"]),
            Ok(Some(CliHelperAction::SetAssistantDesktopShortcut(true)))
        );
        assert_eq!(
            parse(&["--set-assistant-desktop-shortcut", "remove"]),
            Ok(Some(CliHelperAction::SetAssistantDesktopShortcut(false)))
        );
        assert_eq!(
            parse(&["--launch-latest"]),
            Ok(Some(CliHelperAction::LaunchLatest))
        );
    }

    #[test]
    fn parses_system_install_and_update_helpers() {
        assert_eq!(
            parse(&["--install-system", "request.json", "result.json"]),
            Ok(Some(CliHelperAction::InstallSystem {
                request_path: "request.json".into(),
                result_path: "result.json".into(),
            }))
        );
        assert_eq!(
            parse(&["--update-system", "result.json"]),
            Ok(Some(CliHelperAction::UpdateSystem {
                result_path: "result.json".into(),
            }))
        );
        assert_eq!(
            parse(&["--uninstall-system", "result.json"]),
            Ok(Some(CliHelperAction::UninstallSystem {
                result_path: "result.json".into(),
            }))
        );
        assert_eq!(
            parse(&["--uninstall"]),
            Ok(Some(CliHelperAction::Uninstall))
        );
        assert_eq!(
            parse(&["--deploy-official-package", "request.json", "result.json"]),
            Ok(Some(CliHelperAction::DeployOfficialPackage {
                request_path: "request.json".into(),
                result_path: "result.json".into(),
            }))
        );
        assert_eq!(
            parse(&["--deploy-official-package", "request.json"]),
            Err(())
        );
    }

    #[test]
    fn a_browser_connection_is_named_by_two_numbers_only() {
        assert_eq!(
            parse(&["--ask-browser-host-exit", "27200", "134113536000000000"]),
            Ok(Some(CliHelperAction::AskBrowserHostExit {
                pid: 27200,
                created: 134113536000000000,
            }))
        );
        for args in [
            &["--ask-browser-host-exit"][..],
            &["--ask-browser-host-exit", "27200"],
            &["--ask-browser-host-exit", "ego.exe", "1"],
            &["--ask-browser-host-exit", "-1", "1"],
            &["--ask-browser-host-exit", "4294967296", "1"],
            &["--ask-browser-host-exit", "27200", "1", "2"],
        ] {
            assert_eq!(parse(args), Err(()), "{args:?}");
        }
    }

    #[test]
    fn install_progress_can_be_cancelled_only_before_the_switch() {
        use super::{official_deploy_state, show_official_deploy_step, OfficialDeployState, Step};
        use codex_windows_cn::switch_permit;
        let permit = std::env::temp_dir().join(format!("codex-cn-permit-{}", std::process::id()));
        let _ = std::fs::remove_file(&permit);
        switch_permit::grant(&permit).unwrap();
        let progress = || {
            official_deploy_state()
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|state| state.progress.clone())
                .expect("progress")
        };
        assert_eq!(super::interrupt_official_app(), Ok(false));
        *official_deploy_state().lock().unwrap() = Some(OfficialDeployState {
            permit: permit.clone(),
            progress: None,
            cancelled: false,
            may_interrupt: false,
            app_touched: false,
            quit: None,
        });
        // The administrator prompt is still open: nothing to cancel here.
        assert_eq!(super::cancel_official_install(), Ok(false));

        show_official_deploy_step(Step::Installing, "切换".into());
        assert!(!progress().cancellable);
        assert_eq!(super::cancel_official_install(), Ok(false));
        assert!(permit.exists());

        // The window still shows "closing", but the helper has just begun to
        // switch: refused, not cancelled, and no longer offered.
        show_official_deploy_step(Step::Closing, "正在退出 ChatGPT".into());
        assert!(progress().cancellable);
        let held = switch_permit::claim(&permit).unwrap().expect("allowed");
        assert_eq!(super::cancel_official_install(), Ok(false));
        assert!(!progress().cancellable && !progress().cancelling);
        drop(held);

        // The helper waits again.
        show_official_deploy_step(Step::Waiting { app: true }, "ChatGPT".into());
        assert_eq!(progress().step, "waiting");
        assert_eq!(super::interrupt_official_app(), Ok(true));
        assert_eq!(super::cancel_official_install(), Ok(true));
        assert!(progress().cancelling);
        assert!(switch_permit::claim(&permit).unwrap().is_none());
        // It stays cancelled, whatever the helper still reports, and nothing
        // more may be ended.
        show_official_deploy_step(Step::Closing, "正在退出 ChatGPT".into());
        assert!(progress().cancelling);
        assert_eq!(super::cancel_official_install(), Ok(true));
        assert_eq!(super::interrupt_official_app(), Ok(false));

        *official_deploy_state().lock().unwrap() = None;
    }

    #[test]
    fn rejects_invalid_helper_arguments() {
        assert_eq!(parse(&["--set-desktop-shortcut"]), Err(()));
        assert_eq!(parse(&["--set-assistant-desktop-shortcut"]), Err(()));
        assert_eq!(parse(&["--launch-latest", "extra"]), Err(()));
        assert_eq!(parse(&["--install-system", "request.json"]), Err(()));
        assert_eq!(parse(&["--update-system"]), Err(()));
        assert_eq!(parse(&["--uninstall-system"]), Err(()));
        assert_eq!(parse(&["--uninstall", "extra"]), Err(()));
        assert_eq!(parse(&["--update-system", "result.json", "extra"]), Err(()));
    }

    #[test]
    fn finish_uninstall_takes_only_inherited_handle_values() {
        assert_eq!(
            parse(&["--finish-uninstall", "100", "104", "108"]),
            Ok(Some(CliHelperAction::FinishUninstall(
                codex_windows_cn::cleanup::Handoff {
                    process: 100,
                    launcher: 104,
                    folder: 108,
                }
            )))
        );
        // No paths, no missing or extra values, no repeated handles.
        for args in [
            &["--finish-uninstall"][..],
            &["--finish-uninstall", "100", "104"],
            &["--finish-uninstall", "100", "104", "108", "112"],
            &["--finish-uninstall", "100", "104", r"C:\Users\A\Codex"],
            &[
                "--finish-uninstall",
                r"C:\Codex\codex-launcher.exe",
                "104",
                "108",
            ],
            &["--finish-uninstall", "100", "100", "108"],
            &["--finish-uninstall", "0", "104", "108"],
        ] {
            assert_eq!(parse(args), Err(()), "{args:?}");
        }
    }
}
