//! `--uninstall` handler. Defensive flow with guardrails + user consent.
//!
//! Split in two layers:
//!
//! - `load_context` / `need_elevation`  — parse state from disk, decide if
//!   the caller needs to self-elevate. Cheap, synchronous, no side effects.
//! - `run_worker`                        — the actual destructive flow, with
//!   progress callbacks so the caller can drive a UI.
//!
//! main.rs composes these:
//!   1. load_context (if it fails — not our install — bail early)
//!   2. need_elevation check → respawn elevated and exit
//!   3. Open a Slint window on screen 20 (confirm)
//!   4. On user confirm → screen 21 + spawn `run_worker` on a thread
//!   5. Worker messages drive screens 21/22/23
//!
//! Worker flow:
//!   a. `safety::validate_uninstall_root` → error on refusal
//!   b. MessageBox prompt if any Codex.exe processes are alive → abort or kill
//!   c. Remove shortcut / registry / junction
//!   d. Whitelist delete of versions/, downloads/, updater.json
//!   e. Self-delete of the launcher: POSIX unlink, else a hand-off to a
//!      temporary copy that deletes it by handle after exit (pending, not
//!      success), else reboot-delete (admin only), else report it
//!   f. `rmdir` of the install root only when it is empty
//!   g. Write %TEMP%\codex-uninstall-<ts>.log and report what is left
//!
//! See POSTMORTEM_phase7_uninstaller.md for the incident that motivated the
//! current design.

use crate::cleanup::{self, CleanupReport, SelfDeleteOutcome};
use crate::config::{AppRuntime, Config, InstallMode, CONFIG_FILENAME};
use crate::{dialogs, elevate, installer, junction, proxy, registry, safety};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Progress messages the worker posts to the UI layer.
#[derive(Debug, Clone)]
pub enum UninstallMsg {
    Phase { phase: String, detail: String },
    Progress(Option<f32>),
    Done(UninstallSummary),
    Error(String),
}

/// What happened to the running launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LauncherRemoval {
    /// Already gone.
    Removed,
    /// Still there; handed to a temporary copy that tries to delete it
    /// once the assistant window is closed. Pending, not deleted.
    AfterExit,
    /// Renamed and queued; Windows removes it at the next restart.
    AfterReboot,
    /// Still there; the user has to delete it.
    LeftBehind,
}

/// Final uninstall result. Only `Removed` with no leftovers is a complete
/// uninstall; everything else must be shown as pending or incomplete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallSummary {
    pub log_path: String,
    pub folder: PathBuf,
    pub launcher: LauncherRemoval,
    /// Where the launcher file is now (renamed when queued for restart),
    /// for the manual step when it remains.
    #[serde(default)]
    pub launcher_path: PathBuf,
    /// Temporary copy this uninstall started to finish the hand-off
    /// (`AfterExit` only). It stays in %TEMP% after it finishes; named so
    /// the user can delete it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_copy: Option<PathBuf>,
    /// The folder stays because it still holds files the assistant did not
    /// create (or files listed in `leftovers`).
    pub folder_kept: bool,
    /// Assistant files that should have been removed but were not.
    pub leftovers: Vec<PathBuf>,
}

impl UninstallSummary {
    /// Build the summary from a cleanup report. `exe` is the launcher path;
    /// a launcher that could not be removed is listed as a leftover at the
    /// path the report gives.
    pub fn from_report(report: &CleanupReport, root: &Path, exe: &Path, log_path: String) -> Self {
        let cleanup_copy = match &report.self_delete {
            SelfDeleteOutcome::HandedOff { copy } => Some(copy.clone()),
            _ => None,
        };
        let (launcher, launcher_path) = match &report.self_delete {
            SelfDeleteOutcome::PosixUnlinked => (LauncherRemoval::Removed, exe.to_path_buf()),
            SelfDeleteOutcome::HandedOff { .. } => (LauncherRemoval::AfterExit, exe.to_path_buf()),
            SelfDeleteOutcome::ScheduledForReboot(path) => {
                (LauncherRemoval::AfterReboot, path.clone())
            }
            SelfDeleteOutcome::LeftBehind { path, .. } if !path.as_os_str().is_empty() => {
                (LauncherRemoval::LeftBehind, path.clone())
            }
            SelfDeleteOutcome::LeftBehind { .. } => {
                (LauncherRemoval::LeftBehind, exe.to_path_buf())
            }
        };
        let mut leftovers: Vec<PathBuf> = report
            .skipped
            .iter()
            .map(|(path, _)| path.clone())
            .filter(|path| path != root)
            .collect();
        if launcher == LauncherRemoval::LeftBehind {
            leftovers.push(launcher_path.clone());
        }
        let folder_kept = report.kept.iter().any(|(path, _)| path == root)
            || report.skipped.iter().any(|(path, _)| path == root);
        Self {
            log_path,
            folder: root.to_path_buf(),
            launcher,
            launcher_path,
            cleanup_copy,
            folder_kept,
            leftovers,
        }
    }

    pub fn is_complete(&self) -> bool {
        self.launcher == LauncherRemoval::Removed && self.leftovers.is_empty()
    }
}

pub struct UninstallContext {
    pub root: PathBuf,
    pub cfg: Config,
}

/// Load the install root + config from next to the exe. Returns `Err` if
/// no `updater.json` exists (or it doesn't parse) — signals this isn't
/// our install and caller should abort.
pub fn load_context() -> Result<UninstallContext> {
    let exe = std::env::current_exe().context("current_exe")?;
    let root = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("exe has no parent directory"))?
        .to_path_buf();
    let cfg = Config::load(&root.join(CONFIG_FILENAME))
        .context("loading updater.json next to launcher")?;
    Ok(UninstallContext { root, cfg })
}

/// True if uninstall requires admin and we don't have it — caller should
/// respawn elevated. HKLM registry delete + Program Files removal need admin.
pub fn need_elevation(ctx: &UninstallContext) -> bool {
    matches!(ctx.cfg.install_mode, InstallMode::System) && !elevate::is_elevated()
}

/// Legacy headless entry — kept so `--uninstall` without a wired UI still
/// works (e.g. scripted invocation). Does everything through MessageBox.
///
/// Main.rs prefers the UI-driven path; this is the fallback.
#[allow(dead_code)]
pub fn run() -> Result<()> {
    let ctx = load_context()?;
    if need_elevation(&ctx) {
        elevate::respawn_elevated("--uninstall")?;
        return Ok(());
    }

    // Headless mode: proxy progress through stderr, no UI callbacks.
    run_worker(ctx, |msg| eprintln!("{:?}", msg));
    Ok(())
}

/// Destructive worker. `on_msg` is the progress callback — posts `UninstallMsg`
/// values the UI uses to advance screens. Caller is responsible for ensuring
/// `on_msg` is safe to call from a background thread.
pub fn run_worker(ctx: UninstallContext, on_msg: impl Fn(UninstallMsg)) {
    let root = &ctx.root;

    // --- 1. guardrail ------------------------------------------------------
    on_msg(UninstallMsg::Phase {
        phase: "Validating install".into(),
        detail: root.display().to_string(),
    });
    on_msg(UninstallMsg::Progress(None));
    if let Err(e) = safety::validate_uninstall_root(root) {
        on_msg(UninstallMsg::Error(format!(
            "Refused to uninstall: {e}\n\n\
             No files have been modified."
        )));
        return;
    }

    // --- 2. running-Codex prompt ------------------------------------------
    // Only consider Codex processes from *this* install. Foreign Codex
    // installs and unrelated `codex.exe` binaries are left alone.
    let versions_root = root.join("versions");
    let pids = proxy::find_our_codex_pids(&versions_root);
    if !pids.is_empty() {
        let msg = format!(
            "Codex is currently running ({} process{}).\n\n\
             Terminate it and continue uninstalling?\n\n\
             Click No to cancel. No files have been modified yet.",
            pids.len(),
            if pids.len() == 1 { "" } else { "es" }
        );
        if !dialogs::yes_no("Codex is running", &msg) {
            on_msg(UninstallMsg::Error(
                "Uninstall cancelled — Codex is still running.".into(),
            ));
            return;
        }
        on_msg(UninstallMsg::Phase {
            phase: "Terminating Codex".into(),
            detail: format!("{} process(es)", pids.len()),
        });
        proxy::terminate_pids(&pids, 5000);
        let still = proxy::find_our_codex_pids(&versions_root);
        if !still.is_empty() {
            on_msg(UninstallMsg::Error(format!(
                "Failed to terminate {} Codex process(es). Aborting — no files modified.",
                still.len()
            )));
            return;
        }
    }

    // --- 3. destructive actions -------------------------------------------
    on_msg(UninstallMsg::Phase {
        phase: "Removing shortcuts".into(),
        detail: "".into(),
    });
    if let Err(cause) = installer::remove_start_menu_shortcut(&ctx.root, ctx.cfg.install_mode) {
        on_msg(UninstallMsg::Error(format!(
            "移除开始菜单快捷方式失败：{cause:#}"
        )));
        return;
    }
    if let Err(cause) = installer::remove_desktop_shortcut(&ctx.root, ctx.cfg.install_mode) {
        on_msg(UninstallMsg::Error(format!(
            "移除 ChatGPT 桌面快捷方式失败：{cause:#}"
        )));
        return;
    }
    if let Err(cause) =
        installer::remove_assistant_desktop_shortcut(&ctx.root, ctx.cfg.install_mode)
    {
        on_msg(UninstallMsg::Error(format!(
            "移除中文助手桌面快捷方式失败：{cause:#}"
        )));
        return;
    }

    on_msg(UninstallMsg::Phase {
        phase: "Removing registry entries".into(),
        detail: "".into(),
    });
    let mut report = CleanupReport::new();
    remove_uninstall_entry(&ctx.cfg, root, &mut report);

    if ctx.cfg.runtime == AppRuntime::Portable {
        on_msg(UninstallMsg::Phase {
            phase: "Removing versions/current junction".into(),
            detail: "".into(),
        });
    }
    match ctx.cfg.runtime {
        AppRuntime::Portable => {
            let _ = junction::remove(&root.join("versions").join("current"));
            on_msg(UninstallMsg::Phase {
                phase: "Deleting files".into(),
                detail: "".into(),
            });
            whitelist_delete(root, &mut report, &on_msg);
        }
        // The Windows package and its data are not ours. Only the
        // assistant's own config and the package files it downloaded or
        // verified go; the launcher deletes itself below.
        AppRuntime::Official => {
            on_msg(UninstallMsg::Phase {
                phase: "Deleting files".into(),
                detail: "".into(),
            });
            remove_official_packages(root, &mut report);
            remove_config(root, &mut report, &on_msg);
        }
    }

    on_msg(UninstallMsg::Phase {
        phase: "Finalizing".into(),
        detail: "".into(),
    });
    let exe = std::env::current_exe().unwrap_or_else(|_| root.join("codex-launcher.exe"));
    report.self_delete = cleanup::delete_self_exe(Some(root));
    remove_root(root, &exe, &mut report);

    let log_path = write_report(root, &report)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    on_msg(UninstallMsg::Done(UninstallSummary::from_report(
        &report, root, &exe, log_path,
    )));
}

/// Delete only the package files and staging folders the assistant created;
/// a file someone else put there keeps the folder and is reported.
fn remove_official_packages(root: &Path, report: &mut CleanupReport) {
    let cache = crate::official_package::cache_dir(root);
    report
        .deleted
        .extend(crate::official_package::prune(root, None));
    if cache.exists() {
        report
            .kept
            .push((cache, "folder still contains other files".into()));
    }
}

/// Remove the install folder only when it is empty. When the launcher is
/// still pending (handed off, or renamed and queued for restart) and is the
/// only thing left, the folder is not reported as holding other files: the
/// hand-off copy removes it afterwards if still empty, and after a restart
/// the result asks the user to remove the then-empty folder.
fn remove_root(root: &Path, exe: &Path, report: &mut CleanupReport) {
    let pending = match &report.self_delete {
        SelfDeleteOutcome::HandedOff { .. } => Some(exe),
        SelfDeleteOutcome::ScheduledForReboot(path) => Some(path.as_path()),
        _ => None,
    };
    if pending.is_some_and(|pending| only_entry_is(root, pending)) {
        return;
    }
    match cleanup::retry_delete_dir_only(root) {
        Ok(()) => report.deleted.push(root.to_path_buf()),
        // ERROR_DIR_NOT_EMPTY: files the assistant did not create stay.
        Err(e) if e.raw_os_error() == Some(145) => report.kept.push((
            root.to_path_buf(),
            "folder still contains other files".into(),
        )),
        Err(e) => report
            .skipped
            .push((root.to_path_buf(), format!("root rmdir: {e}"))),
    }
}

fn only_entry_is(root: &Path, exe: &Path) -> bool {
    let Some(name) = exe.file_name() else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    entries
        .map(|entry| entry.map(|entry| entry.file_name() == name))
        .all(|same| same.unwrap_or(false))
}

/// Remove the Windows uninstall entry only when this install registered one
/// and the entry still points at this folder. Another assistant (a separate
/// portable install, an official-mode assistant or a temporary copy) keeps
/// its entry.
fn remove_uninstall_entry(cfg: &Config, root: &Path, report: &mut CleanupReport) {
    if !cfg.register_uninstall {
        return;
    }
    let key = PathBuf::from(registry::uninstall_subkey(cfg.runtime));
    match registry::remove_owned(cfg.install_mode, cfg.runtime, root) {
        Ok(registry::EntryOwner::This) => report.deleted.push(key),
        Ok(registry::EntryOwner::Missing) => {}
        Ok(registry::EntryOwner::Other(location)) => report.kept.push((
            key,
            format!("uninstall entry belongs to another install: {location:?}"),
        )),
        Err(cause) => report.skipped.push((key, format!("{cause:#}"))),
    }
}

/// Delete only the files/dirs we know we placed. Anything else in `root`
/// (Codex logs, user data, foreign files) is left alone.
fn whitelist_delete(root: &Path, report: &mut CleanupReport, on_msg: &impl Fn(UninstallMsg)) {
    on_msg(UninstallMsg::Phase {
        phase: "Deleting versioned installs".into(),
        detail: "".into(),
    });
    cleanup::retry_delete_dir_all(&root.join("versions"), report);

    on_msg(UninstallMsg::Phase {
        phase: "Deleting download cache".into(),
        detail: "".into(),
    });
    cleanup::retry_delete_dir_all(&root.join("downloads"), report);

    remove_config(root, report, on_msg);
}

fn remove_config(root: &Path, report: &mut CleanupReport, on_msg: &impl Fn(UninstallMsg)) {
    on_msg(UninstallMsg::Phase {
        phase: "Removing config".into(),
        detail: "".into(),
    });
    let cfg = root.join(CONFIG_FILENAME);
    match cleanup::retry_delete_file(&cfg) {
        Ok(()) => report.deleted.push(cfg),
        Err(e) => report.skipped.push((cfg, format!("{e}"))),
    }

    // Per-user runtime-state fallback — only ours. Match on embedded
    // install_root so we don't wipe another install's state. launcher.log
    // in the same dir is left for post-uninstall diagnostics.
    match crate::config::clear_state_file_if_ours(root) {
        Ok(Some(p)) => report.deleted.push(p),
        Ok(None) => {}
        Err(e) => report
            .skipped
            .push((std::path::PathBuf::from("state.json"), format!("{e}"))),
    }
}

fn write_report(root: &Path, report: &CleanupReport) -> Result<PathBuf> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let log_path = std::env::temp_dir().join(format!("codex-uninstall-{ts}.log"));
    std::fs::write(&log_path, report.to_log_string(root))
        .with_context(|| format!("writing {}", log_path.display()))?;
    Ok(log_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "codex-uninstall-packages-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(crate::official_package::cache_dir(&root)).unwrap();
        root
    }

    /// A package placed the way the assistant does it: staged, then committed
    /// with its receipt. The staging folder stays, with the first name of the
    /// saved file.
    fn assistant_package(root: &Path) -> PathBuf {
        use crate::official_package as pkg;
        let staging = pkg::new_staging_dir(root).unwrap();
        let staged = staging.join("local-package.msix");
        std::fs::write(&staged, b"package bytes").unwrap();
        let sha256 = pkg::sha256_of(&std::fs::File::open(&staged).unwrap()).unwrap();
        let verified = pkg::VerifiedPackage {
            path: staged.clone(),
            version: "26.1215.5372.0".into(),
            architecture: "x64".into(),
            publisher: pkg::PUBLISHER.into(),
            signer: pkg::PUBLISHER.into(),
            signer_root: "Microsoft Root Certificate Authority 2011".into(),
            sha256,
            size: 13,
            revocation_checked: true,
            bundle: false,
        };
        let stored = pkg::commit(root, &staged, &verified).unwrap();
        assert!(staged.exists());
        stored.path
    }

    #[test]
    fn official_uninstall_removes_only_package_files_it_created() {
        let root = temp_root("mixed");
        let cache = crate::official_package::cache_dir(&root);
        let ours = assistant_package(&root);
        let receipt = cache.join(format!(
            "{}.verified.json",
            ours.file_name().unwrap().to_string_lossy()
        ));
        assert!(ours.exists() && receipt.exists());
        // Named like the assistant's files, but nothing proves they are.
        let it_package = cache.join("OpenAI.Codex_26.1215.4371.0_x64__2p2nqsd0c76g0.msix");
        let foreign = cache.join("IT 安装说明.txt");
        for path in [&it_package, &foreign] {
            std::fs::write(path, b"x").unwrap();
        }
        let mut report = CleanupReport::new();
        remove_official_packages(&root, &mut report);

        // The package, its receipt and the staging folder are gone.
        let mut left: Vec<PathBuf> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        left.sort();
        let mut expected = vec![it_package, foreign];
        expected.sort();
        assert_eq!(left, expected);
        assert!(report.kept.iter().any(|(path, _)| path == &cache));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn official_uninstall_removes_an_empty_package_folder() {
        let root = temp_root("only-ours");
        let cache = crate::official_package::cache_dir(&root);
        assistant_package(&root);
        let mut report = CleanupReport::new();
        remove_official_packages(&root, &mut report);

        assert!(!cache.exists());
        assert!(report.kept.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
