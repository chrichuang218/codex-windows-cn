//! Get a verified official package ready and hand it to Windows.
//!
//! The Windows steps (reading the registration, downloading from Microsoft,
//! the signature check, App Installer and the package manager) sit behind
//! [`PackageEnv`], so every outcome here can be exercised without touching a
//! real installation. Download and verification never install anything;
//! [`install`] runs only on an explicit user action, and even then only a
//! later registration change counts as success.
use crate::official_package::{
    self as pkg, Expectation, InstallBlock, InstallMethod, Rejection, SignatureCheck,
    VerifiedPackage,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Where the package file comes from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PackageSource {
    /// Microsoft's own delivery servers, the same ones the Store uses.
    Download,
    /// A file the user picked, for example one IT provided.
    LocalFile { path: PathBuf },
}

/// Outcome of a deployment run in the elevated helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElevatedDeploy {
    /// UAC was declined or the helper could not start; nothing ran.
    NotStarted(String),
    /// Windows' package manager returned; `code` 0 means it reported success.
    Finished(DeployReport),
}

pub trait PackageEnv {
    /// Version Windows has registered for this user; `None` when not installed.
    fn registered(&self) -> anyhow::Result<Option<String>>;
    /// Package architectures this computer runs, most preferred first.
    fn architectures(&self) -> &'static [&'static str];
    fn signature(&self) -> &dyn SignatureCheck;
    /// Resolve the latest package on Microsoft's servers and download it into
    /// `dir` only if `accept` takes its version.
    fn download(
        &self,
        dir: &Path,
        accept: &dyn Fn(&str) -> anyhow::Result<()>,
        progress: &mut dyn FnMut(u64, Option<u64>) -> anyhow::Result<()>,
    ) -> anyhow::Result<PathBuf>;
    fn app_installer_available(&self) -> bool;
    fn can_elevate(&self) -> bool;
    /// Open the file in App Installer; `Err` carries the HRESULT.
    fn launch_app_installer(&self, path: &Path) -> Result<(), u32>;
    fn deploy_elevated(&self, package: &VerifiedPackage) -> Result<ElevatedDeploy, String>;
    /// Wait before asking Microsoft's servers again.
    fn pause(&self, _duration: Duration) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PackageEventKind {
    Working,
    /// A verified package newer than the registration is waiting for the user.
    Ready,
    /// Windows already has this version or newer (for example a background
    /// Store update); nothing to install.
    NotNeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PackagePhase {
    Checking,
    Resolving,
    Downloading,
    Copying,
    Verifying,
    /// Verified; moving the file into the package folder and writing its
    /// receipt. Ready is only reported after this.
    Saving,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageSummary {
    pub version: String,
    pub architecture: String,
    pub size: u64,
    pub signer: String,
    pub sha256: String,
    pub path: String,
    pub file_name: String,
    pub folder: String,
    pub revocation_checked: bool,
}

impl PackageSummary {
    fn from_verified(package: &VerifiedPackage) -> Self {
        Self {
            version: package.version.clone(),
            architecture: package.architecture.clone(),
            size: package.size,
            signer: package.signer.clone(),
            sha256: package.sha256.clone(),
            path: package.path.display().to_string(),
            file_name: package
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            folder: package
                .path
                .parent()
                .map(|dir| dir.display().to_string())
                .unwrap_or_default(),
            revocation_checked: package.revocation_checked,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageEvent {
    pub kind: PackageEventKind,
    pub phase: Option<PackagePhase>,
    pub message: String,
    pub done: Option<u64>,
    pub total: Option<u64>,
    pub package: Option<PackageSummary>,
    pub registered_version: Option<String>,
    pub app_installer: bool,
    pub can_elevate: bool,
    pub rejection: Option<Rejection>,
}

impl PackageEvent {
    fn base(kind: PackageEventKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            phase: None,
            message: message.into(),
            done: None,
            total: None,
            package: None,
            registered_version: None,
            app_installer: false,
            can_elevate: false,
            rejection: None,
        }
    }

    pub fn working(phase: PackagePhase, message: impl Into<String>) -> Self {
        Self {
            phase: Some(phase),
            ..Self::base(PackageEventKind::Working, message)
        }
    }

    fn progress(phase: PackagePhase, message: &str, done: u64, total: Option<u64>) -> Self {
        Self {
            done: Some(done),
            total,
            ..Self::working(phase, message)
        }
    }

    pub fn ready(
        package: &VerifiedPackage,
        registered: Option<String>,
        env: &dyn PackageEnv,
    ) -> Self {
        let message = match registered.as_deref() {
            Some(current) => format!("已下载并校验 {}，可从 {current} 原地更新", package.version),
            None => format!("已下载并校验 {}，可以安装", package.version),
        };
        Self {
            package: Some(PackageSummary::from_verified(package)),
            registered_version: registered,
            app_installer: env.app_installer_available(),
            can_elevate: env.can_elevate(),
            ..Self::base(PackageEventKind::Ready, message)
        }
    }

    fn not_needed(current: &str) -> Self {
        Self {
            registered_version: Some(current.to_string()),
            ..Self::base(
                PackageEventKind::NotNeeded,
                format!(
                    "Windows 中已是 {current}（可能已由 Microsoft Store 在后台更新），无需安装"
                ),
            )
        }
    }

    pub fn failed(message: String, rejection: Option<Rejection>) -> Self {
        Self {
            rejection,
            ..Self::base(PackageEventKind::Failed, message)
        }
    }

    fn cancelled() -> Self {
        Self::base(PackageEventKind::Cancelled, "已取消，没有保留未完成的文件")
    }
}

enum Stop {
    Cancelled,
    Failed {
        message: String,
        rejection: Option<Rejection>,
    },
}

fn fail(message: impl Into<String>) -> Stop {
    Stop::Failed {
        message: message.into(),
        rejection: None,
    }
}

impl From<Rejection> for Stop {
    fn from(rejection: Rejection) -> Self {
        Stop::Failed {
            message: rejection.message(),
            rejection: Some(rejection),
        }
    }
}

/// Raised by the progress callback so a cancelled transfer stops promptly.
#[derive(Debug)]
struct CancelledMarker;
impl std::fmt::Display for CancelledMarker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("已取消")
    }
}
impl std::error::Error for CancelledMarker {}

/// Microsoft's servers answered with a version that is not an update.
#[derive(Debug)]
pub struct NotNewerAnswer {
    pub version: String,
    pub registered: String,
}
impl std::fmt::Display for NotNewerAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "微软服务器这次返回的是 {}，不高于 Windows 中的 {}，没有下载",
            self.version, self.registered
        )
    }
}
impl std::error::Error for NotNewerAnswer {}

/// Microsoft's endpoint sometimes briefly answers with an older build.
const RESOLVE_ATTEMPTS: usize = 3;
const RESOLVE_RETRY_DELAY: Duration = Duration::from_secs(3);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

fn check_cancel(cancel: &AtomicBool) -> Result<(), Stop> {
    if cancel.load(Ordering::SeqCst) {
        Err(Stop::Cancelled)
    } else {
        Ok(())
    }
}

/// Download (or copy) and verify a package. Publishes progress and returns
/// the final event; nothing is installed.
pub fn prepare(
    root: &Path,
    source: &PackageSource,
    env: &dyn PackageEnv,
    cancel: &AtomicBool,
    publish: &mut dyn FnMut(PackageEvent),
) -> PackageEvent {
    match prepare_inner(root, source, env, cancel, publish) {
        Ok(event) => event,
        Err(Stop::Cancelled) => PackageEvent::cancelled(),
        Err(Stop::Failed { message, rejection }) => PackageEvent::failed(message, rejection),
    }
}

fn read_registered(env: &dyn PackageEnv) -> Result<Option<String>, Stop> {
    env.registered()
        .map_err(|cause| fail(format!("无法读取 Windows 中的官方安装：{cause:#}")))
}

fn prepare_inner(
    root: &Path,
    source: &PackageSource,
    env: &dyn PackageEnv,
    cancel: &AtomicBool,
    publish: &mut dyn FnMut(PackageEvent),
) -> Result<PackageEvent, Stop> {
    publish(PackageEvent::working(
        PackagePhase::Checking,
        "正在读取 Windows 中的版本",
    ));
    let registered = read_registered(env)?;
    let expect = Expectation {
        registered: registered.as_deref(),
        architectures: env.architectures(),
    };

    if *source == PackageSource::Download {
        let kept = reuse_ready(root, &expect, env, publish);
        // Checking the kept file again takes a while. A cancel pressed
        // meanwhile must not be answered with "ready"; the file stays.
        check_cancel(cancel)?;
        if let Some(ready) = kept {
            return Ok(PackageEvent::ready(&ready, registered, env));
        }
    }
    check_cancel(cancel)?;

    let staging =
        pkg::Staging::new(root).map_err(|cause| fail(format!("无法创建临时文件夹：{cause}")))?;
    let staged = match source {
        PackageSource::Download => download(staging.path(), &expect, env, cancel, publish)?,
        PackageSource::LocalFile { path } => {
            let message = "正在复制所选安装包（原文件不会改动）";
            publish(PackageEvent::working(PackagePhase::Copying, message));
            let mut progress = throttled(PackagePhase::Copying, message, cancel, publish);
            pkg::copy_into(path, staging.path(), &mut progress).map_err(|cause| {
                if cancel.load(Ordering::SeqCst) {
                    Stop::Cancelled
                } else {
                    fail(format!("{cause:#}"))
                }
            })?
        }
    };
    check_cancel(cancel)?;

    publish(PackageEvent::working(
        PackagePhase::Verifying,
        "正在校验产品、发布者、架构、版本和微软签名",
    ));
    let verified = pkg::verify_file(&staged, &expect, env.signature())?;
    check_cancel(cancel)?;

    // The Store may have updated the app while this ran.
    let now = read_registered(env)?;
    if let Some(current) = now.as_deref() {
        if !pkg::is_newer(&verified.version, current) {
            drop(staging);
            pkg::prune(root, None);
            return Ok(PackageEvent::not_needed(current));
        }
    }
    publish(PackageEvent::working(
        PackagePhase::Saving,
        "校验通过，正在保存到安装包文件夹",
    ));
    let stored = pkg::traced(
        "保存已校验的安装包（放置成品并写入校验记录）",
        || pkg::commit(root, &staged, &verified),
    )
    .map_err(|cause| fail(format!("无法保存已校验的安装包：{cause}")))?;
    // The saved file keeps its first name in the staging folder for now.
    // Deleting that name is what Windows has held for minutes, so it waits
    // for a cleanup nobody is waiting for: after the update, before the next
    // package or when uninstalling.
    let leftover = if staged.exists() {
        Some(staging.leave())
    } else {
        drop(staging);
        None
    };
    pkg::traced("清理助手其他旧安装包", || {
        pkg::prune(
            root,
            Some(pkg::Saved {
                package: &stored.path,
                staging: leftover.as_deref(),
            }),
        )
    });
    // A cancel pressed while the file was being saved is still honored,
    // instead of being answered with "ready".
    if cancel.load(Ordering::SeqCst) {
        pkg::prune(root, None);
        return Err(Stop::Cancelled);
    }
    Ok(PackageEvent::ready(&stored, now, env))
}

/// A package verified earlier is checked again instead of downloaded again.
fn reuse_ready(
    root: &Path,
    expect: &Expectation,
    env: &dyn PackageEnv,
    publish: &mut dyn FnMut(PackageEvent),
) -> Option<VerifiedPackage> {
    let ready = pkg::find_ready(root, expect.registered)?;
    publish(PackageEvent::working(
        PackagePhase::Verifying,
        format!("已有下载好的 {}，正在重新校验", ready.version),
    ));
    match pkg::verify_file(&ready.path, expect, env.signature()) {
        Ok(verified) if verified.sha256 == ready.sha256 => Some(verified),
        _ => {
            pkg::prune(root, None);
            None
        }
    }
}

fn throttled<'a>(
    phase: PackagePhase,
    message: &'a str,
    cancel: &'a AtomicBool,
    publish: &'a mut dyn FnMut(PackageEvent),
) -> impl FnMut(u64, Option<u64>) -> anyhow::Result<()> + 'a {
    let mut last: Option<Instant> = None;
    move |done, total| {
        if cancel.load(Ordering::SeqCst) {
            return Err(anyhow::Error::new(CancelledMarker));
        }
        let finished = total == Some(done);
        if finished || last.map_or(true, |at| at.elapsed() >= PROGRESS_INTERVAL) {
            last = Some(Instant::now());
            publish(PackageEvent::progress(phase, message, done, total));
        }
        Ok(())
    }
}

fn download(
    dir: &Path,
    expect: &Expectation,
    env: &dyn PackageEnv,
    cancel: &AtomicBool,
    publish: &mut dyn FnMut(PackageEvent),
) -> Result<PathBuf, Stop> {
    let floor = expect.registered.map(str::to_string);
    let accept = |version: &str| -> anyhow::Result<()> {
        match floor.as_deref() {
            Some(registered) if !pkg::is_newer(version, registered) => {
                Err(anyhow::Error::new(NotNewerAnswer {
                    version: version.to_string(),
                    registered: registered.to_string(),
                }))
            }
            _ => Ok(()),
        }
    };
    let message = "正在从微软官方服务器下载";
    for attempt in 1..=RESOLVE_ATTEMPTS {
        publish(PackageEvent::working(
            PackagePhase::Resolving,
            "正在向微软官方服务器查询安装包",
        ));
        let result = {
            let mut progress = throttled(PackagePhase::Downloading, message, cancel, publish);
            env.download(dir, &accept, &mut progress)
        };
        let cause = match result {
            Ok(path) => return Ok(path),
            Err(cause) => cause,
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(Stop::Cancelled);
        }
        let Some(answer) = cause.downcast_ref::<NotNewerAnswer>() else {
            let reason = crate::microsoft_error::describe(&format!("{cause:#}"));
            return Err(fail(format!("下载失败：{reason}")));
        };
        if attempt == RESOLVE_ATTEMPTS {
            return Err(fail(format!(
                "{answer}。微软接口有时会短暂返回旧版本，请稍后重试"
            )));
        }
        env.pause(RESOLVE_RETRY_DELAY);
        check_cancel(cancel)?;
    }
    unreachable!("the last attempt returns")
}

/// What the assistant shows without a running job: a verified package left
/// from an earlier run, if it is still newer than the registration. Reading
/// the status never changes the folder; packages Windows already has are
/// removed by `forget_installed` once the user's install took effect.
pub fn cached_status(root: &Path, env: &dyn PackageEnv) -> Option<PackageEvent> {
    let registered = env.registered().ok()?;
    pkg::find_ready(root, registered.as_deref())
        .map(|ready| PackageEvent::ready(&ready, registered, env))
}

/// After Windows reports the installed version: remove the assistant's
/// packages that are not newer. Files it did not place stay.
pub fn forget_installed(root: &Path, env: &dyn PackageEnv) -> Vec<PathBuf> {
    match env.registered() {
        Ok(Some(current)) => pkg::prune_installed(root, &current),
        _ => Vec::new(),
    }
}

/// What was stopped for the switch, by whether it runs again. Read back
/// from Windows after the update, whatever its result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recovery {
    pub restored: Vec<String>,
    /// Not running again, each with what the user can do.
    pub unrestored: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum InstallResult {
    /// Windows has the file. Whether it took effect is read from the
    /// registration afterwards, never assumed.
    HandedOver {
        method: InstallMethod,
        baseline: Option<String>,
        target: String,
        message: String,
        recovery: Recovery,
    },
    /// Cancelled, refused or not possible here; nothing was installed and the
    /// verified file stays for another try or for IT.
    Blocked {
        method: InstallMethod,
        block: InstallBlock,
        message: String,
        recovery: Recovery,
    },
    AlreadyCurrent {
        version: String,
        message: String,
    },
    /// No usable verified file; it has to be downloaded or picked again.
    Rejected {
        message: String,
    },
}

/// Hand the verified package to Windows with the method the user chose. The
/// file is verified again first; a version not above the registration is
/// never handed over.
pub fn install(root: &Path, method: InstallMethod, env: &dyn PackageEnv) -> InstallResult {
    let Some(ready) = pkg::find_ready(root, None) else {
        return InstallResult::Rejected {
            message: "没有已校验的安装包，请重新下载或选择安装包".into(),
        };
    };
    let registered = match env.registered() {
        Ok(registered) => registered,
        Err(cause) => {
            return InstallResult::Rejected {
                message: format!("无法读取 Windows 中的官方安装：{cause:#}"),
            }
        }
    };
    if let Some(current) = registered.as_deref() {
        if !pkg::is_newer(&ready.version, current) {
            pkg::prune(root, None);
            return InstallResult::AlreadyCurrent {
                version: current.to_string(),
                message: format!("Windows 中已是 {current}，无需安装"),
            };
        }
    }
    let expect = Expectation {
        registered: registered.as_deref(),
        architectures: env.architectures(),
    };
    let problem = match pkg::verify_file(&ready.path, &expect, env.signature()) {
        Ok(verified) if verified.sha256 == ready.sha256 => None,
        Ok(_) => Some("安装包在校验后被改动过".to_string()),
        Err(rejection) => Some(rejection.to_string()),
    };
    if let Some(problem) = problem {
        // Only bytes the assistant wrote are deleted; a changed file stays
        // but is never offered again.
        let deleted = pkg::prune(root, None).contains(&ready.path);
        let outcome = if deleted {
            "已删除这个文件"
        } else {
            "助手不再使用这个文件，也不会删除它"
        };
        return InstallResult::Rejected {
            message: format!("{problem}。{outcome}，请重新下载或选择安装包"),
        };
    }

    let blocked_after =
        |block: InstallBlock, message: String, recovery: Recovery| InstallResult::Blocked {
            method,
            block,
            message,
            recovery,
        };
    let blocked = |block, message| blocked_after(block, message, Recovery::default());
    let handed_over = |message: &str, recovery: Recovery| InstallResult::HandedOver {
        method,
        baseline: registered.clone(),
        target: ready.version.clone(),
        message: message.into(),
        recovery,
    };
    match method {
        InstallMethod::AppInstaller => {
            if !env.app_installer_available() {
                return blocked(
                    InstallBlock::Unavailable,
                    pkg::install_block_message(InstallBlock::Unavailable, 0),
                );
            }
            match env.launch_app_installer(&ready.path) {
                Ok(()) => handed_over(
                    "请在 Windows 安装窗口中核对发布者和版本后确认，完成后助手会自动读取实际版本",
                    Recovery::default(),
                ),
                Err(code) => {
                    let block = pkg::classify_install_error(code);
                    blocked(block, pkg::install_block_message(block, code))
                }
            }
        }
        InstallMethod::Elevated => {
            if !env.can_elevate() {
                return blocked(
                    InstallBlock::NeedsAdmin,
                    "当前账户不是管理员，用其他账户提权会装到那个账户。已校验的安装包仍保留，可交给 IT 安装".into(),
                );
            }
            match env.deploy_elevated(&ready) {
                Ok(ElevatedDeploy::NotStarted(detail)) => blocked(
                    InstallBlock::Cancelled,
                    format!("没有获得管理员权限，未安装（{detail}）"),
                ),
                Ok(ElevatedDeploy::Finished(report)) if report.code == 0 => {
                    handed_over("Windows 已处理安装，正在读取实际版本", report.recovery)
                }
                Ok(ElevatedDeploy::Finished(report)) => {
                    let block = if report.cancelled {
                        InstallBlock::Cancelled
                    } else {
                        pkg::classify_install_error(report.code)
                    };
                    // Which programs were in use and how the wait ended, as the
                    // administrator helper saw them.
                    if let Some(message) = report.in_use {
                        return blocked_after(block, message, report.recovery);
                    }
                    let mut message = pkg::install_block_message(block, report.code);
                    if !report.text.trim().is_empty() && block == InstallBlock::Other {
                        message.push_str(&format!("：{}", report.text.trim()));
                    }
                    blocked_after(block, message, report.recovery)
                }
                Err(message) => InstallResult::Rejected { message },
            }
        }
    }
}

/// Request file for the elevated helper. The helper trusts none of it: the
/// file is copied, verified and compared with `sha256` again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployRequest {
    pub path: PathBuf,
    pub sha256: String,
    pub user_sid: String,
    /// The assistant window waiting for the result. While programs keep the
    /// package in use, the helper stops waiting once this process is gone.
    #[serde(default)]
    pub launcher_pid: u32,
}

/// What Windows' package manager said, returned by the elevated helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployReport {
    pub code: u32,
    pub text: String,
    /// Windows reported the package in use (0x80073D02): the programs found
    /// running with its identity and how the wait for them ended.
    #[serde(default)]
    pub in_use: Option<String>,
    /// The user stopped waiting for those programs; nothing was installed.
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub recovery: Recovery,
}

impl DeployReport {
    /// Windows' answer without an in-use wait.
    pub fn windows(code: u32, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
            in_use: None,
            cancelled: false,
            recovery: Recovery::default(),
        }
    }
}

impl From<crate::package_in_use::Outcome> for DeployReport {
    fn from(outcome: crate::package_in_use::Outcome) -> Self {
        Self {
            code: outcome.code,
            text: outcome.text,
            in_use: outcome.in_use,
            cancelled: outcome.cancelled,
            recovery: Recovery {
                restored: outcome.restored,
                unrestored: outcome.unrestored,
            },
        }
    }
}

/// Copy the package into `dir` (a folder only administrators can change),
/// verify the copy there and compare it with the file the user saw verified.
/// Windows then installs exactly the bytes that were checked.
pub fn verified_copy(
    src: &Path,
    dir: &Path,
    sha256: &str,
    expect: &Expectation,
    signature: &dyn SignatureCheck,
) -> Result<VerifiedPackage, String> {
    let copy =
        pkg::copy_into(src, dir, &mut |_, _| Ok(())).map_err(|cause| format!("{cause:#}"))?;
    let verified = pkg::verify_file(&copy, expect, signature).map_err(|r| r.message())?;
    if !verified.sha256.eq_ignore_ascii_case(sha256) {
        return Err("安装包与助手校验过的文件不一致，已停止".into());
    }
    Ok(verified)
}
