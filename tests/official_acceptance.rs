//! Windows acceptance checks for the official package path, run on demand.
//!
//! They use a real Microsoft package, Windows' own signature check
//! (`WindowsTrust`) and the production prepare / folder code. The
//! registration and every hand-over to Windows are test doubles: nothing is
//! installed, App Installer, the Store and UAC are never called, and the real
//! registration is only read, to show it did not change. Everything is
//! written in a new folder under `%TEMP%` (or `CODEX_OFFICIAL_ACCEPTANCE_DIR`)
//! that is removed afterwards.
//!
//! Ignored by default and gated by their own variables, so `cargo test` never
//! reaches the network. A missing variable fails the test with "没有运行"
//! instead of passing.
//!
//! ```powershell
//! # Optional: simulated registration (default 26.1215.4371.0) and parent folder
//! $env:CODEX_OFFICIAL_ACCEPTANCE_BASELINE = "26.1215.4371.0"
//! $env:CODEX_OFFICIAL_ACCEPTANCE_DIR = "D:\scratch"
//!
//! # Simulated update with the real 5372 package, no network
//! $env:CODEX_OFFICIAL_ACCEPTANCE_MSIX = "D:\pkgs\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix"
//! cargo test --locked --test official_acceptance simulated_update -- --ignored --nocapture --test-threads=1
//!
//! # Real download from Microsoft, and a download cancelled midway
//! $env:CODEX_OFFICIAL_ACCEPTANCE_NETWORK = "1"
//! cargo test --locked --test official_acceptance microsoft_ -- --ignored --nocapture --test-threads=1
//! ```
#![cfg(windows)]

use codex_windows_cn::official_install::{
    cached_status, forget_installed, install, prepare, ElevatedDeploy, InstallResult, PackageEnv,
    PackageEvent, PackageEventKind, PackagePhase, PackageSource,
};
use codex_windows_cn::official_package::{
    self as pkg, InstallMethod, SignatureCheck, VerifiedPackage, PUBLISHER,
};
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DEFAULT_BASELINE: &str = "26.1215.4371.0";
/// The cancel test stops the transfer once this much has arrived.
const CANCEL_AFTER: u64 = 8 * 1024 * 1024;
/// Saving a verified download names the file and writes its receipt. Before
/// it stopped waiting for a deletion, Windows took 3.5 to 5 minutes for it.
const SAVE_LIMIT: Duration = Duration::from_secs(10);

// -- Settings ------------------------------------------------------------------

fn required(name: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| panic!("未设置 {name}，这项验收没有运行（不是通过）"))
}

fn require_network() {
    if std::env::var("CODEX_OFFICIAL_ACCEPTANCE_NETWORK").as_deref() != Ok("1") {
        panic!("未设置 CODEX_OFFICIAL_ACCEPTANCE_NETWORK=1，没有访问微软服务器（不是通过）");
    }
}

fn baseline() -> String {
    let baseline = std::env::var("CODEX_OFFICIAL_ACCEPTANCE_BASELINE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BASELINE.into());
    assert!(
        pkg::version_key(&baseline).is_some(),
        "模拟基线 {baseline} 不是四段版本号"
    );
    baseline
}

/// The real registration, read only.
fn real_registration() -> Result<Option<String>, String> {
    codex_windows_cn::package_runtime::detect()
        .map(|found| found.map(|package| package.version))
        .map_err(|cause| format!("{cause:#}"))
}

// -- Throwaway folder ----------------------------------------------------------

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let parent = std::env::var_os("CODEX_OFFICIAL_ACCEPTANCE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = parent.join(format!(
            "codex-official-acceptance-{label}-{}-{nanos}",
            std::process::id()
        ));
        // A new folder only: nothing that existed before is ever used.
        std::fs::create_dir(&path)
            .unwrap_or_else(|cause| panic!("无法创建临时文件夹 {}：{cause}", path.display()));
        println!("临时文件夹：{}", path.display());
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Can take minutes right after a download; the time shows whether
        // Windows held the deletion in this run.
        let started = Instant::now();
        match std::fs::remove_dir_all(&self.0) {
            Ok(()) => println!(
                "已删除临时文件夹，用时 {:.1}s",
                started.elapsed().as_secs_f64()
            ),
            Err(cause) => println!(
                "临时文件夹未能删除（{cause}），请手动删除：{}",
                self.0.display()
            ),
        }
    }
}

fn sha256(path: &Path) -> String {
    let file = File::open(path).unwrap_or_else(|e| panic!("{}：{e}", path.display()));
    pkg::sha256_of(&file).unwrap().to_ascii_lowercase()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|list| {
            list.filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Every file below `dir`, without following links.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(list) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in list.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => found.extend(files_under(&path)),
            Ok(_) => found.push(path),
            Err(_) => {}
        }
    }
    found
}

fn receipt_of(package: &Path) -> PathBuf {
    let mut name = package.file_name().unwrap().to_os_string();
    name.push(".verified.json");
    package.with_file_name(name)
}

fn step(number: usize, text: &str, since: Instant) {
    println!(
        "[{number}] {text}（+{:.1}s）",
        since.elapsed().as_secs_f64()
    );
}

// -- Simulated Windows ---------------------------------------------------------

/// Registration and hand-over are simulated; the signature check is Windows'
/// own, and downloads (when enabled) go to Microsoft through the production
/// client.
struct SimulatedWindows {
    registered: RefCell<Option<String>>,
    network: bool,
    cancel: AtomicBool,
    cancel_after: Option<u64>,
    cancelled_at: Cell<Option<Instant>>,
    /// Versions Microsoft answered, one per query.
    answers: RefCell<Vec<String>>,
    /// Answers that were taken and started downloading.
    downloads: Cell<usize>,
    received: Cell<u64>,
    total: Cell<Option<u64>>,
    handed_over: RefCell<Vec<PathBuf>>,
}

impl SimulatedWindows {
    fn new(registered: &str, network: bool) -> Self {
        Self {
            registered: RefCell::new(Some(registered.to_string())),
            network,
            cancel: AtomicBool::new(false),
            cancel_after: None,
            cancelled_at: Cell::new(None),
            answers: RefCell::new(Vec::new()),
            downloads: Cell::new(0),
            received: Cell::new(0),
            total: Cell::new(None),
            handed_over: RefCell::new(Vec::new()),
        }
    }

    fn set_registered(&self, version: &str) {
        *self.registered.borrow_mut() = Some(version.to_string());
    }

    fn prepare(
        &self,
        root: &Path,
        source: &PackageSource,
        publish: &mut dyn FnMut(PackageEvent),
    ) -> PackageEvent {
        prepare(root, source, self, &self.cancel, publish)
    }
}

impl PackageEnv for SimulatedWindows {
    fn registered(&self) -> anyhow::Result<Option<String>> {
        Ok(self.registered.borrow().clone())
    }

    fn architectures(&self) -> &'static [&'static str] {
        pkg::platform_architectures()
    }

    fn signature(&self) -> &dyn SignatureCheck {
        &pkg::WindowsTrust
    }

    fn download(
        &self,
        dir: &Path,
        accept: &dyn Fn(&str) -> anyhow::Result<()>,
        progress: &mut dyn FnMut(u64, Option<u64>) -> anyhow::Result<()>,
    ) -> anyhow::Result<PathBuf> {
        assert!(self.network, "这个场景不应访问微软服务器");
        let record = |version: &str| -> anyhow::Result<()> {
            self.answers.borrow_mut().push(version.to_string());
            accept(version)?;
            self.downloads.set(self.downloads.get() + 1);
            Ok(())
        };
        let mut watch = |done: u64, total: Option<u64>| -> anyhow::Result<()> {
            self.received.set(done);
            self.total.set(total);
            if let Some(limit) = self.cancel_after {
                if done >= limit && !self.cancel.swap(true, Ordering::SeqCst) {
                    self.cancelled_at.set(Some(Instant::now()));
                }
            }
            progress(done, total)
        };
        codex_windows_cn::store::download_latest_if(
            codex_windows_cn::store::PRODUCT_ID_CODEX,
            dir,
            &record,
            &mut watch,
        )
        .map(|result| result.msix_path)
    }

    fn app_installer_available(&self) -> bool {
        true
    }

    fn can_elevate(&self) -> bool {
        false
    }

    /// Records the file the user would confirm; App Installer is never opened.
    fn launch_app_installer(&self, path: &Path) -> Result<(), u32> {
        self.handed_over.borrow_mut().push(path.to_path_buf());
        Ok(())
    }

    fn deploy_elevated(&self, _package: &VerifiedPackage) -> Result<ElevatedDeploy, String> {
        panic!("验收测试禁止提权安装");
    }

    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Prints each phase once and download progress in 10 % steps.
fn reporter(since: Instant) -> impl FnMut(PackageEvent) {
    let mut last_phase: Option<PackagePhase> = None;
    let mut last_tenth = 0;
    move |event| {
        if event.phase != last_phase {
            last_phase = event.phase;
            println!(
                "  {}（+{:.1}s）",
                event.message,
                since.elapsed().as_secs_f64()
            );
        }
        if let (Some(done), Some(total)) = (event.done, event.total) {
            let tenth = (done * 10).checked_div(total).unwrap_or(0);
            if tenth > last_tenth {
                last_tenth = tenth;
                println!("  已下载 {} / {} MB", done >> 20, total >> 20);
            }
        }
    }
}

fn read_receipt(package: &Path) -> serde_json::Value {
    let raw = std::fs::read(receipt_of(package))
        .unwrap_or_else(|e| panic!("缺少校验记录 {}：{e}", receipt_of(package).display()));
    serde_json::from_slice(&raw).expect("校验记录应是 JSON")
}

// -- Simulated update with the real package --------------------------------------

/// "Update available" end to end: an IT copy of the real package sits in the
/// folder under the Store's name, the user picks it, the assistant verifies a
/// copy with Windows' check and keeps it under its own receipt, the status is
/// read again, the hand-over goes to the double, and once the simulated
/// registration reaches the new version only the assistant's copy is removed.
#[test]
#[ignore = "Windows acceptance: set CODEX_OFFICIAL_ACCEPTANCE_MSIX to a real newer package"]
fn simulated_update_with_the_real_package() {
    let source = PathBuf::from(required("CODEX_OFFICIAL_ACCEPTANCE_MSIX"));
    let baseline = baseline();
    let real_before = real_registration();
    println!("Windows 实际注册（只读）：{real_before:?}；模拟注册：{baseline}");
    let started = Instant::now();

    let identity = pkg::read_identity(
        File::open(&source).unwrap_or_else(|e| panic!("{}：{e}", source.display())),
        pkg::platform_architectures(),
    )
    .unwrap_or_else(|rejection| panic!("{}：{rejection}", source.display()));
    assert!(
        pkg::is_newer(&identity.version, &baseline),
        "安装包版本 {} 不高于模拟基线 {baseline}，无法验证“有新版”流程",
        identity.version
    );
    let source_sha = sha256(&source);
    step(
        1,
        &format!("原始文件 {} SHA-256 {source_sha}", identity.version),
        started,
    );

    let scratch = Scratch::new("simulated-update");
    let root = scratch.path();
    let cache = pkg::cache_dir(root);
    std::fs::create_dir_all(&cache).unwrap();
    let it_copy = cache.join(pkg::canonical_name(
        &identity.version,
        &identity.architecture,
        identity.bundle,
    ));
    std::fs::copy(&source, &it_copy).unwrap();
    step(
        2,
        "IT 原件以商店同名放入安装包文件夹（无校验记录）",
        started,
    );

    let windows = SimulatedWindows::new(&baseline, false);
    let mut phases = Vec::new();
    let mut report = reporter(started);
    let event = windows.prepare(
        root,
        &PackageSource::LocalFile {
            path: it_copy.clone(),
        },
        &mut |event| {
            if let Some(phase) = event.phase {
                if phases.last() != Some(&phase) {
                    phases.push(phase);
                }
            }
            report(event);
        },
    );
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    assert!(phases.contains(&PackagePhase::Copying), "{phases:?}");
    assert!(phases.contains(&PackagePhase::Verifying), "{phases:?}");
    assert_eq!(phases.last(), Some(&PackagePhase::Saving), "{phases:?}");
    assert_eq!(event.registered_version.as_deref(), Some(baseline.as_str()));
    let package = event.package.clone().expect("就绪事件应带安装包信息");
    assert_eq!(package.version, identity.version);
    assert_eq!(package.sha256.to_ascii_lowercase(), source_sha);
    let stored = PathBuf::from(&package.path);
    assert_eq!(stored.parent(), Some(cache.as_path()));
    assert_ne!(stored, it_copy, "不得覆盖 IT 原件");
    assert!(
        package.file_name.contains(" (2)."),
        "同名文件已存在，助手的副本应换名：{}",
        package.file_name
    );
    let receipt = read_receipt(&stored);
    assert_eq!(receipt["owner"], "codex-windows-cn");
    assert_eq!(receipt["file"], package.file_name.as_str());
    assert_eq!(receipt["version"], identity.version.as_str());
    assert_eq!(receipt["publisher"], PUBLISHER);
    assert_eq!(
        receipt["sha256"].as_str().unwrap().to_ascii_lowercase(),
        source_sha
    );
    assert!(!receipt_of(&it_copy).exists(), "IT 原件旁不应出现校验记录");
    assert_eq!(sha256(&it_copy), source_sha, "IT 原件不得改动");
    // At most the staging folder of this package, with its first name.
    let staging = entries(&cache)
        .iter()
        .filter(|name| name.starts_with(".staging-"))
        .count();
    assert!(staging <= 1, "{:?}", entries(&cache));
    assert_eq!(windows.downloads.get(), 0);
    assert!(windows.handed_over.borrow().is_empty());
    step(
        3,
        &format!(
            "WindowsTrust 校验通过，签名者 {}，根证书 {}，吊销检查 {}；保存为 {}",
            package.signer,
            receipt["signerRoot"].as_str().unwrap_or("?"),
            package.revocation_checked,
            package.file_name
        ),
        started,
    );

    let before = entries(&cache);
    let status = cached_status(root, &windows).expect("应能读到已校验的安装包");
    assert_eq!(status.kind, PackageEventKind::Ready);
    assert_eq!(
        status.package.as_ref().map(|p| p.path.as_str()),
        Some(package.path.as_str())
    );
    assert_eq!(entries(&cache), before, "读取状态不得改动文件夹");
    step(4, "重读状态：仍是同一个已校验的安装包，文件夹未变", started);

    let again = windows.prepare(root, &PackageSource::Download, &mut reporter(started));
    assert_eq!(again.kind, PackageEventKind::Ready, "{}", again.message);
    assert_eq!(again.package.map(|p| p.path), Some(package.path.clone()));
    assert_eq!(windows.downloads.get(), 0, "已校验的安装包应复用，不再下载");
    step(5, "再次准备：重新校验后复用，没有访问微软服务器", started);

    match install(root, InstallMethod::AppInstaller, &windows) {
        InstallResult::HandedOver {
            baseline: from,
            target,
            ..
        } => {
            assert_eq!(from.as_deref(), Some(baseline.as_str()));
            assert_eq!(target, identity.version);
        }
        other => panic!("应交给（模拟的）安装窗口：{other:?}"),
    }
    assert_eq!(*windows.handed_over.borrow(), vec![stored.clone()]);
    step(
        6,
        "用户确认后交付给测试替身（未打开 App Installer）",
        started,
    );

    assert!(forget_installed(root, &windows).is_empty());
    assert!(cached_status(root, &windows).is_some());
    assert_eq!(entries(&cache), before);
    step(7, "模拟注册仍是基线：不算已安装，不删除任何文件", started);

    windows.set_registered(&identity.version);
    assert!(cached_status(root, &windows).is_none());
    let mut removed = forget_installed(root, &windows);
    removed.retain(|path| {
        !path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".staging-"))
    });
    removed.sort();
    let mut expected = vec![stored.clone(), receipt_of(&stored)];
    expected.sort();
    assert_eq!(removed, expected);
    assert_eq!(
        entries(&cache),
        vec![it_copy.file_name().unwrap().to_string_lossy().into_owned()]
    );
    assert_eq!(sha256(&it_copy), source_sha, "IT 原件不得改动");
    step(
        8,
        "模拟登记新版后：只删除助手的副本和校验记录，IT 原件保留",
        started,
    );

    assert_eq!(sha256(&source), source_sha, "原始文件不得改动");
    assert_eq!(real_registration(), real_before, "Windows 实际注册不应变化");
    step(9, "原始文件未改动，Windows 实际注册未变化", started);
}

// -- Real downloads from Microsoft ---------------------------------------------

fn report_failure(
    what: &str,
    event: &PackageEvent,
    windows: &SimulatedWindows,
    baseline: &str,
) -> ! {
    let answers = windows.answers.borrow().clone();
    let reason = if answers.is_empty() {
        "没有拿到微软的版本答复（网络或接口失败）"
    } else if answers
        .iter()
        .all(|version| !pkg::is_newer(version, baseline))
    {
        "微软这次返回的版本都不高于模拟基线"
    } else {
        "下载或校验没有完成"
    };
    panic!(
        "{what}没有完成（不是通过）：{reason}。助手提示：{}。微软返回：{answers:?}",
        event.message
    );
}

/// A real download from Microsoft's servers against the simulated baseline,
/// verified with Windows' check and kept with its receipt in the throwaway
/// folder.
#[test]
#[ignore = "Windows acceptance: downloads from Microsoft, needs CODEX_OFFICIAL_ACCEPTANCE_NETWORK=1"]
fn microsoft_download_against_the_simulated_baseline() {
    require_network();
    let baseline = baseline();
    let real_before = real_registration();
    println!("Windows 实际注册（只读）：{real_before:?}；模拟注册：{baseline}");
    let scratch = Scratch::new("microsoft-download");
    let root = scratch.path();
    let windows = SimulatedWindows::new(&baseline, true);
    let started = Instant::now();

    let mut saving = None;
    let mut report = reporter(started);
    let event = windows.prepare(root, &PackageSource::Download, &mut |event| {
        if event.phase == Some(PackagePhase::Saving) {
            saving = Some(Instant::now());
        }
        report(event);
    });
    let saved_in = saving.map(|since| since.elapsed());
    println!(
        "微软返回：{:?}，用时 {:.1}s",
        windows.answers.borrow(),
        started.elapsed().as_secs_f64()
    );
    if event.kind != PackageEventKind::Ready {
        assert!(
            files_under(root).is_empty(),
            "失败后不应留下文件：{:?}",
            files_under(root)
        );
        report_failure("真实下载", &event, &windows, &baseline);
    }
    let package = event.package.clone().expect("就绪事件应带安装包信息");
    let stored = PathBuf::from(&package.path);
    assert!(stored.starts_with(root), "{}", stored.display());
    assert!(pkg::is_newer(&package.version, &baseline));
    assert_eq!(windows.downloads.get(), 1);
    let saved_in = saved_in.expect("应经过保存阶段");
    println!("保存用时 {:.1}s", saved_in.as_secs_f64());
    assert!(saved_in < SAVE_LIMIT, "保存用了 {saved_in:?}");
    let receipt = read_receipt(&stored);
    assert_eq!(receipt["owner"], "codex-windows-cn");
    assert_eq!(receipt["publisher"], PUBLISHER);
    assert_eq!(sha256(&stored), package.sha256.to_ascii_lowercase());
    assert!(windows.handed_over.borrow().is_empty());
    println!(
        "下载并校验通过：{} {}，{} MB，签名者 {}，根证书 {}，吊销检查 {}，SHA-256 {}",
        package.version,
        package.architecture,
        package.size >> 20,
        package.signer,
        receipt["signerRoot"].as_str().unwrap_or("?"),
        package.revocation_checked,
        package.sha256
    );
    assert_eq!(real_registration(), real_before, "Windows 实际注册不应变化");
}

/// A real download cancelled once a few megabytes have arrived: the run ends
/// as cancelled and leaves no package or staging files.
#[test]
#[ignore = "Windows acceptance: downloads from Microsoft, needs CODEX_OFFICIAL_ACCEPTANCE_NETWORK=1"]
fn microsoft_download_cancelled_midway() {
    require_network();
    let baseline = baseline();
    let real_before = real_registration();
    let scratch = Scratch::new("microsoft-cancel");
    let root = scratch.path();
    let mut windows = SimulatedWindows::new(&baseline, true);
    windows.cancel_after = Some(CANCEL_AFTER);
    let started = Instant::now();

    let event = windows.prepare(root, &PackageSource::Download, &mut reporter(started));
    let received = windows.received.get();
    println!(
        "微软返回：{:?}，取消前已收到 {} MB / {:?} 字节",
        windows.answers.borrow(),
        received >> 20,
        windows.total.get()
    );
    if windows.cancelled_at.get().is_none() {
        report_failure("中途取消", &event, &windows, &baseline);
    }
    let after_cancel = windows.cancelled_at.get().unwrap().elapsed();
    println!(
        "取消后 {:.2}s 结束：{}",
        after_cancel.as_secs_f64(),
        event.message
    );
    assert_eq!(event.kind, PackageEventKind::Cancelled, "{}", event.message);
    assert!(received >= CANCEL_AFTER);
    if let Some(total) = windows.total.get() {
        assert!(received < total, "下载已经完成，不算中途取消");
    }
    assert!(
        files_under(root).is_empty(),
        "取消后不应留下文件：{:?}",
        files_under(root)
    );
    assert!(pkg::find_ready(root, None).is_none());
    assert!(windows.handed_over.borrow().is_empty());
    assert_eq!(real_registration(), real_before, "Windows 实际注册不应变化");
}
