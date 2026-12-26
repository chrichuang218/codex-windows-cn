use crate::config::{AppRuntime, Config, InstallMode, UpdatePolicy};
use crate::installer::{self, InstallMsg, InstallOptions};
use crate::launcher_update::LauncherUpdateMsg;
use crate::proxy;
use crate::safety;
use crate::store::Fetcher;
use crate::uninstall::{LauncherRemoval, UninstallMsg, UninstallSummary};
use crate::updater::{self, LauncherDecision, UpdateDecision};
use crate::versions::{self, AppKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub product_name: &'static str,
    pub v1_boundary: &'static str,
    pub main_paths: Vec<MainPath>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MainPath {
    Install,
    ProxyLaunch,
    CheckAndUpdate,
    Uninstall,
    LauncherSelfUpdate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallerDefaults {
    /// Default folder for the assistant when the user picks the official
    /// runtime; the wizard may change it.
    pub official_root: String,
    pub recommended_mode: BridgeInstallMode,
    pub recommended_fetcher: BridgeFetcher,
    pub modes: Vec<InstallModeDefaults>,
    pub fetchers: Vec<BridgeFetcher>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallModeDefaults {
    pub mode: BridgeInstallMode,
    pub label: &'static str,
    pub default_root: String,
    pub create_shortcut: bool,
    pub create_desktop_shortcut: bool,
    pub create_assistant_desktop_shortcut: bool,
    pub register_uninstall: bool,
    pub keep_versions: u32,
    pub keep_all_versions: bool,
    pub use_current_junction: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BridgeInstallMode {
    Portable,
    User,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BridgeFetcher {
    Direct,
    Winget,
    LocalFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub mode: BridgeInstallMode,
    pub root: String,
    pub create_shortcut: bool,
    pub create_desktop_shortcut: bool,
    #[serde(default)]
    pub create_assistant_desktop_shortcut: bool,
    pub register_uninstall: bool,
    pub keep_versions: u32,
    pub keep_all_versions: bool,
    pub fetcher: BridgeFetcher,
    pub use_current_junction: bool,
    pub local_msix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStart {
    pub accepted: bool,
    pub cancellable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallEvent {
    pub kind: InstallEventKind,
    pub title: String,
    pub detail: String,
    pub progress: Option<f32>,
    pub version: Option<String>,
    pub message: Option<String>,
    /// App actually installed in the target folder (finished portable
    /// installs only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallEventKind {
    Phase,
    Progress,
    Done,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyLaunchStatus {
    pub managed_install: bool,
    /// The saved installation method. The UI routes on this, never on what
    /// happens to be installed on the machine.
    pub runtime: Option<AppRuntime>,
    pub current_version: Option<String>,
    pub known_latest: Option<String>,
    pub can_launch: bool,
    pub codex_exe: Option<String>,
    pub product_name: String,
    pub running_versions: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyLaunchResult {
    pub launched: bool,
    pub switch_required: bool,
    pub version: Option<String>,
    pub product_name: Option<String>,
    pub running_versions: Vec<String>,
    pub message: String,
}

pub use crate::proxy::LaunchRequest;

/// Wizard options for the official runtime: the assistant folder and its
/// entry points. There is no download source or version retention.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialSetupRequest {
    /// Folder chosen in the wizard, checked again by the backend. Required
    /// by the installer; an installed assistant uses its own folder.
    #[serde(default)]
    pub root: Option<String>,
    pub create_shortcut: bool,
    pub create_desktop_shortcut: bool,
    #[serde(default)]
    pub create_assistant_desktop_shortcut: bool,
    pub register_uninstall: bool,
}

/// A folder typed or picked in the official wizard, as the backend will use
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialRootChoice {
    pub root: String,
    pub is_default: bool,
    /// Already holds an official setup of the assistant; its settings stay.
    pub existing: bool,
}

pub fn official_setup_options(
    root: PathBuf,
    request: &OfficialSetupRequest,
) -> installer::OfficialSetupOptions {
    installer::OfficialSetupOptions {
        root,
        create_shortcut: request.create_shortcut,
        create_desktop_shortcut: request.create_desktop_shortcut,
        create_assistant_desktop_shortcut: request.create_assistant_desktop_shortcut,
        register_uninstall: request.register_uninstall,
    }
}

pub const OFFICIAL_NOT_REGISTERED: &str =
    "未检测到 Windows 中的官方安装。请先在助手中下载安装（或交给 IT 安装），完成后回到助手，会自动重新检测。";

/// `message` carries entry points that were kept for another installation or
/// could not be created, so nothing unfinished is shown as created.
pub fn official_setup_done_event(report: installer::OfficialSetupReport) -> InstallEvent {
    InstallEvent {
        kind: InstallEventKind::Done,
        title: "设置完成".into(),
        detail: format!("已使用 Windows 中的官方安装 {}", report.version),
        progress: Some(1.0),
        message: report.note(),
        version: Some(report.version),
        product_name: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchInstalledRequest {
    pub root: String,
    pub use_current_junction: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledVersionStatus {
    pub version: String,
    pub app_kind: AppKind,
    pub product_name: String,
    pub executable: String,
    pub size_bytes: u64,
    pub installed_at_unix: u64,
    pub is_default: bool,
    pub is_running: bool,
    pub can_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInventory {
    pub product_name: String,
    pub root: String,
    pub default_version: Option<String>,
    pub running_versions: Vec<String>,
    pub keep_versions: u32,
    pub keep_all_versions: bool,
    pub update_policy: UpdatePolicy,
    pub fetcher: BridgeFetcher,
    pub use_current_junction: bool,
    pub desktop_shortcut_exists: bool,
    pub assistant_desktop_shortcut_exists: bool,
    /// Official installs only: entry points that belong to another
    /// installation (for example an existing portable assistant's
    /// `ChatGPT.lnk`). Settings shows them as such instead of offering to
    /// create something that would be refused.
    pub taken_entries: Vec<crate::installer::OfficialEntry>,
    pub versions: Vec<InstalledVersionStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionSettingsRequest {
    pub keep_versions: u32,
    pub keep_all_versions: bool,
    pub update_policy: UpdatePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionActionResult {
    pub applied: bool,
    pub message: String,
    pub inventory: VersionInventory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopShortcutActionResult {
    pub applied: bool,
    pub message: String,
    pub inventory: VersionInventory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub kind: UpdateStatusKind,
    pub title: String,
    pub message: String,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub product_name: Option<String>,
    pub actions: Vec<UpdateAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStart {
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateActionResult {
    pub applied: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherUpdateStatus {
    pub kind: LauncherUpdateStatusKind,
    pub title: String,
    pub message: String,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub actions: Vec<LauncherUpdateAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LauncherUpdateStatusKind {
    UpToDate,
    Available,
    Skipped,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LauncherUpdateAction {
    UpdateNow,
    ViewRelease,
    NotNow,
    SkipThisVersion,
    SnoozeOneDay,
    SnoozeSevenDays,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherUpdateActionResult {
    pub applied: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherUpdateStart {
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherUpdateEvent {
    pub kind: LauncherUpdateEventKind,
    pub title: String,
    pub detail: String,
    pub progress: Option<f32>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LauncherUpdateEventKind {
    Phase,
    Progress,
    Done,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallConfirmation {
    pub title: String,
    pub root: String,
    pub delete_items: Vec<String>,
    pub preserve_items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallStatus {
    pub kind: UninstallStatusKind,
    pub title: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UninstallStatusKind {
    Ready,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallStart {
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallEvent {
    pub kind: UninstallEventKind,
    pub title: String,
    pub detail: String,
    pub progress: Option<f32>,
    pub log_path: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UninstallEventKind {
    Phase,
    Progress,
    Done,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateStatusKind {
    UpToDate,
    Available,
    Skipped,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateAction {
    UpdateNow,
    NotNow,
    SkipThisVersion,
    SnoozeOneDay,
    SnoozeSevenDays,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEvent {
    pub kind: UpdateEventKind,
    pub title: String,
    pub detail: String,
    pub progress: Option<f32>,
    pub version: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateEventKind {
    Phase,
    Progress,
    Done,
    Error,
}

pub fn app_status() -> AppStatus {
    AppStatus {
        product_name: "Codex Windows 中文助手",
        v1_boundary: "中文安装更新助手",
        main_paths: vec![
            MainPath::Install,
            MainPath::ProxyLaunch,
            MainPath::CheckAndUpdate,
            MainPath::Uninstall,
            MainPath::LauncherSelfUpdate,
        ],
    }
}

pub fn update_status_from_decision(decision: UpdateDecision) -> UpdateStatus {
    match decision {
        UpdateDecision::Unavailable {
            current,
            latest,
            observed,
            product_name,
        } => UpdateStatus {
            kind: UpdateStatusKind::Error,
            title: "暂未获取到此前发现的新版".into(),
            message: format!("此前发现版本 {latest}，本次仅获取到 {observed}，请稍后重新检查。"),
            current_version: Some(current),
            latest_version: Some(latest),
            product_name: Some(product_name),
            actions: Vec::new(),
        },
        UpdateDecision::Available {
            current,
            latest,
            product_name,
        } => UpdateStatus {
            kind: UpdateStatusKind::Available,
            title: format!("发现 {product_name} 新版本"),
            message: format!("当前版本 {current}，可更新到 {latest}"),
            current_version: Some(current),
            latest_version: Some(latest),
            product_name: Some(product_name),
            actions: vec![
                UpdateAction::UpdateNow,
                UpdateAction::NotNow,
                UpdateAction::SkipThisVersion,
                UpdateAction::SnoozeOneDay,
                UpdateAction::SnoozeSevenDays,
                UpdateAction::Never,
            ],
        },
        UpdateDecision::UpToDate {
            version,
            product_name,
        } => UpdateStatus {
            kind: UpdateStatusKind::UpToDate,
            title: format!("{product_name} 已是最新版本"),
            message: format!("当前版本 {version} 已是最新"),
            current_version: Some(version.clone()),
            latest_version: Some(version),
            product_name: Some(product_name),
            actions: Vec::new(),
        },
        UpdateDecision::Skipped { reason } => UpdateStatus {
            kind: UpdateStatusKind::Skipped,
            title: "暂不检查更新".into(),
            message: skip_message(&reason, "便携版"),
            current_version: None,
            latest_version: None,
            product_name: None,
            actions: Vec::new(),
        },
        UpdateDecision::Error(message) => UpdateStatus {
            kind: UpdateStatusKind::Error,
            title: "检查更新失败".into(),
            message,
            current_version: None,
            latest_version: None,
            product_name: None,
            actions: Vec::new(),
        },
    }
}

pub fn official_missing_update_status() -> UpdateStatus {
    UpdateStatus {
        kind: UpdateStatusKind::Error,
        title: "未找到官方安装".into(),
        message: proxy::OFFICIAL_MISSING.into(),
        current_version: None,
        latest_version: None,
        product_name: None,
        actions: Vec::new(),
    }
}

/// Same reminders as portable updates, worded for the official package.
pub fn official_update_status_from_decision(decision: UpdateDecision) -> UpdateStatus {
    let mut status = match decision {
        UpdateDecision::Skipped { reason } => UpdateStatus {
            kind: UpdateStatusKind::Skipped,
            title: "暂不检查更新".into(),
            message: skip_message(&reason, "应用"),
            current_version: None,
            latest_version: None,
            product_name: None,
            actions: Vec::new(),
        },
        other => update_status_from_decision(other),
    };
    if status.kind == UpdateStatusKind::Available {
        if let (Some(current), Some(latest)) = (&status.current_version, &status.latest_version) {
            status.message = format!("当前版本 {current}，微软官方已发布 {latest}");
        }
    }
    // A failed lookup on Microsoft's servers is already worded in Chinese by
    // `updater::decision_from_lookup`; it is shown as is, not described again.
    status
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialStoreResult {
    pub opened: bool,
    /// Registration when the Store was opened; the baseline for confirming.
    pub registered_version: Option<String>,
    pub message: String,
}

impl OfficialStoreResult {
    pub fn opened(registered_version: Option<String>) -> Self {
        Self {
            opened: true,
            registered_version,
            message: "已打开 Microsoft Store。完成更新或安装后回到助手，会自动重新检测。".into(),
        }
    }

    pub fn already_current(version: &str) -> Self {
        Self {
            opened: false,
            registered_version: Some(version.into()),
            message: format!("Windows 中已是 {version}，无需前往 Microsoft Store"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialUpdateResult {
    pub outcome: updater::OfficialUpdateOutcome,
    /// Whether the update reached the target and the reminder can close.
    pub finished: bool,
    pub message: String,
}

pub fn official_update_result(outcome: updater::OfficialUpdateOutcome) -> OfficialUpdateResult {
    use updater::OfficialUpdateOutcome as O;
    let (finished, message) = match &outcome {
        O::Updated { version } => (true, format!("已更新到 {version}")),
        O::AlreadyCurrent { version } => (true, format!("Windows 中已是 {version}")),
        O::Partial { version, latest } => (
            false,
            format!("已更新到 {version}，微软官方还有 {latest}"),
        ),
        O::Pending { version } => (
            false,
            format!(
                "Windows 中仍是 {version}，安装还没有生效：可能已取消、仍在进行或被策略阻止。完成后这里会自动更新。"
            ),
        ),
        O::Missing => (false, proxy::OFFICIAL_MISSING.into()),
    };
    OfficialUpdateResult {
        outcome,
        finished,
        message,
    }
}

pub fn launcher_update_status_from_decision(decision: LauncherDecision) -> LauncherUpdateStatus {
    match decision {
        LauncherDecision::Available {
            current,
            latest,
            release_url,
        } => LauncherUpdateStatus {
            kind: LauncherUpdateStatusKind::Available,
            title: "发现启动器新版本".into(),
            message: format!("当前版本 {current}，可更新到 {latest}"),
            current_version: Some(current),
            latest_version: Some(latest),
            release_url: Some(release_url),
            actions: vec![
                LauncherUpdateAction::UpdateNow,
                LauncherUpdateAction::ViewRelease,
                LauncherUpdateAction::NotNow,
                LauncherUpdateAction::SkipThisVersion,
                LauncherUpdateAction::SnoozeOneDay,
                LauncherUpdateAction::SnoozeSevenDays,
                LauncherUpdateAction::Never,
            ],
        },
        LauncherDecision::UpToDate { current, latest } => LauncherUpdateStatus {
            kind: LauncherUpdateStatusKind::UpToDate,
            title: "启动器已是最新".into(),
            message: format!("当前启动器版本 {current}"),
            current_version: Some(current),
            latest_version: Some(latest),
            release_url: None,
            actions: Vec::new(),
        },
        LauncherDecision::Skipped { reason } => LauncherUpdateStatus {
            kind: LauncherUpdateStatusKind::Skipped,
            title: "暂不检查启动器更新".into(),
            message: skip_message(&reason, "启动器"),
            current_version: None,
            latest_version: None,
            release_url: None,
            actions: Vec::new(),
        },
        LauncherDecision::Error(message) => LauncherUpdateStatus {
            kind: LauncherUpdateStatusKind::Error,
            title: launcher_error_title(&message).into(),
            message: launcher_error_message(&message),
            current_version: None,
            latest_version: None,
            release_url: None,
            actions: Vec::new(),
        },
    }
}

/// `uninstall_entry` is who the Windows uninstall entry belongs to; only an
/// entry pointing at this folder is listed for deletion.
pub fn uninstall_confirmation(
    root: &Path,
    runtime: AppRuntime,
    uninstall_entry: &crate::registry::EntryOwner,
) -> UninstallConfirmation {
    let (mut delete_items, mut preserve_items): (Vec<String>, Vec<String>) = match runtime {
        AppRuntime::Portable => (
            vec![
                "已安装的桌面应用版本".into(),
                "下载缓存".into(),
                "启动器配置".into(),
                "开始菜单和桌面快捷方式".into(),
            ],
            vec!["Codex/ChatGPT 登录数据".into(), "日志和诊断信息".into()],
        ),
        AppRuntime::Official => (
            vec![
                "中文助手程序和配置".into(),
                "助手保存的官方安装包和校验记录".into(),
                "中文助手创建的开始菜单和桌面快捷方式".into(),
            ],
            vec![
                "Windows 中的官方应用（可在 Windows 设置中单独卸载）".into(),
                "Codex/ChatGPT 登录数据".into(),
                "日志和诊断信息".into(),
            ],
        ),
    };
    match uninstall_entry {
        crate::registry::EntryOwner::This => delete_items.push(match runtime {
            AppRuntime::Portable => "Windows 卸载入口".into(),
            AppRuntime::Official => "中文助手的 Windows 卸载入口".into(),
        }),
        crate::registry::EntryOwner::Other(_) => {
            preserve_items.insert(0, "另一套安装的 Windows 卸载入口".into())
        }
        crate::registry::EntryOwner::Missing => {}
    }
    UninstallConfirmation {
        title: "确认卸载 Codex Windows 中文助手".into(),
        root: root.to_string_lossy().into_owned(),
        delete_items,
        preserve_items,
    }
}

pub fn uninstall_status_for_root(root: &Path) -> UninstallStatus {
    match safety::validate_uninstall_root(root) {
        Ok(()) => UninstallStatus {
            kind: UninstallStatusKind::Ready,
            title: "可以卸载".into(),
            message: "将只删除启动器管理的文件".into(),
        },
        Err(cause) => UninstallStatus {
            kind: UninstallStatusKind::Blocked,
            title: "无法卸载".into(),
            message: format!("拒绝卸载：{cause}"),
        },
    }
}

/// Turn the worker's final summary into the result screen. Only a fully
/// removed install is reported as complete; a launcher that is removed after
/// the window closes is announced as such, and anything left behind is an
/// error listing the paths to delete by hand.
fn uninstall_done_event(summary: UninstallSummary) -> UninstallEvent {
    let show_message = !summary.is_complete() || summary.folder_kept;
    let log_line =
        (!summary.log_path.is_empty()).then(|| format!("卸载日志：{}", summary.log_path));
    let folder = summary.folder.display().to_string();
    let kept_note = summary
        .folder_kept
        .then(|| format!("文件夹 {folder} 中还有其他文件，已保留。"));
    // The hand-off copy this uninstall started. Windows cannot remove it
    // after it finishes, so it is named as a file to delete by hand.
    let copy_note = summary.cleanup_copy.as_ref().map(|copy| {
        format!(
            "删除助手程序要借助一个临时副本，它完成后仍会留在：\n{}\n请在关闭此窗口半分钟后手动删除这个文件。",
            copy.display()
        )
    });
    let (kind, title, lead) = if !summary.leftovers.is_empty() {
        let paths: Vec<_> = summary
            .leftovers
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        (
            UninstallEventKind::Error,
            "卸载未完全完成",
            Some(format!(
                "以下文件未能删除，请关闭中文助手后手动删除（文件夹为空时可一并删除）：\n{}",
                paths.join("\n")
            )),
        )
    } else {
        match summary.launcher {
            LauncherRemoval::Removed => (UninstallEventKind::Done, "卸载完成", None),
            // Handed off only: the exe still exists, so this is pending.
            LauncherRemoval::AfterExit => {
                let launcher = if summary.launcher_path.as_os_str().is_empty() {
                    summary.folder.join("codex-launcher.exe")
                } else {
                    summary.launcher_path.clone()
                };
                let launcher = launcher.display();
                let note = if summary.folder_kept {
                    format!(
                        "助手程序仍在运行，暂未删除：\n{launcher}\n关闭此窗口后会尝试删除这个文件。如果关闭后它仍在，请手动删除它。"
                    )
                } else {
                    format!(
                        "助手程序仍在运行，暂未删除：\n{launcher}\n关闭此窗口后会尝试删除这个文件；文件夹 {folder} 届时为空才会删除。如果关闭后它们仍在，请手动删除该文件，文件夹为空时可一并删除。"
                    )
                };
                (
                    UninstallEventKind::Done,
                    "已卸载，助手程序尚未删除",
                    Some(note),
                )
            }
            LauncherRemoval::AfterReboot => (
                UninstallEventKind::Done,
                "已卸载，重启后删除助手程序",
                Some(if summary.folder_kept {
                    format!(
                        "助手程序已改名为：\n{}\n它会在 Windows 重启后删除。",
                        summary.launcher_path.display()
                    )
                } else {
                    format!(
                        "助手程序已改名为：\n{}\n它会在 Windows 重启后删除；之后文件夹 {folder} 若为空，可以手动删除。",
                        summary.launcher_path.display()
                    )
                }),
            ),
            // `from_report` lists a left-behind launcher as a leftover.
            LauncherRemoval::LeftBehind => (UninstallEventKind::Error, "卸载未完全完成", None),
        }
    };
    let message: Vec<String> = [lead, kept_note, copy_note, log_line.clone()]
        .into_iter()
        .flatten()
        .collect();
    UninstallEvent {
        kind,
        title: title.into(),
        detail: log_line.unwrap_or_else(|| title.to_string()),
        progress: Some(1.0),
        log_path: (!summary.log_path.is_empty()).then_some(summary.log_path),
        message: show_message.then(|| message.join("\n")),
    }
}

pub fn uninstall_event_from_msg(msg: UninstallMsg) -> UninstallEvent {
    match msg {
        UninstallMsg::Phase { phase, detail } => UninstallEvent {
            kind: UninstallEventKind::Phase,
            title: uninstall_phase_title(&phase).into(),
            detail,
            progress: None,
            log_path: None,
            message: None,
        },
        UninstallMsg::Progress(progress) => UninstallEvent {
            kind: UninstallEventKind::Progress,
            title: "卸载进度".into(),
            detail: String::new(),
            progress,
            log_path: None,
            message: None,
        },
        UninstallMsg::Done(summary) => uninstall_done_event(summary),
        UninstallMsg::Error(message) => UninstallEvent {
            kind: UninstallEventKind::Error,
            title: "卸载失败".into(),
            detail: String::new(),
            progress: None,
            log_path: None,
            message: Some(message),
        },
    }
}

pub fn apply_update_action(cfg: &mut Config, action: UpdateAction, latest: &str) {
    updater::apply_defer(cfg, defer_choice(action), latest);
}

pub fn apply_launcher_update_action(cfg: &mut Config, action: LauncherUpdateAction, latest: &str) {
    updater::apply_launcher_defer(cfg, launcher_defer_choice(action), latest);
}

pub fn update_event_from_msg(msg: InstallMsg) -> UpdateEvent {
    match msg {
        InstallMsg::Phase { phase, detail } => UpdateEvent {
            kind: UpdateEventKind::Phase,
            title: update_phase_title(&phase).into(),
            detail: phase_detail(&detail),
            progress: None,
            version: None,
            message: None,
        },
        InstallMsg::Progress(progress) => UpdateEvent {
            kind: UpdateEventKind::Progress,
            title: "更新进度".into(),
            detail: String::new(),
            progress,
            version: None,
            message: None,
        },
        InstallMsg::ProgressDetail {
            phase,
            detail,
            progress,
        } => UpdateEvent {
            kind: UpdateEventKind::Progress,
            title: update_phase_title(&phase).into(),
            detail: phase_detail(&detail),
            progress,
            version: None,
            message: None,
        },
        InstallMsg::Done { version } => UpdateEvent {
            kind: UpdateEventKind::Done,
            title: "更新完成".into(),
            detail: format!("已更新便携版到 {version}"),
            progress: Some(1.0),
            version: Some(version),
            message: None,
        },
        InstallMsg::Error(message) => {
            let cancelled = message == "安装已取消";
            UpdateEvent {
                kind: UpdateEventKind::Error,
                title: if cancelled {
                    "更新已取消"
                } else {
                    "更新失败"
                }
                .into(),
                detail: message.clone(),
                progress: None,
                version: None,
                message: Some(install_error_message(&message)),
            }
        }
    }
}

pub fn launcher_update_event_from_msg(msg: LauncherUpdateMsg) -> LauncherUpdateEvent {
    match msg {
        LauncherUpdateMsg::Phase { phase, detail } => LauncherUpdateEvent {
            kind: LauncherUpdateEventKind::Phase,
            title: launcher_update_phase_title(&phase).into(),
            detail,
            progress: None,
            message: None,
        },
        LauncherUpdateMsg::Progress(progress) => LauncherUpdateEvent {
            kind: LauncherUpdateEventKind::Progress,
            title: "自更新进度".into(),
            detail: String::new(),
            progress,
            message: None,
        },
        LauncherUpdateMsg::Done { version } => LauncherUpdateEvent {
            kind: LauncherUpdateEventKind::Done,
            title: "自更新完成".into(),
            detail: format!("已更新到 v{version}，重启后生效"),
            progress: Some(1.0),
            message: None,
        },
        // `message` is the short Chinese summary shown in the UI; `detail`
        // keeps the raw error so the user can copy it into a report.
        LauncherUpdateMsg::Error(raw) => LauncherUpdateEvent {
            kind: LauncherUpdateEventKind::Error,
            title: "自更新失败".into(),
            message: Some(launcher_apply_error_message(&raw)),
            detail: raw,
            progress: None,
        },
    }
}

pub fn proxy_launch_status(root: &Path, cfg: &Config) -> ProxyLaunchStatus {
    if cfg.runtime == AppRuntime::Official {
        // The registration is read live by the runtime status; this only
        // reports what the config saved.
        return ProxyLaunchStatus {
            managed_install: true,
            runtime: Some(AppRuntime::Official),
            current_version: Some(cfg.current_version.clone()),
            known_latest: cfg.known_latest.clone(),
            can_launch: false,
            codex_exe: None,
            product_name: "ChatGPT".into(),
            running_versions: Vec::new(),
            message: "官方安装由 Windows 管理".into(),
        };
    }
    match version_inventory(root, cfg) {
        Ok(inventory) if !inventory.versions.is_empty() => {
            let exe = proxy::resolve_codex_exe(root, cfg.use_current_junction);
            ProxyLaunchStatus {
                managed_install: true,
                runtime: Some(AppRuntime::Portable),
                current_version: inventory.default_version,
                known_latest: cfg.known_latest.clone(),
                can_launch: exe.is_some(),
                codex_exe: exe.map(|path| path.to_string_lossy().into_owned()),
                product_name: inventory.product_name.clone(),
                running_versions: inventory.running_versions,
                message: format!("可以启动 {}", inventory.product_name),
            }
        }
        _ => ProxyLaunchStatus {
            managed_install: true,
            runtime: Some(AppRuntime::Portable),
            current_version: Some(cfg.current_version.clone()),
            known_latest: cfg.known_latest.clone(),
            can_launch: false,
            codex_exe: None,
            product_name: "Codex".into(),
            running_versions: Vec::new(),
            message: "未找到可启动的 Codex 或 ChatGPT".into(),
        },
    }
}

pub fn version_inventory(root: &Path, cfg: &Config) -> anyhow::Result<VersionInventory> {
    let installed = versions::scan_installed(root)?;
    let running = proxy::running_versions(&root.join("versions"));
    let default_version = installed.first().map(|item| item.version.clone());
    let product_name = installed
        .first()
        .map(|item| item.app_kind.display_name())
        .unwrap_or("Codex")
        .to_string();
    let can_remove = installed.len() > 1;
    let mut running_versions: Vec<String> = running.iter().cloned().collect();
    running_versions.sort();
    let versions = installed
        .into_iter()
        .map(|item| {
            let is_default = default_version.as_deref() == Some(item.version.as_str());
            let is_running = running.contains(&item.version);
            InstalledVersionStatus {
                version: item.version,
                app_kind: item.app_kind,
                product_name: item.app_kind.display_name().to_string(),
                executable: item.executable.to_string_lossy().into_owned(),
                size_bytes: item.size_bytes,
                installed_at_unix: item.installed_at_unix,
                is_default,
                is_running,
                can_delete: can_remove && !is_running,
            }
        })
        .collect();

    Ok(VersionInventory {
        product_name,
        root: root.to_string_lossy().into_owned(),
        default_version,
        running_versions,
        keep_versions: cfg.keep_versions.max(1),
        keep_all_versions: cfg.keep_all_versions,
        update_policy: cfg.update_policy,
        fetcher: bridge_fetcher(cfg.fetcher),
        use_current_junction: cfg.use_current_junction,
        desktop_shortcut_exists: crate::installer::desktop_shortcut_exists(root, cfg.install_mode)?,
        assistant_desktop_shortcut_exists: crate::installer::assistant_desktop_shortcut_exists(
            root,
            cfg.install_mode,
        )?,
        taken_entries: match cfg.runtime {
            AppRuntime::Official => crate::installer::official_entry_conflicts(root),
            AppRuntime::Portable => Vec::new(),
        },
        versions,
    })
}

pub fn persist_version_settings(
    root: &Path,
    cfg: &mut Config,
    request: VersionSettingsRequest,
) -> anyhow::Result<VersionActionResult> {
    if matches!(cfg.update_policy, UpdatePolicy::Never)
        && !matches!(request.update_policy, UpdatePolicy::Never)
    {
        cfg.suppress_until_unix = None;
        cfg.launcher_suppress_until_unix = None;
    }
    cfg.keep_versions = request.keep_versions.max(1);
    cfg.keep_all_versions = request.keep_all_versions;
    cfg.update_policy = request.update_policy;
    cfg.save_runtime(root)?;
    let inventory = version_inventory(root, cfg)?;
    Ok(VersionActionResult {
        applied: true,
        message: "版本策略已保存".into(),
        inventory,
    })
}

pub fn launch_result_from_outcome(outcome: proxy::LaunchOutcome) -> ProxyLaunchResult {
    let focused = matches!(&outcome, proxy::LaunchOutcome::Focused { .. });
    match outcome {
        proxy::LaunchOutcome::Launched { version, app_kind }
        | proxy::LaunchOutcome::Focused { version, app_kind } => ProxyLaunchResult {
            launched: true,
            switch_required: false,
            version: Some(version.clone()),
            product_name: Some(app_kind.display_name().to_string()),
            running_versions: Vec::new(),
            message: if focused {
                format!("已切到 {} 窗口", app_kind.display_name())
            } else {
                format!("已启动 {} {version}", app_kind.display_name())
            },
        },
        proxy::LaunchOutcome::SwitchRequired {
            running_versions,
            target_version,
        } => ProxyLaunchResult {
            launched: false,
            switch_required: true,
            version: Some(target_version.clone()),
            product_name: None,
            message: format!(
                "请先退出 {}，再切换到 {target_version}",
                running_versions.join("、")
            ),
            running_versions,
        },
    }
}

pub fn install_options_from_request(request: InstallRequest) -> Result<InstallOptions, String> {
    let root = request.root.trim();
    if root.is_empty() {
        return Err("请选择安装位置".into());
    }

    let fetcher = core_fetcher(request.fetcher);
    let local_msix = request
        .local_msix
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from);
    if matches!(fetcher, Fetcher::LocalFile) && local_msix.is_none() {
        return Err("使用本地 MSIX 时需要选择文件".into());
    }

    Ok(InstallOptions {
        mode: core_install_mode(request.mode),
        root: PathBuf::from(root),
        create_shortcut: request.create_shortcut,
        create_desktop_shortcut: request.create_desktop_shortcut,
        create_assistant_desktop_shortcut: request.create_assistant_desktop_shortcut,
        register_uninstall: request.register_uninstall,
        keep_versions: request.keep_versions.max(1),
        keep_all_versions: request.keep_all_versions,
        fetcher,
        use_current_junction: request.use_current_junction,
        local_msix,
    })
}

/// Event for a portable install into `root`. The finished event names the
/// app actually installed there (ChatGPT when the package holds both
/// executables), never whatever the running assistant's own folder holds.
pub fn install_event_for_root(root: &Path, msg: InstallMsg) -> InstallEvent {
    let mut event = install_event_from_msg(msg);
    if event.kind == InstallEventKind::Done {
        let version = event.version.clone().unwrap_or_default();
        if let Some(kind) = crate::versions::installed_app_kind(root, &version) {
            let name = kind.display_name();
            event.detail = format!("已安装 {name} 便携版 {version}");
            event.product_name = Some(name.to_string());
        }
    }
    event
}

pub fn install_event_from_msg(msg: InstallMsg) -> InstallEvent {
    match msg {
        InstallMsg::Phase { phase, detail } => InstallEvent {
            kind: InstallEventKind::Phase,
            title: phase_title(&phase).into(),
            detail: phase_detail(&detail),
            progress: None,
            version: None,
            message: None,
            product_name: None,
        },
        InstallMsg::Progress(progress) => InstallEvent {
            kind: InstallEventKind::Progress,
            title: "安装进度".into(),
            detail: String::new(),
            progress,
            version: None,
            message: None,
            product_name: None,
        },
        InstallMsg::ProgressDetail {
            phase,
            detail,
            progress,
        } => InstallEvent {
            kind: InstallEventKind::Progress,
            title: phase_title(&phase).into(),
            detail: phase_detail(&detail),
            progress,
            version: None,
            message: None,
            product_name: None,
        },
        InstallMsg::Done { version } => InstallEvent {
            kind: InstallEventKind::Done,
            title: "安装完成".into(),
            detail: format!("已安装便携版 {version}"),
            progress: Some(1.0),
            version: Some(version),
            message: None,
            product_name: None,
        },
        InstallMsg::Error(message) => {
            let cancelled = message == "安装已取消";
            InstallEvent {
                kind: InstallEventKind::Error,
                title: if cancelled {
                    "安装已取消"
                } else {
                    "安装失败"
                }
                .into(),
                detail: message.clone(),
                progress: None,
                version: None,
                message: Some(install_error_message(&message)),
                product_name: None,
            }
        }
    }
}

pub fn installer_defaults() -> InstallerDefaults {
    InstallerDefaults {
        official_root: installer::official_assistant_root()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        recommended_mode: BridgeInstallMode::User,
        recommended_fetcher: bridge_fetcher(Fetcher::Direct),
        modes: vec![
            install_mode_defaults(InstallMode::Portable),
            install_mode_defaults(InstallMode::User),
            install_mode_defaults(InstallMode::System),
        ],
        fetchers: [Fetcher::Direct, Fetcher::Winget, Fetcher::LocalFile]
            .into_iter()
            .map(bridge_fetcher)
            .collect(),
    }
}

fn install_mode_defaults(mode: InstallMode) -> InstallModeDefaults {
    let user_managed = !matches!(mode, InstallMode::Portable);

    InstallModeDefaults {
        mode: bridge_install_mode(mode),
        label: install_mode_label(mode),
        default_root: installer::default_path(mode).to_string_lossy().into_owned(),
        create_shortcut: user_managed,
        create_desktop_shortcut: user_managed,
        create_assistant_desktop_shortcut: false,
        register_uninstall: user_managed,
        keep_versions: 5,
        keep_all_versions: false,
        use_current_junction: true,
    }
}

fn install_mode_label(mode: InstallMode) -> &'static str {
    match mode {
        // Portable now names the installation method, so the old folder
        // scope is described by where it goes instead.
        InstallMode::Portable => "自选文件夹",
        InstallMode::User => "当前用户",
        InstallMode::System => "所有用户",
    }
}

fn bridge_install_mode(mode: InstallMode) -> BridgeInstallMode {
    match mode {
        InstallMode::Portable => BridgeInstallMode::Portable,
        InstallMode::User => BridgeInstallMode::User,
        InstallMode::System => BridgeInstallMode::System,
    }
}

fn bridge_fetcher(fetcher: Fetcher) -> BridgeFetcher {
    match fetcher {
        Fetcher::Direct => BridgeFetcher::Direct,
        Fetcher::Winget => BridgeFetcher::Winget,
        Fetcher::LocalFile => BridgeFetcher::LocalFile,
    }
}

fn core_install_mode(mode: BridgeInstallMode) -> InstallMode {
    match mode {
        BridgeInstallMode::Portable => InstallMode::Portable,
        BridgeInstallMode::User => InstallMode::User,
        BridgeInstallMode::System => InstallMode::System,
    }
}

fn core_fetcher(fetcher: BridgeFetcher) -> Fetcher {
    match fetcher {
        BridgeFetcher::Direct => Fetcher::Direct,
        BridgeFetcher::Winget => Fetcher::Winget,
        BridgeFetcher::LocalFile => Fetcher::LocalFile,
    }
}

fn defer_choice(action: UpdateAction) -> updater::DeferChoice {
    match action {
        UpdateAction::UpdateNow => updater::DeferChoice::UpdateNow,
        UpdateAction::NotNow => updater::DeferChoice::NotNow,
        UpdateAction::SkipThisVersion => updater::DeferChoice::SkipThisVersion,
        UpdateAction::SnoozeOneDay => updater::DeferChoice::SnoozeOneDay,
        UpdateAction::SnoozeSevenDays => updater::DeferChoice::SnoozeSevenDays,
        UpdateAction::Never => updater::DeferChoice::Never,
    }
}

fn launcher_defer_choice(action: LauncherUpdateAction) -> updater::LauncherDeferChoice {
    match action {
        LauncherUpdateAction::UpdateNow => updater::LauncherDeferChoice::ApplyUpdate,
        LauncherUpdateAction::ViewRelease => updater::LauncherDeferChoice::ViewRelease,
        LauncherUpdateAction::NotNow => updater::LauncherDeferChoice::NotNow,
        LauncherUpdateAction::SkipThisVersion => updater::LauncherDeferChoice::SkipThisVersion,
        LauncherUpdateAction::SnoozeOneDay => updater::LauncherDeferChoice::SnoozeOneDay,
        LauncherUpdateAction::SnoozeSevenDays => updater::LauncherDeferChoice::SnoozeSevenDays,
        LauncherUpdateAction::Never => updater::LauncherDeferChoice::Never,
    }
}

fn phase_title(phase: &str) -> &'static str {
    match phase {
        "Elevating" => "正在请求管理员权限",
        "Downloading" => "正在下载",
        "Copying" => "正在复制本地安装包",
        "Extracting" => "正在解压",
        "Finalizing" => "正在完成",
        "Detecting" => "正在确认官方安装",
        "Validating" => "正在检查助手目录",
        "Integrating" => "正在创建快捷方式",
        _ => "正在安装",
    }
}

fn update_phase_title(phase: &str) -> &'static str {
    match phase {
        "Elevating" => "正在请求管理员权限",
        "Downloading" => "正在下载更新",
        "Extracting" => "正在解压更新",
        "Finalizing" => "正在完成更新",
        _ => "正在更新",
    }
}

fn launcher_update_phase_title(phase: &str) -> &'static str {
    match phase {
        "Downloading launcher" => "正在下载启动器",
        "Verifying" => "正在校验 SHA-256",
        "Smoke-testing" => "正在运行自检",
        "Installing" => "正在替换启动器",
        _ => "正在自更新",
    }
}

fn launcher_error_title(message: &str) -> &'static str {
    if is_github_rate_limit_error(message) {
        return "检查启动器更新受限";
    }
    "检查启动器更新失败"
}

fn skip_message(reason: &str, subject: &str) -> String {
    if reason == "update_policy = never" {
        return "已关闭自动检查更新".into();
    }
    if reason.contains("skipped by user") {
        return format!("已跳过这个{subject}版本");
    }
    if reason.contains("suppressed") {
        return format!("已暂缓{subject}更新提醒");
    }
    if reason == "within cooldown" {
        return "已按设置检查，稍后会自动再检查".into();
    }
    format!("暂不检查{subject}更新")
}

fn install_error_message(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("msix file does not exist") {
        return "找不到所选的本地 MSIX 文件，请重新选择。".into();
    }
    if lower.contains("file is not an .msix or .msixbundle") {
        return "所选文件不是 .msix 或 .msixbundle 安装包，请重新选择。".into();
    }
    if lower.contains("store msix moniker") {
        return "无法从文件名识别版本。请保留 Microsoft Store 原始文件名，例如 OpenAI.Codex_26.422.2437.0_x64__2p2nqsd0c76g0.msix。".into();
    }
    if lower.contains("rename ")
        && lower.contains(".partial -> ")
        && (lower.ends_with("(os error 5)") || lower.ends_with("(os error 32)"))
    {
        return "安装包已解压，但 Windows 无法重命名版本目录。请关闭正在使用该目录的程序后重试。若仍失败，请检查安装目录的修改权限。".into();
    }
    if lower.contains("winget download failed") {
        return "winget 下载失败，请查看错误详情后重试。".into();
    }
    if lower.contains("winget is not available") || lower.contains("failed to invoke winget") {
        return "本机无法运行 winget，请查看错误详情。".into();
    }
    let sending = lower.contains("error sending request");
    let body = lower.contains("request or response body error");
    let decoding = lower.contains("error decoding response body");
    if sending || body || decoding {
        if lower.contains("certificate") {
            return "下载连接的证书验证失败，请检查网络环境后重试。".into();
        }
        if lower.contains("timed out") {
            return "下载超时，请检查网络后重试。".into();
        }
        if body
            || lower.contains("error reading a body from connection")
            || lower.contains("connection closed before message completed")
        {
            return "下载过程中网络连接中断，请检查网络后重试。".into();
        }
        if sending {
            return "无法连接下载服务器，请检查网络后重试。".into();
        }
    }
    if lower.contains("http status client error") || lower.contains("http status server error") {
        return "下载服务器返回错误，请稍后重试。".into();
    }
    raw.into()
}

fn launcher_error_message(message: &str) -> String {
    if is_github_rate_limit_error(message) {
        return "GitHub 暂时限制了未登录接口请求，稍后会自动重试。".into();
    }
    message.into()
}

fn launcher_apply_error_message(raw: &str) -> String {
    if is_github_rate_limit_error(raw) {
        return "GitHub 暂时限制了未登录接口请求，请稍后重试。当前版本未改动。".into();
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("sha-256 mismatch") {
        return "下载的文件校验失败，当前版本未改动。".into();
    }
    if lower.contains("smoke-test") || lower.contains("--self-test") {
        return "新版本自检未通过，当前版本未改动。".into();
    }
    if lower.contains("replacing running launcher") {
        return "替换启动器文件失败，可能没有写入权限，当前版本未改动。".into();
    }
    if lower.contains("downloading") || lower.contains("fetching") {
        return "下载新版本失败，请检查网络后重试。当前版本未改动。".into();
    }
    "自更新失败，当前版本未改动。".into()
}

fn is_github_rate_limit_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("403") && lower.contains("rate limit")
}

fn uninstall_phase_title(phase: &str) -> &'static str {
    match phase {
        "Elevating" => "正在请求管理员权限",
        "Validating install" => "正在校验安装目录",
        "Terminating Codex" => "正在结束 Codex 进程",
        "Removing shortcuts" => "正在移除开始菜单和桌面快捷方式",
        "Removing registry entries" => "正在移除 Windows 卸载入口",
        "Removing versions/current junction" => "正在移除 current 入口",
        "Deleting files" => "正在删除文件",
        "Deleting versioned installs" => "正在删除已安装版本",
        "Deleting download cache" => "正在删除下载缓存",
        "Removing config" => "正在移除启动器配置",
        "Finalizing" => "正在完成卸载",
        _ => "正在卸载",
    }
}

fn phase_detail(detail: &str) -> String {
    match detail {
        "via Direct" => "通过直连 Microsoft Store".into(),
        "via Winget" => "通过 winget".into(),
        "via LocalFile" => "通过本地 MSIX".into(),
        _ if detail.starts_with("version ") => {
            format!("版本 {}", detail.trim_start_matches("version "))
        }
        _ => detail.into(),
    }
}
