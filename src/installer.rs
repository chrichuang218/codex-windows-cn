//! Installer orchestration. Runs in a worker thread so the Slint event
//! loop stays responsive; posts [`InstallMsg`] updates back via a
//! user-provided callback.
//!
//! Steps executed:
//!   1. Download MSIX (Direct or Winget) into `<root>/downloads/`
//!   2. Extract `app/` subtree into `<root>/versions/<ver>/`
//!   3. Copy current launcher exe to `<root>/codex-launcher.exe` (so the
//!      stub lives next to updater.json and can proxy-launch later)
//!   4. Write `<root>/updater.json`
//!   5. Prune old versions to `keep_versions`
//!
//! Shortcuts / registry / UAC elevation are intentionally NOT here — they
//! live in their own modules alongside the rest of the Windows-integration goo.

use crate::config::{AppRuntime, Config, InstallMode, UpdatePolicy};
use crate::dialogs;
use crate::extract;
use crate::junction;
use crate::registry;
use crate::shortcut;
use crate::store::{self, DownloadResult, Fetcher};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const MIN_UPDATE_EXTRACT_VISIBLE: Duration = Duration::from_millis(900);
const DIRECT_DOWNLOAD_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub mode: InstallMode,
    pub root: PathBuf,
    pub create_shortcut: bool,
    pub create_desktop_shortcut: bool,
    pub create_assistant_desktop_shortcut: bool,
    /// Write the Add/Remove Programs registry entry so the user can
    /// uninstall via Windows Settings → Apps. Off by default for Portable.
    pub register_uninstall: bool,
    pub keep_versions: u32,
    pub keep_all_versions: bool,
    pub fetcher: Fetcher,
    /// Create `versions/current` junction pointing at the newest install.
    pub use_current_junction: bool,
    /// For LocalFile fetcher — user-supplied MSIX path. Ignored otherwise.
    pub local_msix: Option<PathBuf>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum InstallMsg {
    /// Phase name (e.g. "Downloading", "Extracting") + detail line.
    Phase { phase: String, detail: String },
    /// Fraction in [0.0, 1.0]. Use `None` for indeterminate.
    Progress(Option<f32>),
    /// Progress with its own phase/detail so polling the last event is enough
    /// to render a useful UI.
    ProgressDetail {
        phase: String,
        detail: String,
        progress: Option<f32>,
    },
    /// Installation finished successfully. Carries the installed version.
    Done { version: String },
    /// Installation failed. Carries a user-readable error message.
    Error(String),
}

/// Default install path for a given mode. Caller can override via UI.
pub fn default_path(mode: InstallMode) -> PathBuf {
    match mode {
        InstallMode::Portable => std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("CodexPortable"),
        InstallMode::User => directories::BaseDirs::new()
            .map(|d| d.data_local_dir().join("Codex"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public\Codex")),
        InstallMode::System => PathBuf::from(r"C:\Program Files\Codex"),
    }
}

/// Folder name of the assistant when it manages the official package. It is
/// deliberately different from every portable default so choosing the
/// official runtime never lands on an existing portable root.
pub const OFFICIAL_ROOT_DIR: &str = "CodexWindowsCN";

/// Default assistant home for the official runtime: the current user's
/// `%LOCALAPPDATA%\Programs\CodexWindowsCN`. The wizard may place the
/// assistant elsewhere ([`resolve_official_root`]); an installed assistant
/// always works in its own folder. The Windows package itself lives in a
/// folder managed by Windows and is never touched.
pub fn official_assistant_root() -> Result<PathBuf> {
    let base = directories::BaseDirs::new().context("无法定位当前用户的本地应用数据目录")?;
    Ok(base
        .data_local_dir()
        .join("Programs")
        .join(OFFICIAL_ROOT_DIR))
}

#[derive(Debug, Clone)]
pub struct OfficialSetupOptions {
    pub root: PathBuf,
    pub create_shortcut: bool,
    pub create_desktop_shortcut: bool,
    pub create_assistant_desktop_shortcut: bool,
    pub register_uninstall: bool,
}

impl OfficialSetupOptions {
    /// Only writes files inside `root`: no shortcuts, no registry entry.
    pub fn files_only(root: PathBuf) -> Self {
        Self {
            root,
            create_shortcut: false,
            create_desktop_shortcut: false,
            create_assistant_desktop_shortcut: false,
            register_uninstall: false,
        }
    }
}

const LAUNCHER_NEW: &str = "codex-launcher.new.exe";
const LAUNCHER_OLD: &str = "codex-launcher.old.exe";

/// What an entry of an official assistant folder is, by its exact name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OfficialRootEntry {
    /// `updater.json`.
    Config,
    /// `official-packages`; inside it a file is the assistant's only by its
    /// receipt (see `official_package`).
    Packages,
    /// `codex-launcher.exe`, or the `.new` / `.old` copies a self-update
    /// leaves. Setup replaces the first and a later start deletes the other
    /// two, so they are the assistant's only next to its own config.
    Launcher,
    /// A write probe or a launcher queued for restart delete. Never opened
    /// or written again.
    Leftover,
    /// Anything else, including other names that merely start like the
    /// launcher's: the folder holds someone else's files.
    Foreign,
}

fn official_root_entry(name: &str) -> OfficialRootEntry {
    let lower = name.to_ascii_lowercase();
    if lower == crate::config::CONFIG_FILENAME {
        OfficialRootEntry::Config
    } else if lower == crate::official_package::CACHE_DIR {
        OfficialRootEntry::Packages
    } else if [
        crate::cleanup::LAUNCHER_FILE_NAME,
        LAUNCHER_NEW,
        LAUNCHER_OLD,
    ]
    .contains(&&*lower)
    {
        OfficialRootEntry::Launcher
    } else if crate::official_location::is_write_check_name(&lower)
        || crate::cleanup::is_reboot_delete_name(&lower)
    {
        OfficialRootEntry::Leftover
    } else {
        OfficialRootEntry::Foreign
    }
}

/// `path` is the program running now: setting up "over" it copies nothing.
fn is_running_launcher(path: &Path) -> bool {
    std::env::current_exe().is_ok_and(|exe| same_file(&exe, path))
}

/// Refuse roots holding a portable install or files that are not the
/// assistant's. Returns the existing official config so re-running setup
/// keeps the user's update preferences.
///
/// Only an official `updater.json` makes the launcher files there the
/// assistant's. Without it a `codex-launcher.exe` is accepted only when it
/// is the running assistant itself; anyone else's program of that name is
/// never overwritten. None of the names the assistant writes through may be
/// a link or junction, so nothing outside the folder is overwritten either.
pub fn check_official_root(root: &Path) -> Result<Option<Config>> {
    if !root.exists() {
        return Ok(None);
    }
    anyhow::ensure!(root.is_dir(), "{} 不是文件夹，已停止设置", root.display());
    anyhow::ensure!(
        !root.join("versions").exists(),
        "{} 中已有便携版本，为避免覆盖已停止设置",
        root.display()
    );
    let mut launchers = Vec::new();
    for entry in std::fs::read_dir(root).with_context(|| format!("无法读取 {}", root.display()))?
    {
        let name = entry?.file_name();
        let name = name.to_string_lossy().into_owned();
        let kind = official_root_entry(&name);
        anyhow::ensure!(
            kind != OfficialRootEntry::Foreign,
            "{} 中已有其他文件（{name}），为避免覆盖已停止设置",
            root.display()
        );
        anyhow::ensure!(
            !crate::official_location::is_link(&root.join(&name)),
            "{} 中的 {name} 是链接或重定向，为保护它指向的文件已停止设置，请换一个位置",
            root.display()
        );
        if kind == OfficialRootEntry::Launcher {
            launchers.push(name);
        }
    }
    let config_path = root.join(crate::config::CONFIG_FILENAME);
    if !config_path.exists() {
        for name in launchers {
            let path = root.join(&name);
            let running = name.eq_ignore_ascii_case(crate::cleanup::LAUNCHER_FILE_NAME)
                && is_running_launcher(&path);
            anyhow::ensure!(
                running,
                "{} 中已有同名程序 {name}，但没有中文助手的设置，无法确认它属于中文助手。为避免覆盖，已停止设置；请换一个位置，或确认这个文件不再需要后自行移走",
                root.display()
            );
        }
        return Ok(None);
    }
    let existing = Config::load(&config_path)
        .with_context(|| format!("{} 中的配置无法识别，为避免覆盖已停止设置", root.display()))?;
    anyhow::ensure!(
        existing.runtime == AppRuntime::Official,
        "{} 已是便携版安装，为避免覆盖已停止设置",
        root.display()
    );
    Ok(Some(existing))
}

pub use crate::official_location::Policy as OfficialRootPolicy;

/// Read and check a folder the wizard chose for the official assistant.
/// Returns the folder as the assistant will use it and, when it already
/// holds an official setup, that config (its settings are kept).
pub fn resolve_official_root(
    text: &str,
    policy: &OfficialRootPolicy,
) -> Result<(PathBuf, Option<Config>)> {
    let root = crate::official_location::parse(text).map_err(anyhow::Error::msg)?;
    let existing = check_official_location(&root, policy)?;
    Ok((root, existing))
}

/// Location rules for an official assistant folder, then
/// [`check_official_root`] for what is already inside it. A folder inside
/// another installation of the assistant (portable or official) is refused:
/// its uninstall and the two sets of entry points would get mixed up.
pub fn check_official_location(root: &Path, policy: &OfficialRootPolicy) -> Result<Option<Config>> {
    crate::official_location::check_location(root, policy).map_err(anyhow::Error::msg)?;
    for ancestor in root.ancestors().skip(1) {
        let config = ancestor.join(crate::config::CONFIG_FILENAME);
        if config.is_file() && Config::load(&config).is_ok() {
            anyhow::bail!(
                "{} 是另一套中文助手的安装文件夹，不能把官方安装的助手放在其中，请换一个位置",
                ancestor.display()
            );
        }
    }
    check_official_root(root)
}

/// Create the chosen folder if needed and make sure it can be written
/// without administrator rights. Returns the folders created for it, so an
/// abandoned choice can be removed with [`release_official_root`].
pub fn ensure_official_root_writable(root: &Path) -> Result<Vec<PathBuf>> {
    crate::official_location::ensure_writable(root).map_err(anyhow::Error::msg)
}

/// The folder suggested after the user picked `picked` in the folder
/// dialog: the picked folder itself when it is already named
/// `CodexWindowsCN` or holds an official setup, otherwise a new
/// `CodexWindowsCN` inside it, so the assistant never spreads its files into
/// a folder shared with other things.
pub fn suggest_official_root(picked: &Path) -> PathBuf {
    let named = picked
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(OFFICIAL_ROOT_DIR));
    if named || matches!(check_official_root(picked), Ok(Some(_))) {
        return picked.to_path_buf();
    }
    picked.join(OFFICIAL_ROOT_DIR)
}

/// A folder chosen earlier in the wizard and then replaced by another one:
/// remove the packages and staging folders the assistant left there (by the
/// usual ownership rules), then the folders created for that choice if they
/// are empty. A folder holding a setup (`updater.json`) is left alone, and
/// nothing someone else put there is deleted.
pub fn release_official_root(root: &Path, created: &[PathBuf]) -> Vec<PathBuf> {
    if root.join(crate::config::CONFIG_FILENAME).exists() {
        return Vec::new();
    }
    let mut removed = crate::official_package::prune(root, None);
    removed.extend(crate::official_location::remove_empty_created(created));
    removed
}

/// A Windows entry point official setup may create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OfficialEntry {
    StartMenu,
    Desktop,
    AssistantDesktop,
    Uninstall,
}

impl OfficialEntry {
    pub const ALL: [OfficialEntry; 4] = [
        OfficialEntry::StartMenu,
        OfficialEntry::Desktop,
        OfficialEntry::AssistantDesktop,
        OfficialEntry::Uninstall,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OfficialEntry::StartMenu => "开始菜单快捷方式",
            OfficialEntry::Desktop => "ChatGPT 桌面快捷方式",
            OfficialEntry::AssistantDesktop => "中文助手桌面快捷方式",
            OfficialEntry::Uninstall => "Windows 卸载入口",
        }
    }

    fn requested(self, opts: &OfficialSetupOptions) -> bool {
        match self {
            OfficialEntry::StartMenu => opts.create_shortcut,
            OfficialEntry::Desktop => opts.create_desktop_shortcut,
            OfficialEntry::AssistantDesktop => opts.create_assistant_desktop_shortcut,
            OfficialEntry::Uninstall => opts.register_uninstall,
        }
    }
}

/// Entry points already used by another installation, for example an
/// existing portable assistant's `ChatGPT.lnk`. Official setup keeps them.
/// An entry that cannot be read is treated as used, never overwritten.
pub fn official_entry_conflicts(root: &Path) -> Vec<OfficialEntry> {
    let mode = InstallMode::User;
    let target = root.join("codex-launcher.exe");
    let taken_link = |link: Result<Option<PathBuf>>, arguments: &str| match link {
        Ok(Some(link)) => {
            link.exists() && !shortcut::is_owned(&link, &target, arguments).unwrap_or(false)
        }
        Ok(None) => false,
        Err(_) => true,
    };
    OfficialEntry::ALL
        .into_iter()
        .filter(|entry| match entry {
            OfficialEntry::StartMenu => taken_link(shortcut::link_path(mode), ""),
            OfficialEntry::Desktop => taken_link(
                shortcut::desktop_link_path(mode).map(Some),
                "--launch-latest",
            ),
            OfficialEntry::AssistantDesktop => {
                taken_link(shortcut::assistant_desktop_link_path(mode).map(Some), "")
            }
            OfficialEntry::Uninstall => !matches!(
                registry::owner(mode, AppRuntime::Official, root),
                Ok(registry::EntryOwner::Missing | registry::EntryOwner::This)
            ),
        })
        .collect()
}

/// What official setup did with the Windows entry points it was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfficialSetupReport {
    pub version: String,
    /// Requested but already used by another installation; left as is.
    pub kept: Vec<OfficialEntry>,
    /// Requested but could not be written.
    pub failed: Vec<(OfficialEntry, String)>,
}

impl OfficialSetupReport {
    /// A short note for the completion screen; `None` when everything asked
    /// for was created.
    pub fn note(&self) -> Option<String> {
        let mut parts = Vec::new();
        if !self.kept.is_empty() {
            let names: Vec<_> = self.kept.iter().map(|entry| entry.label()).collect();
            parts.push(format!(
                "{}已由另一套安装使用，已保留原样",
                names.join("、")
            ));
        }
        if !self.failed.is_empty() {
            let names: Vec<_> = self.failed.iter().map(|(entry, _)| entry.label()).collect();
            // Only the two desktop shortcuts can be recreated from settings.
            let retry_in_settings = self.failed.iter().all(|(entry, _)| {
                matches!(
                    entry,
                    OfficialEntry::Desktop | OfficialEntry::AssistantDesktop
                )
            });
            parts.push(if retry_in_settings {
                format!("{}未能创建，可稍后在设置页重试", names.join("、"))
            } else {
                format!("{}未能创建", names.join("、"))
            });
        }
        (!parts.is_empty()).then(|| parts.join("；"))
    }
}

/// Persist the official choice for an already registered package. Nothing is
/// downloaded or extracted and no `versions` directory is created.
///
/// Windows entry points already used by another installation are kept and
/// reported, never overwritten; failures are reported instead of shown as
/// modal errors. The saved config only records an uninstall entry that was
/// actually written.
pub fn setup_official(
    opts: &OfficialSetupOptions,
    registered_version: &str,
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
) -> Result<OfficialSetupReport> {
    let requested: Vec<_> = OfficialEntry::ALL
        .into_iter()
        .filter(|entry| entry.requested(opts))
        .collect();
    let conflicts = if requested.is_empty() {
        Vec::new()
    } else {
        official_entry_conflicts(&opts.root)
    };
    setup_official_with(opts, registered_version, &conflicts, on_msg, &mut |entry| {
        let mode = InstallMode::User;
        match entry {
            OfficialEntry::StartMenu => write_start_menu_shortcut(&opts.root, mode),
            OfficialEntry::Desktop => {
                create_or_update_desktop_shortcut(&opts.root, mode, AppRuntime::Official, false)
            }
            OfficialEntry::AssistantDesktop => {
                create_or_update_assistant_desktop_shortcut(&opts.root, mode)
            }
            OfficialEntry::Uninstall => write_registry(
                &opts.root,
                mode,
                AppRuntime::Official,
                env!("CARGO_PKG_VERSION"),
            ),
        }
    })
}

/// [`setup_official`] with the Windows integration supplied by the caller, so
/// the decision logic can be exercised in an isolated folder without touching
/// real shortcuts or the registry.
pub fn setup_official_with(
    opts: &OfficialSetupOptions,
    registered_version: &str,
    conflicts: &[OfficialEntry],
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
    integrate: &mut dyn FnMut(OfficialEntry) -> Result<()>,
) -> Result<OfficialSetupReport> {
    anyhow::ensure!(
        !registered_version.trim().is_empty(),
        "未读取到官方安装的版本"
    );
    emit_progress_detail(on_msg, "Validating", "正在检查助手目录。", None)?;
    let existing = check_official_root(&opts.root)?;
    std::fs::create_dir_all(&opts.root)
        .with_context(|| format!("无法创建助手目录 {}", opts.root.display()))?;

    emit_progress_detail(on_msg, "Finalizing", "正在写入助手和配置。", None)?;
    let placed = place_official_launcher(&opts.root, existing.is_some())?;
    let fresh = existing.is_none();
    let mut cfg = existing.unwrap_or_else(|| Config {
        install_mode: InstallMode::User,
        runtime: AppRuntime::Official,
        current_version: String::new(),
        update_policy: UpdatePolicy::Always,
        last_check_unix: None,
        last_launcher_check_unix: None,
        suppress_until_unix: None,
        known_latest: None,
        skipped_version: None,
        keep_versions: 1,
        keep_all_versions: false,
        fetcher: Fetcher::Direct,
        use_current_junction: false,
        register_uninstall: false,
        known_latest_launcher: None,
        skipped_launcher_version: None,
        launcher_suppress_until_unix: None,
    });
    cfg.install_mode = InstallMode::User;
    cfg.runtime = AppRuntime::Official;
    cfg.current_version = registered_version.to_string();
    cfg.use_current_junction = false;
    // A new config starts without an uninstall entry; it is recorded only
    // once the entry is actually written. Uninstall still checks that the
    // entry points here before removing it.
    if let Err(cause) = cfg.save_install(&opts.root) {
        // A launcher without its config would look like someone else's
        // program to the next attempt; take back the copy made just now.
        if fresh && placed {
            let _ = std::fs::remove_file(opts.root.join(crate::cleanup::LAUNCHER_FILE_NAME));
        }
        return Err(cause.context(format!("无法写入 {} 中的助手设置", opts.root.display())));
    }

    let mut report = OfficialSetupReport {
        version: cfg.current_version.clone(),
        ..OfficialSetupReport::default()
    };
    let requested: Vec<_> = OfficialEntry::ALL
        .into_iter()
        .filter(|entry| entry.requested(opts))
        .collect();
    if !requested.is_empty() {
        emit_progress_detail(on_msg, "Integrating", "正在创建快捷方式和卸载入口。", None)?;
    }
    for entry in requested {
        if conflicts.contains(&entry) {
            report.kept.push(entry);
            continue;
        }
        match integrate(entry) {
            Ok(()) if entry == OfficialEntry::Uninstall => {
                cfg.register_uninstall = true;
                cfg.save_install(&opts.root)?;
            }
            Ok(()) => {}
            Err(cause) => report.failed.push((entry, format!("{cause:#}"))),
        }
    }
    Ok(report)
}

/// Synchronous install. Call from a worker thread. `on_msg` is invoked
/// with phase/progress updates AND the final Done/Error — callers should
/// treat a Done or Error as the last message they'll ever see.
pub fn run(opts: InstallOptions, on_msg: impl Fn(InstallMsg) + Send + 'static) {
    let report = |msg| {
        on_msg(msg);
        Ok(())
    };
    match run_inner(&opts, &report, None, PostWorkMode::Background) {
        Ok(version) => on_msg(InstallMsg::Done { version }),
        Err(e) => on_msg(InstallMsg::Error(format!("{:#}", e))),
    }
}

pub fn run_cancellable(
    opts: InstallOptions,
    cancel: Arc<AtomicBool>,
    on_msg: impl Fn(InstallMsg) + Send + 'static,
) {
    let report = |msg| {
        on_msg(msg);
        Ok(())
    };
    match run_inner(
        &opts,
        &report,
        Some(cancel.as_ref()),
        PostWorkMode::Background,
    ) {
        Ok(version) => on_msg(InstallMsg::Done { version }),
        Err(e) => on_msg(InstallMsg::Error(format!("{:#}", e))),
    }
}

/// Run a System install inside the one-shot elevated helper. Post-install
/// Windows integration must finish before the helper process exits.
pub fn run_elevated(
    opts: InstallOptions,
    on_msg: impl Fn(InstallMsg) -> Result<()>,
) -> Result<String> {
    run_inner(&opts, &on_msg, None, PostWorkMode::Inline)
}

/// Update an existing install in-place. Loads `<root>/updater.json`, downloads
/// and extracts the latest MSIX, updates `current_version`, `known_latest`,
/// and `last_check_unix`, then prunes. Does NOT replace the launcher exe
/// (we're running from it). Does NOT change install_mode / keep_versions / etc.
pub fn update(root: std::path::PathBuf, on_msg: impl Fn(InstallMsg) + Send + 'static) {
    let report = |msg| {
        on_msg(msg);
        Ok(())
    };
    match update_inner(&root, &report, PostWorkMode::Background) {
        Ok(version) => on_msg(InstallMsg::Done { version }),
        Err(e) => on_msg(InstallMsg::Error(format!("{:#}", e))),
    }
}

/// Run a System update inside the one-shot elevated helper. Post-update
/// Windows integration must finish before the helper process exits.
pub fn update_elevated(root: PathBuf, on_msg: impl Fn(InstallMsg) -> Result<()>) -> Result<String> {
    update_inner(&root, &on_msg, PostWorkMode::Inline)
}

#[derive(Clone, Copy)]
enum PostWorkMode {
    Background,
    Inline,
}

fn update_inner(
    root: &Path,
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
    post_work_mode: PostWorkMode,
) -> Result<String> {
    // load_runtime, not load — the per-user state overlay (System installs)
    // holds runtime-current values like update_policy, skipped_version,
    // launcher_suppress_until_unix. save_install below clears the overlay,
    // so we must merge it in first or those choices vanish post-update.
    let cfg = Config::load_runtime(root)
        .with_context(|| format!("loading existing config at {}", root.display()))?;
    anyhow::ensure!(
        cfg.runtime == AppRuntime::Portable,
        "官方安装通过“下载更新”交给 Windows 安装，助手不会改为下载便携版"
    );

    let downloads = root.join("downloads");
    std::fs::create_dir_all(&downloads)?;

    let update_fetcher = configured_update_fetcher(cfg.fetcher);
    emit_progress_detail(
        on_msg,
        "Downloading",
        &download_start_detail(update_fetcher),
        None,
    )?;

    let result = download_with_retry(update_fetcher, on_msg, None, |progress| {
        store::download_latest(
            update_fetcher,
            store::PRODUCT_ID_CODEX,
            &downloads,
            progress,
        )
    })?;

    install_downloaded_update(root, result, on_msg, post_work_mode)
}

fn install_downloaded_update(
    root: &Path,
    result: DownloadResult,
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
    post_work_mode: PostWorkMode,
) -> Result<String> {
    emit_progress_detail(
        on_msg,
        "Extracting",
        &format!("正在准备解压 Codex {}。", result.version),
        None,
    )?;

    let extract_started = Instant::now();
    let boxed = BoxedFn(on_msg, None);
    extract::extract_app(
        &result.msix_path,
        root,
        &result.version,
        &mut |done, total| boxed.progress_entries(done, total),
    )?;
    let elapsed = extract_started.elapsed();
    if elapsed < MIN_UPDATE_EXTRACT_VISIBLE {
        std::thread::sleep(MIN_UPDATE_EXTRACT_VISIBLE - elapsed);
    }

    emit_progress_detail(on_msg, "Finalizing", "正在写入更新配置。", None)?;

    // Reload just before committing so settings changed while the large
    // download/extract was running are preserved instead of being overwritten
    // by the snapshot loaded at update start.
    let mut cfg = Config::load_runtime(root)
        .with_context(|| format!("reloading runtime config at {}", root.display()))?;
    cfg.current_version = result.version.clone();
    cfg.known_latest = Some(result.version.clone());
    cfg.suppress_until_unix = None;
    cfg.last_check_unix = Some(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    // Update flow is elevated for System (UAC re-spawn) and runs in user
    // context for User/Portable, so install-root write is always available
    // here. save_install also clears any stale per-user state overlay so
    // the freshly-written install-root config takes effect on next launch.
    cfg.save_install(root)?;

    // At this point the update is usable: the new version is extracted and
    // updater.json points at it. Keep Windows shell integration and cleanup
    // out of the critical path so slow AV / registry / shortcut work cannot
    // leave the UI stuck on the final progress screen.
    let post_update = PostUpdateWork {
        root: root.to_path_buf(),
        version: result.version.clone(),
        mode: cfg.install_mode,
        register_uninstall: cfg.register_uninstall,
        keep_versions: cfg.keep_versions,
        keep_all_versions: cfg.keep_all_versions,
        use_current_junction: cfg.use_current_junction,
        msix_path: result.msix_path.clone(),
    };
    match post_work_mode {
        PostWorkMode::Background => {
            std::thread::spawn(move || run_post_update_work(post_update));
        }
        PostWorkMode::Inline => run_post_update_work(post_update),
    }

    Ok(result.version)
}

fn run_inner(
    opts: &InstallOptions,
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
    cancel: Option<&AtomicBool>,
    post_work_mode: PostWorkMode,
) -> Result<String> {
    check_cancel(cancel)?;
    check_portable_root(&opts.root)?;
    std::fs::create_dir_all(&opts.root)
        .with_context(|| format!("creating install root {}", opts.root.display()))?;
    let downloads = opts.root.join("downloads");
    std::fs::create_dir_all(&downloads)?;

    // --- 1. Download (or copy the selected local package) -------------------
    emit_progress_detail(
        on_msg,
        download_phase(opts.fetcher),
        &download_start_detail(opts.fetcher),
        None,
    )?;

    let result = match opts.fetcher {
        Fetcher::LocalFile => {
            check_cancel(cancel)?;
            let src = opts
                .local_msix
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("LocalFile fetcher needs a file path"))?;
            let on_msg_clone = BoxedFn(on_msg, cancel);
            store::local_file::from_file(src, &downloads, &mut |done, total| {
                on_msg_clone.progress_bytes_in(COPYING_PHASE, done, total, None)
            })?
        }
        _ => {
            check_cancel(cancel)?;
            download_with_retry(opts.fetcher, on_msg, cancel, |progress| {
                store::download_latest(opts.fetcher, store::PRODUCT_ID_CODEX, &downloads, progress)
            })?
        }
    };

    // --- 2. Extract ---------------------------------------------------------
    emit_progress_detail(
        on_msg,
        "Extracting",
        &format!("正在准备解压 Codex {}。", result.version),
        None,
    )?;

    check_cancel(cancel)?;
    let on_msg_clone = BoxedFn(on_msg, cancel);
    extract::extract_app(
        &result.msix_path,
        &opts.root,
        &result.version,
        &mut |done, total| on_msg_clone.progress_entries(done, total),
    )?;

    // --- 3. Place launcher stub --------------------------------------------
    emit_progress_detail(on_msg, "Finalizing", "正在写入启动器和配置。", None)?;

    check_cancel(cancel)?;
    place_launcher(&opts.root)?;

    // --- 4. Write config ----------------------------------------------------
    let cfg = Config {
        install_mode: opts.mode,
        runtime: AppRuntime::Portable,
        current_version: result.version.clone(),
        update_policy: UpdatePolicy::Always,
        last_check_unix: None,
        last_launcher_check_unix: None,
        suppress_until_unix: None,
        known_latest: Some(result.version.clone()),
        skipped_version: None,
        keep_versions: opts.keep_versions.max(1),
        keep_all_versions: opts.keep_all_versions,
        fetcher: match opts.fetcher {
            Fetcher::LocalFile => Fetcher::Direct, // don't persist LocalFile
            f => f,
        },
        use_current_junction: opts.use_current_junction,
        register_uninstall: opts.register_uninstall,
        known_latest_launcher: None,
        skipped_launcher_version: None,
        launcher_suppress_until_unix: None,
    };
    // Initial install runs elevated for System mode, so install-root
    // write always succeeds. save_install also clears any stale state
    // overlay from a previous install at this same root.
    check_cancel(cancel)?;
    cfg.save_install(&opts.root)?;

    // --- 5. Best-effort Windows integration + cleanup -----------------------
    //
    // At this point the install is usable: Codex is extracted, the launcher is
    // in place, and updater.json is written. Junctions, shortcuts, registry
    // metadata, pruning, and MSIX cleanup are useful polish, but should not be
    // allowed to keep the UI stuck on the final progress screen if Windows
    // shell integration or antivirus is slow.
    let post_install = PostInstallWork {
        root: opts.root.clone(),
        version: result.version.clone(),
        mode: opts.mode,
        create_shortcut: opts.create_shortcut,
        create_desktop_shortcut: opts.create_desktop_shortcut,
        create_assistant_desktop_shortcut: opts.create_assistant_desktop_shortcut,
        register_uninstall: opts.register_uninstall,
        keep_versions: cfg.keep_versions,
        keep_all_versions: cfg.keep_all_versions,
        use_current_junction: cfg.use_current_junction,
        msix_path: result.msix_path.clone(),
    };
    match post_work_mode {
        PostWorkMode::Background => {
            std::thread::spawn(move || run_post_install_work(post_install));
        }
        PostWorkMode::Inline => run_post_install_work(post_install),
    }

    Ok(result.version)
}

struct PostInstallWork {
    root: PathBuf,
    version: String,
    mode: InstallMode,
    create_shortcut: bool,
    create_desktop_shortcut: bool,
    create_assistant_desktop_shortcut: bool,
    register_uninstall: bool,
    keep_versions: u32,
    keep_all_versions: bool,
    use_current_junction: bool,
    msix_path: PathBuf,
}

fn run_post_install_work(work: PostInstallWork) {
    if work.use_current_junction {
        if let Err(e) = junction::set_current(&work.root, &work.version) {
            eprintln!("warn: couldn't set versions/current junction: {e:#}");
        }
    }
    if work.create_shortcut {
        if let Err(e) = write_start_menu_shortcut(&work.root, work.mode) {
            eprintln!("warn: shortcut: {e:#}");
            dialogs::error(&format!(
                "创建中文助手开始菜单快捷方式失败：{e:#}\n\n可重新运行安装程序后重试。"
            ));
        }
    }
    if work.create_desktop_shortcut {
        if let Err(e) = create_or_update_desktop_shortcut(
            &work.root,
            work.mode,
            AppRuntime::Portable,
            work.use_current_junction,
        ) {
            eprintln!("warn: desktop shortcut: {e:#}");
            dialogs::error(&format!(
                "创建 ChatGPT 桌面快捷方式失败：{e:#}\n\n可稍后在中文助手的设置页重试。"
            ));
        }
    }
    if work.create_assistant_desktop_shortcut {
        if let Err(e) = create_or_update_assistant_desktop_shortcut(&work.root, work.mode) {
            eprintln!("warn: assistant desktop shortcut: {e:#}");
            dialogs::error(&format!(
                "创建中文助手桌面快捷方式失败：{e:#}\n\n可稍后在中文助手的设置页重试。"
            ));
        }
    }
    if work.register_uninstall {
        if let Err(e) = write_registry(&work.root, work.mode, AppRuntime::Portable, &work.version) {
            eprintln!("warn: registry uninstall entry: {e:#}");
        }
    }
    prune_versions(&work.root, work.keep_versions, work.keep_all_versions);
    let _ = std::fs::remove_file(&work.msix_path);
}

struct PostUpdateWork {
    root: PathBuf,
    version: String,
    mode: InstallMode,
    register_uninstall: bool,
    keep_versions: u32,
    keep_all_versions: bool,
    use_current_junction: bool,
    msix_path: PathBuf,
}

fn run_post_update_work(work: PostUpdateWork) {
    let junction_link = work.root.join("versions").join("current");
    if work.use_current_junction {
        if let Err(e) = junction::set_current(&work.root, &work.version) {
            eprintln!("warn: couldn't set versions/current junction: {e:#}");
        }
    } else {
        let _ = junction::remove(&junction_link);
    }

    match start_menu_shortcut_exists(&work.root, work.mode) {
        Ok(true) => {
            if let Err(e) = write_start_menu_shortcut(&work.root, work.mode) {
                eprintln!("warn: shortcut refresh: {e:#}");
                dialogs::error(&format!(
                    "更新中文助手开始菜单快捷方式失败：{e:#}\n\n可重新运行安装程序后重试。"
                ));
            }
        }
        Ok(false) => {}
        Err(e) => {
            eprintln!("warn: start menu shortcut inspection: {e:#}");
            dialogs::error(&format!(
                "检查中文助手开始菜单快捷方式失败：{e:#}\n\n可重新运行安装程序后重试。"
            ));
        }
    }
    match desktop_shortcut_exists(&work.root, work.mode) {
        Ok(true) => {
            if let Err(e) = create_or_update_desktop_shortcut(
                &work.root,
                work.mode,
                AppRuntime::Portable,
                work.use_current_junction,
            ) {
                eprintln!("warn: desktop shortcut refresh: {e:#}");
                dialogs::error(&format!(
                    "更新 ChatGPT 桌面快捷方式失败：{e:#}\n\n可在中文助手的设置页重新创建。"
                ));
            }
        }
        Ok(false) => {}
        Err(e) => {
            eprintln!("warn: desktop shortcut inspection: {e:#}");
            dialogs::error(&format!(
                "检查 ChatGPT 桌面快捷方式失败：{e:#}\n\n可在中文助手的设置页重新创建。"
            ));
        }
    }
    match assistant_desktop_shortcut_exists(&work.root, work.mode) {
        Ok(true) => {
            if let Err(e) = create_or_update_assistant_desktop_shortcut(&work.root, work.mode) {
                eprintln!("warn: assistant desktop shortcut refresh: {e:#}");
                dialogs::error(&format!(
                    "更新中文助手桌面快捷方式失败：{e:#}\n\n可在中文助手的设置页重新创建。"
                ));
            }
        }
        Ok(false) => {}
        Err(e) => {
            eprintln!("warn: assistant desktop shortcut inspection: {e:#}");
            dialogs::error(&format!(
                "检查中文助手桌面快捷方式失败：{e:#}\n\n可在中文助手的设置页重新创建。"
            ));
        }
    }
    if work.register_uninstall {
        if let Err(e) = write_registry(&work.root, work.mode, AppRuntime::Portable, &work.version) {
            eprintln!("warn: registry refresh: {e:#}");
        }
    }

    prune_versions(&work.root, work.keep_versions, work.keep_all_versions);
    let _ = std::fs::remove_file(&work.msix_path);
}

fn prune_versions(root: &Path, keep_versions: u32, keep_all_versions: bool) {
    let policy = if keep_all_versions {
        crate::versions::RetentionPolicy::KeepAll
    } else {
        crate::versions::RetentionPolicy::KeepLatest(keep_versions)
    };
    let running = crate::proxy::running_versions(&root.join("versions"));
    if let Err(error) = crate::versions::prune_installed(root, policy, &running) {
        eprintln!("warn: version pruning failed: {error:#}");
    }
}

/// Copy the currently-running launcher to `<root>/codex-launcher.exe`.
/// Must be a no-op if source == dest (e.g. someone re-runs the installer
/// from inside the install directory to reconfigure).
fn place_launcher(root: &Path) -> Result<()> {
    let src = std::env::current_exe().context("current_exe()")?;
    let dest = root.join("codex-launcher.exe");
    if same_file(&src, &dest) {
        // We're already running from the install location — nothing to do.
        return Ok(());
    }
    std::fs::copy(&src, &dest)
        .with_context(|| format!("copying launcher {} → {}", src.display(), dest.display()))?;
    Ok(())
}

/// Copy the running launcher to `<root>/codex-launcher.exe` for the official
/// runtime. `replace` is true only when the folder holds the assistant's own
/// official config ([`check_official_root`]); otherwise an existing file of
/// that name, even one that appeared after the check, is never replaced.
/// Returns whether a copy was written.
fn place_official_launcher(root: &Path, replace: bool) -> Result<bool> {
    let src = std::env::current_exe().context("current_exe()")?;
    let dest = root.join(crate::cleanup::LAUNCHER_FILE_NAME);
    anyhow::ensure!(
        !crate::official_location::is_link(&dest),
        "{} 是链接或重定向，为保护它指向的文件已停止设置",
        dest.display()
    );
    if same_file(&src, &dest) {
        return Ok(false);
    }
    if replace {
        std::fs::copy(&src, &dest)
            .with_context(|| format!("无法把助手复制到 {}（{}）", dest.display(), src.display()))?;
        return Ok(true);
    }
    // Claim the name first: this fails if any file (or link) already has it,
    // then the copy only ever replaces the empty file created here.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)
    {
        Ok(_) => {}
        Err(cause) if cause.kind() == std::io::ErrorKind::AlreadyExists => anyhow::bail!(
            "{} 中已有同名程序 {}，但没有中文助手的设置，无法确认它属于中文助手。为避免覆盖，已停止设置；请换一个位置，或确认这个文件不再需要后自行移走",
            root.display(),
            crate::cleanup::LAUNCHER_FILE_NAME
        ),
        Err(cause) => {
            return Err(cause).with_context(|| format!("无法创建 {}", dest.display()));
        }
    }
    if let Err(cause) = std::fs::copy(&src, &dest) {
        let _ = std::fs::remove_file(&dest);
        return Err(cause)
            .with_context(|| format!("无法把助手复制到 {}（{}）", dest.display(), src.display()));
    }
    Ok(true)
}

/// Best-effort same-file check that tolerates differing path spellings
/// (UNC vs drive-letter, `..`, short names). Falls back to direct path
/// equality if either side can't be canonicalized (e.g. dest doesn't exist).
fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// (Re)create the Start Menu `.lnk` with the launcher's embedded icon.
/// No-op for Portable mode (link_path returns None).
fn write_start_menu_shortcut(root: &Path, mode: InstallMode) -> Result<()> {
    let Some(link) = shortcut::link_path(mode)? else {
        return Ok(());
    };
    let legacy_link = shortcut::legacy_link_path(mode)?;
    let target = root.join("codex-launcher.exe");
    if link.exists() && !shortcut::is_owned(&link, &target, "")? {
        anyhow::bail!(
            "开始菜单已存在其他来源的 Codex Windows 中文助手快捷方式，为避免覆盖已保留原文件"
        );
    }
    let remove_legacy = match legacy_link.as_deref() {
        Some(path) => shortcut::is_owned(path, &target, "")?,
        None => false,
    };
    let icon = target.clone();
    shortcut::create_or_update(&link, &target, &icon, "Codex Windows 中文助手", root, "")?;
    if remove_legacy {
        if let Some(legacy_link) = legacy_link {
            shortcut::remove(&legacy_link)?;
        }
    }
    Ok(())
}

pub fn start_menu_shortcut_exists(root: &Path, mode: InstallMode) -> Result<bool> {
    let target = root.join("codex-launcher.exe");
    for link in [
        shortcut::link_path(mode)?,
        shortcut::legacy_link_path(mode)?,
    ]
    .into_iter()
    .flatten()
    {
        if shortcut::is_owned(&link, &target, "")? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn remove_start_menu_shortcut(root: &Path, mode: InstallMode) -> Result<()> {
    let target = root.join("codex-launcher.exe");
    for link in [
        shortcut::link_path(mode)?,
        shortcut::legacy_link_path(mode)?,
    ]
    .into_iter()
    .flatten()
    {
        if shortcut::is_owned(&link, &target, "")? {
            shortcut::remove(&link)?;
        }
    }
    Ok(())
}

pub fn create_or_update_desktop_shortcut(
    root: &Path,
    mode: InstallMode,
    runtime: AppRuntime,
    use_current_junction: bool,
) -> Result<()> {
    let link = shortcut::desktop_link_path(mode)?;
    let legacy_link = shortcut::legacy_desktop_link_path(mode)?;
    let target = root.join("codex-launcher.exe");
    if link.exists() && !shortcut::is_owned(&link, &target, "--launch-latest")? {
        anyhow::bail!("桌面已存在其他来源的 ChatGPT 快捷方式，为避免覆盖已保留原文件");
    }
    let remove_legacy = shortcut::is_owned(&legacy_link, &target, "--launch-latest")?;
    // The official package path changes with every Store update, so its
    // shortcut uses the assistant icon and never points at a portable copy.
    let (icon, description) = match runtime {
        AppRuntime::Official => (target.clone(), "启动官方安装的 ChatGPT".to_string()),
        AppRuntime::Portable => {
            let launch_target =
                crate::versions::resolve_launch_target(root, use_current_junction, None)?;
            let description = format!("启动最新 {}", launch_target.app_kind.display_name());
            (launch_target.executable, description)
        }
    };
    shortcut::create_or_update(&link, &target, &icon, &description, root, "--launch-latest")?;
    if remove_legacy {
        shortcut::remove(&legacy_link)?;
    }
    Ok(())
}

pub fn desktop_shortcut_exists(root: &Path, mode: InstallMode) -> Result<bool> {
    let target = root.join("codex-launcher.exe");
    for link in [
        shortcut::desktop_link_path(mode)?,
        shortcut::legacy_desktop_link_path(mode)?,
    ] {
        if shortcut::is_owned(&link, &target, "--launch-latest")? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn remove_desktop_shortcut(root: &Path, mode: InstallMode) -> Result<()> {
    let target = root.join("codex-launcher.exe");
    for link in [
        shortcut::desktop_link_path(mode)?,
        shortcut::legacy_desktop_link_path(mode)?,
    ] {
        if shortcut::is_owned(&link, &target, "--launch-latest")? {
            shortcut::remove(&link)?;
        }
    }
    Ok(())
}

pub fn create_or_update_assistant_desktop_shortcut(root: &Path, mode: InstallMode) -> Result<()> {
    let link = shortcut::assistant_desktop_link_path(mode)?;
    let target = root.join("codex-launcher.exe");
    if link.exists() && !shortcut::is_owned(&link, &target, "")? {
        anyhow::bail!(
            "桌面已存在其他来源的 Codex Windows 中文助手快捷方式，为避免覆盖已保留原文件"
        );
    }
    shortcut::create_or_update(
        &link,
        &target,
        &target,
        "打开 Codex Windows 中文助手",
        root,
        "",
    )
}

pub fn assistant_desktop_shortcut_exists(root: &Path, mode: InstallMode) -> Result<bool> {
    let target = root.join("codex-launcher.exe");
    shortcut::is_owned(&shortcut::assistant_desktop_link_path(mode)?, &target, "")
}

pub fn remove_assistant_desktop_shortcut(root: &Path, mode: InstallMode) -> Result<()> {
    let link = shortcut::assistant_desktop_link_path(mode)?;
    let target = root.join("codex-launcher.exe");
    if shortcut::is_owned(&link, &target, "")? {
        shortcut::remove(&link)?;
    }
    Ok(())
}

/// (Re)write the Add/Remove Programs registry entry for the current install.
fn write_registry(
    root: &Path,
    mode: InstallMode,
    runtime: AppRuntime,
    version: &str,
) -> Result<()> {
    let launcher = root.join("codex-launcher.exe");
    let entry = registry::UninstallEntry {
        display_name: match runtime {
            AppRuntime::Portable => "Codex Windows 中文助手",
            AppRuntime::Official => "Codex Windows 中文助手（官方安装）",
        },
        display_version: version,
        publisher: "chrichuang218",
        install_location: root,
        uninstall_string: format!("\"{}\" --uninstall", launcher.display()),
        display_icon: &launcher,
    };
    registry::write(mode, runtime, &entry)
}

fn emit_progress_detail(
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
    phase: &str,
    detail: &str,
    progress: Option<f32>,
) -> Result<()> {
    on_msg(InstallMsg::ProgressDetail {
        phase: phase.into(),
        detail: detail.into(),
        progress,
    })
}

fn download_with_retry(
    fetcher: Fetcher,
    on_msg: &dyn Fn(InstallMsg) -> Result<()>,
    cancel: Option<&AtomicBool>,
    mut download: impl FnMut(&mut dyn FnMut(u64, Option<u64>) -> Result<()>) -> Result<DownloadResult>,
) -> Result<DownloadResult> {
    let max_attempts = if fetcher == Fetcher::Direct {
        DIRECT_DOWNLOAD_ATTEMPTS
    } else {
        1
    };
    let boxed = BoxedFn(on_msg, cancel);
    let mut attempt = 1;
    loop {
        check_cancel(cancel)?;
        let retry_attempt = (attempt > 1).then_some(attempt);
        if fetcher == Fetcher::Direct {
            let detail = match retry_attempt {
                Some(attempt) => {
                    format!("正在获取官方下载地址（第 {attempt}/{max_attempts} 次尝试）。")
                }
                None => download_start_detail(fetcher),
            };
            emit_progress_detail(on_msg, "Downloading", &detail, Some(0.0))?;
        }
        check_cancel(cancel)?;
        // Invoke the entire download again so each attempt gets a fresh signed URL.
        let result = download(&mut |done, total| boxed.progress_bytes(done, total, retry_attempt));
        check_cancel(cancel)?;
        let error = match result {
            Ok(result) => return Ok(result),
            Err(error) => error,
        };
        if error.to_string() == "安装已取消" || fetcher != Fetcher::Direct {
            return Err(error);
        }
        if attempt == max_attempts || !is_retryable_download_error(&error) {
            return Err(error)
                .with_context(|| format!("直连下载失败（已尝试 {attempt}/{max_attempts} 次）"));
        }
        emit_progress_detail(
            on_msg,
            "Downloading",
            &format!(
                "下载暂时失败，{attempt} 秒后重试（第 {}/{max_attempts} 次尝试）。",
                attempt + 1
            ),
            Some(0.0),
        )?;
        for _ in 0..attempt * 10 {
            check_cancel(cancel)?;
            std::thread::sleep(Duration::from_millis(100));
        }
        attempt += 1;
    }
}

fn is_retryable_download_error(error: &anyhow::Error) -> bool {
    // TLS validation failures can also be classified as connection errors.
    if error.chain().any(|cause| {
        cause
            .to_string()
            .to_ascii_lowercase()
            .contains("certificate")
    }) {
        return false;
    }
    error.chain().any(|cause| {
        let request_error = cause.downcast_ref::<reqwest::Error>().or_else(|| {
            // blocking Response::read wraps reqwest errors in std::io::Error.
            cause
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::get_ref)
                .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
        });
        let Some(request_error) = request_error else {
            return false;
        };
        if let Some(status) = request_error.status() {
            return matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504);
        }
        if request_error.is_timeout() || request_error.is_connect() {
            return true;
        }
        // Request/Body/Decode can wrap both transport and content failures.
        // Inspect their causes so malformed HTTP/JSON remains non-retryable.
        let mut source = std::error::Error::source(request_error);
        while let Some(cause) = source {
            if let Some(http) = cause.downcast_ref::<hyper::Error>() {
                if http.is_incomplete_message() || http.is_closed() {
                    return true;
                }
            }
            if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                if matches!(
                    io.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::TimedOut
                ) {
                    return true;
                }
            }
            source = cause.source();
        }
        false
    })
}

/// Phase of copying a local package: nothing is downloaded then.
pub const COPYING_PHASE: &str = "Copying";

fn download_phase(fetcher: Fetcher) -> &'static str {
    match fetcher {
        Fetcher::LocalFile => COPYING_PHASE,
        Fetcher::Direct | Fetcher::Winget => "Downloading",
    }
}

/// A portable install writes its own launcher and config into the root, so
/// it must not land on a folder used by an official-runtime assistant.
pub fn check_portable_root(root: &Path) -> Result<()> {
    let config_path = root.join(crate::config::CONFIG_FILENAME);
    if !config_path.is_file() {
        return Ok(());
    }
    match Config::load(&config_path) {
        Ok(existing) if existing.runtime == AppRuntime::Official => anyhow::bail!(
            "{} 是官方方式的中文助手目录，为避免覆盖已停止便携安装。请选择其他目录，或先在该助手中卸载。",
            root.display()
        ),
        _ => Ok(()),
    }
}

fn download_start_detail(fetcher: Fetcher) -> String {
    match fetcher {
        Fetcher::Direct => "正在解析官方下载地址。".into(),
        Fetcher::Winget => "正在调用 winget 下载 Codex。".into(),
        Fetcher::LocalFile => "正在复制所选的本地安装包，不会修改原文件。".into(),
    }
}

fn configured_update_fetcher(fetcher: Fetcher) -> Fetcher {
    match fetcher {
        Fetcher::LocalFile => Fetcher::Direct,
        other => other,
    }
}

/// Adapt progress counters to messages while propagating cancellation and
/// progress-channel failures to the installer.
struct BoxedFn<'a>(&'a dyn Fn(InstallMsg) -> Result<()>, Option<&'a AtomicBool>);

impl BoxedFn<'_> {
    fn progress_bytes(&self, done: u64, total: Option<u64>, attempt: Option<u32>) -> Result<()> {
        self.progress_bytes_in("Downloading", done, total, attempt)
    }

    fn progress_bytes_in(
        &self,
        phase: &str,
        done: u64,
        total: Option<u64>,
        attempt: Option<u32>,
    ) -> Result<()> {
        check_cancel(self.1)?;
        let frac = total
            .filter(|t| *t > 0)
            .map(|t| (done as f32 / t as f32).clamp(0.0, 1.0));
        let detail = match total {
            Some(t) => format!("{} / {} MB", done / 1_048_576, t / 1_048_576),
            None => format!("{} MB", done / 1_048_576),
        };
        let detail = match attempt {
            Some(attempt) => format!("第 {attempt}/{DIRECT_DOWNLOAD_ATTEMPTS} 次尝试 · {detail}"),
            None => detail,
        };
        (self.0)(InstallMsg::ProgressDetail {
            phase: phase.into(),
            detail,
            progress: frac,
        })
    }

    fn progress_entries(&self, done: u64, total: Option<u64>) -> Result<()> {
        check_cancel(self.1)?;
        let frac = total
            .filter(|t| *t > 0)
            .map(|t| (done as f32 / t as f32).clamp(0.0, 1.0));
        let detail = match total {
            Some(t) => format!("{done} / {t} files"),
            None => format!("{done} files"),
        };
        (self.0)(InstallMsg::ProgressDetail {
            phase: "Extracting".into(),
            detail,
            progress: frac,
        })
    }
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel
        .map(|flag| flag.load(Ordering::SeqCst))
        .unwrap_or(false)
    {
        anyhow::bail!("安装已取消");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn official_root_entries_are_recognised_by_exact_name_only() {
        use OfficialRootEntry::*;
        for (name, kind) in [
            ("updater.json", Config),
            ("UPDATER.JSON", Config),
            ("official-packages", Packages),
            ("codex-launcher.exe", Launcher),
            ("Codex-Launcher.EXE", Launcher),
            ("codex-launcher.new.exe", Launcher),
            ("codex-launcher.old.exe", Launcher),
            ("codex-launcher.write-check-12-345.tmp", Leftover),
            ("codex-launcher.exe.42-7.pending-delete", Leftover),
            ("codex-launcher", Foreign),
            ("codex-launcher-notes.txt", Foreign),
            ("codex-launcher.exe.bak", Foreign),
            ("codex-launcher (1).exe", Foreign),
            ("codex-launcher.write-check-x.tmp", Foreign),
            ("codex-launcher.exe.pending-delete", Foreign),
            ("codex-launcher.exe.1-x.pending-delete", Foreign),
            ("versions", Foreign),
        ] {
            assert_eq!(official_root_entry(name), kind, "{name}");
        }
        assert!(crate::cleanup::is_reboot_delete_name(
            &crate::cleanup::reboot_delete_name(42, 7)
        ));
    }

    fn response_error(response: &'static [u8]) -> anyhow::Error {
        response_error_with(response, |mut response| {
            std::io::copy(&mut response, &mut std::io::sink())?;
            Ok(())
        })
    }

    fn response_error_with(
        response: &'static [u8],
        read: impl FnOnce(reqwest::blocking::Response) -> Result<()>,
    ) -> anyhow::Error {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/fixture", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let n = socket.read(&mut buffer).unwrap();
                assert_ne!(n, 0);
                request.extend_from_slice(&buffer[..n]);
            }
            socket.write_all(response).unwrap();
        });
        let result = (|| -> Result<()> {
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()?;
            read(client.get(url).send()?.error_for_status()?)
        })();
        server.join().unwrap();
        result.expect_err("fixture must fail")
    }

    fn temporary_server_error() -> anyhow::Error {
        response_error(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
    }

    fn downloaded_package() -> DownloadResult {
        DownloadResult {
            msix_path: PathBuf::from("test-package.msix"),
            moniker: "OpenAI.Codex_1.2.3.0_x64__test".into(),
            version: "1.2.3.0".into(),
        }
    }

    #[cfg(windows)]
    #[test]
    fn blocked_version_rename_keeps_the_previous_update_config() -> Result<()> {
        let root = std::env::temp_dir().join(format!("codex-update-rename-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let config = r#"{"install_mode":"portable","current_version":"1.0.0","register_uninstall":false,"use_current_junction":false}"#;
        let config_path = root.join(crate::config::CONFIG_FILENAME);
        std::fs::write(&config_path, config)?;
        let package = DownloadResult {
            msix_path: root.join("fixture.msix"),
            ..downloaded_package()
        };
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&package.msix_path)?);
        zip.start_file("app/Codex.exe", zip::write::SimpleFileOptions::default())?;
        drop(zip.finish()?);

        let versions = root.join("versions");
        let staged = versions.join(format!("{}.partial", package.version));
        let destination = versions.join(&package.version);
        let held_file = RefCell::new(None);
        let result = install_downloaded_update(
            &root,
            package,
            &|event| {
                if matches!(event, InstallMsg::ProgressDetail { phase, progress: Some(1.0), .. } if phase == "Extracting")
                {
                    held_file.replace(Some(std::fs::File::open(staged.join("Codex.exe"))?));
                }
                Ok(())
            },
            PostWorkMode::Inline,
        );
        drop(held_file);
        let saved = std::fs::read_to_string(&config_path)?;
        let finalized = destination.exists();
        std::fs::remove_dir_all(root)?;

        let error = result.unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .unwrap()
                .raw_os_error(),
            Some(5)
        );
        assert_eq!(
            error.to_string(),
            format!("rename {} -> {}", staged.display(), destination.display())
        );
        assert_eq!(saved, config);
        assert!(!finalized);
        Ok(())
    }

    #[test]
    fn direct_download_recovers_on_third_attempt_and_reports_fresh_progress() {
        let mut failures = VecDeque::from([
            temporary_server_error(),
            response_error(
                b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\nConnection: close\r\n\r\npartial",
            ),
        ]);
        let attempts = Cell::new(0);
        let events = RefCell::new(Vec::new());
        let result = download_with_retry(
            Fetcher::Direct,
            &|msg| {
                events.borrow_mut().push(msg);
                Ok(())
            },
            None,
            |progress| {
                attempts.set(attempts.get() + 1);
                progress(6 * 1_048_576, Some(10 * 1_048_576))?;
                match failures.pop_front() {
                    Some(error) => Err(error),
                    None => Ok(downloaded_package()),
                }
            },
        )
        .expect("third attempt should succeed");
        assert_eq!(result.version, "1.2.3.0");
        assert_eq!(attempts.get(), 3);
        let events = events.borrow();
        assert!(matches!(&events[0],
            InstallMsg::ProgressDetail { detail, progress: Some(0.0), .. }
            if detail == "正在解析官方下载地址。"
        ));
        assert!(matches!(&events[1],
            InstallMsg::ProgressDetail { detail, progress: Some(0.6), .. }
            if detail == "6 / 10 MB"
        ));
        for attempt in 2..=3 {
            let label = format!("第 {attempt}/3 次尝试");
            assert!(
                events.iter().any(|msg| matches!(msg,
                    InstallMsg::ProgressDetail { detail, progress: Some(value), .. }
                    if detail.contains(&label) && *value == 0.0
                )),
                "must reset progress for {label}"
            );
            assert!(
                events.iter().any(|msg| matches!(msg,
                    InstallMsg::ProgressDetail { detail, progress: Some(value), .. }
                    if detail.contains(&label) && *value == 0.6
                )),
                "must preserve attempt label while receiving bytes"
            );
        }
    }

    #[test]
    fn direct_download_stops_after_three_failures_and_preserves_the_last_cause() {
        let mut attempts = 0;
        let error = download_with_retry(Fetcher::Direct, &|_| Ok(()), None, |_| {
            attempts += 1;
            Err(temporary_server_error())
        })
        .unwrap_err();
        assert_eq!(attempts, 3);
        assert!(format!("{error:#}").contains("已尝试 3/3 次"));
        assert!(format!("{error:#}").contains("503 Service Unavailable"));
    }

    #[test]
    fn direct_download_retries_connections_closed_before_response_headers_finish() {
        let mut failures = VecDeque::from([
            response_error(b""),
            response_error(b"HTTP/1.1 200 OK\r\nContent-Len"),
        ]);
        let mut attempts = 0;
        let result = download_with_retry(Fetcher::Direct, &|_| Ok(()), None, |_| {
            attempts += 1;
            match failures.pop_front() {
                Some(error) => Err(error),
                None => Ok(downloaded_package()),
            }
        });
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(attempts, 3);
    }

    #[test]
    fn direct_download_retries_truncated_text_and_json_metadata() {
        const TRUNCATED: &[u8] =
            b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n{}";
        let mut failures = VecDeque::from([
            response_error_with(TRUNCATED, |response| {
                response.text()?;
                Ok(())
            }),
            response_error_with(TRUNCATED, |response| {
                response.json::<serde_json::Value>()?;
                Ok(())
            }),
        ]);
        let mut attempts = 0;
        let result = download_with_retry(Fetcher::Direct, &|_| Ok(()), None, |_| {
            attempts += 1;
            match failures.pop_front() {
                Some(error) => Err(error),
                None => Ok(downloaded_package()),
            }
        });
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(attempts, 3);
    }

    #[test]
    fn direct_download_retries_network_timeouts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/timeout", listener.local_addr().unwrap());
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(25))
            .build()
            .unwrap();
        let mut attempts = 0;
        let error = download_with_retry(Fetcher::Direct, &|_| Ok(()), None, |_| {
            attempts += 1;
            // Keep the listener open without responding to any request.
            Err(client.get(&url).send().unwrap_err().into())
        })
        .unwrap_err();
        assert_eq!(attempts, 3);
        assert!(format!("{error:#}").contains("timed out"));
    }

    #[test]
    fn permanent_errors_and_cancellation_are_not_retried() {
        let errors = [
            response_error(
                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ),
            anyhow::Error::from(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "disk write denied",
            )),
            anyhow::anyhow!("安装已取消"),
            temporary_server_error().context("invalid peer certificate"),
            anyhow::anyhow!("Parsing SyncUpdates response failed"),
            response_error(b"THIS IS NOT HTTP\r\n\r\n"),
            response_error(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nZ\r\ninvalid\r\n0\r\n\r\n",
            ),
            response_error_with(
                b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nnotjson",
                |response| {
                    response.json::<serde_json::Value>()?;
                    Ok(())
                },
            ),
        ];
        for error in errors {
            let raw = format!("{error:#}");
            let mut error = Some(error);
            let mut attempts = 0;
            let actual = download_with_retry(Fetcher::Direct, &|_| Ok(()), None, |_| {
                attempts += 1;
                Err(error.take().expect("permanent error must not be retried"))
            })
            .unwrap_err();
            assert_eq!(attempts, 1);
            assert!(format!("{actual:#}").contains(&raw));
            if raw == "安装已取消" {
                assert_eq!(actual.to_string(), raw);
            }
        }
    }

    #[test]
    fn cancelling_during_retry_wait_does_not_start_another_request() {
        let cancel = AtomicBool::new(false);
        let mut attempts = 0;
        let error = download_with_retry(Fetcher::Direct, &|msg| {
            if matches!(msg, InstallMsg::ProgressDetail { detail, .. } if detail.contains("秒后重试")) {
                cancel.store(true, Ordering::SeqCst);
            }
            Ok(())
        }, Some(&cancel), |_| {
            attempts += 1;
            Err(temporary_server_error())
        }).unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(error.to_string(), "安装已取消");
    }

    #[test]
    fn manually_selected_winget_is_not_automatically_retried() {
        let mut attempts = 0;
        let error = download_with_retry(Fetcher::Winget, &|_| Ok(()), None, |_| {
            attempts += 1;
            Err(temporary_server_error())
        })
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert!(format!("{error:#}").contains("503 Service Unavailable"));
    }

    #[test]
    fn update_keeps_configured_direct_fetcher() {
        assert_eq!(configured_update_fetcher(Fetcher::Direct), Fetcher::Direct);
    }

    #[test]
    fn progress_channel_failure_stops_before_starting_a_download() {
        let mut requests = 0;
        let error = download_with_retry(
            Fetcher::Direct,
            &|_| anyhow::bail!("回传管理员任务进度失败"),
            None,
            |_| {
                requests += 1;
                Ok(downloaded_package())
            },
        )
        .unwrap_err();
        assert_eq!(requests, 0);
        assert_eq!(error.to_string(), "回传管理员任务进度失败");
    }

    #[test]
    fn update_keeps_configured_winget_fetcher() {
        assert_eq!(configured_update_fetcher(Fetcher::Winget), Fetcher::Winget);
    }

    #[test]
    fn update_normalizes_legacy_local_file_fetcher_to_direct() {
        assert_eq!(
            configured_update_fetcher(Fetcher::LocalFile),
            Fetcher::Direct
        );
    }

    #[test]
    fn update_direct_detail_matches_actual_preferred_fetcher() {
        assert_eq!(
            download_start_detail(configured_update_fetcher(Fetcher::Direct)),
            "正在解析官方下载地址。"
        );
    }
}
