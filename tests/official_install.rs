//! Official package download, verification and hand-over, simulated end to
//! end. Packages are synthetic archives in throwaway folders; the signature
//! check, Microsoft's servers, App Installer and the package manager are
//! fakes. Nothing here reads or changes the real Windows registration.
//!
//! The check against real Microsoft files is `real_package_files_verify_only`
//! at the bottom (Windows, ignored by default, never deploys).
use codex_windows_cn::official_install::{
    cached_status, forget_installed, install, prepare, verified_copy, DeployReport, ElevatedDeploy,
    InstallResult, PackageEnv, PackageEvent, PackageEventKind, PackagePhase, PackageSource,
    Recovery,
};
use codex_windows_cn::official_package::{
    self as pkg, Expectation, InstallBlock, InstallMethod, Rejection, SignatureCheck, SignerInfo,
    VerifiedPackage, PUBLISHER,
};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

const OLD: &str = "26.1215.4371.0";
const NEW: &str = "26.1215.5372.0";
const NEWER: &str = "26.1218.6710.0";
const X64: &[&str] = &["x64", "neutral"];

// -- Synthetic packages ------------------------------------------------------

#[derive(Clone)]
struct Spec {
    name: &'static str,
    publisher: &'static str,
    version: String,
    arch: &'static str,
    signed: bool,
    entry: &'static str,
}

fn spec(version: &str) -> Spec {
    Spec {
        name: "OpenAI.Codex",
        publisher: PUBLISHER,
        version: version.to_string(),
        arch: "x64",
        signed: true,
        entry: "app/ChatGPT.exe",
    }
}

fn manifest(spec: &Spec) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="{}" Publisher="{}" Version="{}" ProcessorArchitecture="{}"/>
  <Dependencies><PackageDependency Name="Microsoft.VCLibs.140.00" Publisher="CN=Microsoft Corporation" MinVersion="14.0.0.0"/></Dependencies>
  <Applications>
    <Application Id="App" Executable="{}"/>
    <Application Id="Skydive" Executable="app/ChatGPT.exe"/>
  </Applications>
</Package>"#,
        spec.name, spec.publisher, spec.version, spec.arch, spec.entry
    )
}

fn write_package(path: &Path, spec: &Spec) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("AppxManifest.xml", options).unwrap();
    zip.write_all(manifest(spec).as_bytes()).unwrap();
    zip.start_file("AppxBlockMap.xml", options).unwrap();
    zip.write_all(b"<BlockMap/>").unwrap();
    zip.start_file("app/ChatGPT.exe", options).unwrap();
    zip.write_all(&vec![7u8; 4096]).unwrap();
    if spec.signed {
        zip.start_file("AppxSignature.p7x", options).unwrap();
        zip.write_all(b"PKCX-not-a-real-signature").unwrap();
    }
    zip.finish().unwrap();
}

fn write_bundle(path: &Path, packages: &[(&str, &str)]) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    let entries: String = packages
        .iter()
        .map(|(arch, version)| {
            format!(r#"<Package Type="application" Version="{version}" Architecture="{arch}" FileName="OpenAI.Codex_{version}_{arch}.msix"/>"#)
        })
        .collect();
    zip.start_file("AppxMetadata/AppxBundleManifest.xml", options)
        .unwrap();
    zip.write_all(
        format!(
            r#"<Bundle xmlns="http://schemas.microsoft.com/appx/2013/bundle"><Identity Name="OpenAI.Codex" Publisher="{PUBLISHER}" Version="2026.1215.5372.0"/><Packages>{entries}<Package Type="resource" Version="1.0.0.0" ResourceId="zh-cn" FileName="res.msix"/></Packages></Bundle>"#
        )
        .as_bytes(),
    )
    .unwrap();
    zip.start_file("AppxSignature.p7x", options).unwrap();
    zip.write_all(b"PKCX").unwrap();
    zip.finish().unwrap();
}

// -- Fake signature check ----------------------------------------------------

#[derive(Clone)]
enum Trust {
    Good,
    Broken,
    OtherSigner,
    OtherRoot,
}

struct FakeTrust(Trust);

impl SignatureCheck for FakeTrust {
    fn check(&self, _file: &File, _path: &Path) -> Result<SignerInfo, String> {
        let good = SignerInfo {
            subject: PUBLISHER.into(),
            issuer: "CN=Microsoft Marketplace CA G 027".into(),
            root: "CN=Microsoft Root Certificate Authority 2011".into(),
            microsoft_root: true,
            revocation_checked: true,
        };
        match self.0 {
            Trust::Good => Ok(good),
            Trust::Broken => Err("文件内容与签名不符，可能已损坏或被改动（0x80096010）".into()),
            Trust::OtherSigner => Ok(SignerInfo {
                subject: "CN=Contoso IT".into(),
                ..good
            }),
            Trust::OtherRoot => Ok(SignerInfo {
                microsoft_root: false,
                root: "CN=Contoso Root".into(),
                ..good
            }),
        }
    }
}

// -- Fake Windows ------------------------------------------------------------

struct FakeEnv {
    /// Registration seen by successive reads; the last one sticks.
    registered: RefCell<VecDeque<Option<String>>>,
    /// What Microsoft's servers answer, one per resolve; the last one sticks.
    served: RefCell<VecDeque<Spec>>,
    trust: FakeTrust,
    downloads: Cell<usize>,
    resolves: Cell<usize>,
    pauses: Cell<usize>,
    app_installer: bool,
    can_elevate: bool,
    launch: Result<(), u32>,
    elevated: Result<ElevatedDeploy, String>,
    launched: RefCell<Vec<PathBuf>>,
    deployed: RefCell<Vec<VerifiedPackage>>,
    cancel_on_progress: Option<Arc<AtomicBool>>,
    /// Pressed on the second registration read: after verification, right
    /// before the verified file is saved.
    cancel_before_save: Option<Arc<AtomicBool>>,
    registered_reads: Cell<usize>,
    /// Error chain the download fails with, worded like the real client's.
    download_error: Option<String>,
    /// Assistant folder cleaned up while the download runs, as the window
    /// does when Windows reports a version installed from somewhere else.
    cleanup_during_download: Option<PathBuf>,
    cleaned: RefCell<Vec<PathBuf>>,
}

impl FakeEnv {
    fn new(registered: Option<&str>, served: Spec) -> Self {
        Self {
            registered: RefCell::new(VecDeque::from([registered.map(str::to_string)])),
            served: RefCell::new(VecDeque::from([served])),
            trust: FakeTrust(Trust::Good),
            downloads: Cell::new(0),
            resolves: Cell::new(0),
            pauses: Cell::new(0),
            app_installer: true,
            can_elevate: false,
            launch: Ok(()),
            elevated: Ok(ElevatedDeploy::Finished(DeployReport::windows(0, ""))),
            launched: RefCell::new(Vec::new()),
            deployed: RefCell::new(Vec::new()),
            cancel_on_progress: None,
            cancel_before_save: None,
            registered_reads: Cell::new(0),
            download_error: None,
            cleanup_during_download: None,
            cleaned: RefCell::new(Vec::new()),
        }
    }

    fn then_registered(self, next: Option<&str>) -> Self {
        self.registered
            .borrow_mut()
            .push_back(next.map(str::to_string));
        self
    }

    fn set_registered(&self, now: Option<&str>) {
        *self.registered.borrow_mut() = VecDeque::from([now.map(str::to_string)]);
    }

    fn serving(self, answers: &[Spec]) -> Self {
        *self.served.borrow_mut() = answers.iter().cloned().collect();
        self
    }

    fn sticky<T: Clone>(queue: &RefCell<VecDeque<T>>) -> T {
        let mut queue = queue.borrow_mut();
        if queue.len() > 1 {
            queue.pop_front().unwrap()
        } else {
            queue.front().cloned().unwrap()
        }
    }
}

impl PackageEnv for FakeEnv {
    fn registered(&self) -> anyhow::Result<Option<String>> {
        self.registered_reads.set(self.registered_reads.get() + 1);
        if let (2, Some(cancel)) = (self.registered_reads.get(), &self.cancel_before_save) {
            cancel.store(true, Ordering::SeqCst);
        }
        Ok(Self::sticky(&self.registered))
    }
    fn architectures(&self) -> &'static [&'static str] {
        X64
    }
    fn signature(&self) -> &dyn SignatureCheck {
        &self.trust
    }
    fn download(
        &self,
        dir: &Path,
        accept: &dyn Fn(&str) -> anyhow::Result<()>,
        progress: &mut dyn FnMut(u64, Option<u64>) -> anyhow::Result<()>,
    ) -> anyhow::Result<PathBuf> {
        self.resolves.set(self.resolves.get() + 1);
        if let Some(chain) = &self.download_error {
            return Err(anyhow::anyhow!(chain.clone()));
        }
        let served = Self::sticky(&self.served);
        accept(&served.version)?;
        self.downloads.set(self.downloads.get() + 1);
        let path = dir.join(format!(
            "OpenAI.Codex_{}_x64__2p2nqsd0c76g0.msix",
            served.version
        ));
        write_package(&path, &served);
        if let Some(root) = &self.cleanup_during_download {
            *self.cleaned.borrow_mut() = forget_installed(root, self);
        }
        let size = std::fs::metadata(&path)?.len();
        progress(size / 2, Some(size))?;
        if let Some(cancel) = &self.cancel_on_progress {
            cancel.store(true, Ordering::SeqCst);
        }
        progress(size, Some(size))?;
        Ok(path)
    }
    fn app_installer_available(&self) -> bool {
        self.app_installer
    }
    fn can_elevate(&self) -> bool {
        self.can_elevate
    }
    fn launch_app_installer(&self, path: &Path) -> Result<(), u32> {
        self.launched.borrow_mut().push(path.to_path_buf());
        self.launch
    }
    fn deploy_elevated(&self, package: &VerifiedPackage) -> Result<ElevatedDeploy, String> {
        self.deployed.borrow_mut().push(package.clone());
        self.elevated.clone()
    }
    fn pause(&self, _duration: std::time::Duration) {
        self.pauses.set(self.pauses.get() + 1);
    }
}

// -- Helpers -----------------------------------------------------------------

/// Names in `dir`, sorted; none if it does not exist.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Volume, file number and number of names. Two paths are the same file, not
/// two copies, only when volume and file number are equal.
#[cfg(unix)]
fn file_identity(path: &Path) -> (u64, u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino(), meta.nlink())
}

#[cfg(windows)]
fn file_identity(path: &Path) -> (u64, u64, u64) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let file = File::open(path).unwrap();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.unwrap();
    (
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        u64::from(info.nNumberOfLinks),
    )
}

struct TestRoot(PathBuf);

impl TestRoot {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "codex-official-install-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn cache_entries(&self) -> Vec<String> {
        names_in(&pkg::cache_dir(&self.0))
    }
    /// Staging folders in the package folder, with the files they hold.
    fn staging_files(&self) -> Vec<PathBuf> {
        self.cache_entries()
            .into_iter()
            .filter(|name| name.starts_with(".staging-"))
            .flat_map(|name| {
                let dir = pkg::cache_dir(&self.0).join(name);
                std::fs::read_dir(dir)
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| path.extension().is_some_and(|ext| ext == "msix"))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
    /// Name of the one staging folder a save leaves. It holds the assistant's
    /// marker and the first name of `saved`, nothing else. That name is a
    /// hard link: the same file, never a second copy on the disk.
    fn staging_linked_to(&self, saved: &Path) -> String {
        let first = self.staging_files();
        assert_eq!(first.len(), 1, "{:?}", self.cache_entries());
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        let dir = first[0].parent().unwrap();
        assert_eq!(
            names_in(dir),
            vec![".codex-windows-cn-staging".to_string(), name(&first[0])]
        );
        let identity = file_identity(saved);
        assert_eq!(file_identity(&first[0]), identity);
        assert_eq!(identity.2, 2, "exactly the saved and the first name");
        name(dir)
    }
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(root: &TestRoot, source: PackageSource, env: &FakeEnv) -> (PackageEvent, Vec<PackageEvent>) {
    let cancel = env
        .cancel_on_progress
        .clone()
        .or_else(|| env.cancel_before_save.clone())
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let mut events = Vec::new();
    let last = prepare(root.path(), &source, env, &cancel, &mut |event| {
        events.push(event)
    });
    (last, events)
}

fn download(root: &TestRoot, env: &FakeEnv) -> PackageEvent {
    run(root, PackageSource::Download, env).0
}

fn canonical(version: &str) -> String {
    pkg::canonical_name(version, "x64", false)
}

// -- Download and verification ----------------------------------------------

#[test]
fn first_install_downloads_and_verifies_without_installing() {
    let root = TestRoot::new("first");
    let env = FakeEnv::new(None, spec(NEW));
    let (event, events) = run(&root, PackageSource::Download, &env);

    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    let package = event.package.expect("package");
    assert_eq!(package.version, NEW);
    assert_eq!(package.architecture, "x64");
    assert_eq!(package.signer, PUBLISHER);
    assert_eq!(package.sha256.len(), 64);
    assert_eq!(event.registered_version, None);
    assert!(event.app_installer);
    let saved = PathBuf::from(&package.path);
    let entries = vec![
        root.staging_linked_to(&saved),
        canonical(NEW),
        receipt_name(&canonical(NEW)),
    ];
    assert_eq!(root.cache_entries(), entries);
    assert!(
        events.iter().any(|e| e.done.is_some()),
        "download progress was published"
    );
    assert!(env.launched.borrow().is_empty() && env.deployed.borrow().is_empty());

    // Nothing goes while Windows has no version; then everything does,
    // including the package folder itself.
    assert!(forget_installed(root.path(), &env).is_empty());
    assert_eq!(root.cache_entries(), entries);
    env.set_registered(Some(NEW));
    forget_installed(root.path(), &env);
    assert!(
        !pkg::cache_dir(root.path()).exists(),
        "{:?}",
        root.cache_entries()
    );
}

/// The step after a passed check is shown as saving, not as still verifying,
/// and Ready only follows once the file is saved. A rejected package or one
/// Windows no longer needs is never shown as being saved.
#[test]
fn saving_is_shown_only_after_the_check_passed_and_before_ready() {
    let phases = |events: &[PackageEvent]| -> Vec<PackagePhase> {
        events.iter().filter_map(|event| event.phase).collect()
    };

    let root = TestRoot::new("saving");
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let (event, events) = run(&root, PackageSource::Download, &env);
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    let seen = phases(&events);
    let verifying = seen.iter().position(|p| *p == PackagePhase::Verifying);
    let saving = seen.iter().position(|p| *p == PackagePhase::Saving);
    assert!(verifying.is_some() && saving > verifying, "{seen:?}");
    assert_eq!(seen.last(), Some(&PackagePhase::Saving), "{seen:?}");

    let root = TestRoot::new("saving-rejected");
    let mut env = FakeEnv::new(Some(OLD), spec(NEW));
    env.trust = FakeTrust(Trust::Broken);
    let (event, events) = run(&root, PackageSource::Download, &env);
    assert_eq!(event.kind, PackageEventKind::Failed, "{}", event.message);
    assert!(!phases(&events).contains(&PackagePhase::Saving));

    let root = TestRoot::new("saving-not-needed");
    let env = FakeEnv::new(Some(OLD), spec(NEW)).then_registered(Some(NEW));
    let (event, events) = run(&root, PackageSource::Download, &env);
    assert_eq!(event.kind, PackageEventKind::NotNeeded, "{}", event.message);
    assert!(!phases(&events).contains(&PackagePhase::Saving));
}

#[test]
fn update_skips_answers_that_are_not_newer_than_the_registration() {
    let root = TestRoot::new("flapping");
    let env = FakeEnv::new(Some(OLD), spec(OLD)).serving(&[spec(OLD), spec(OLD), spec(NEW)]);
    let event = download(&root, &env);

    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    assert_eq!(event.package.unwrap().version, NEW);
    assert_eq!(event.registered_version.as_deref(), Some(OLD));
    assert_eq!(
        (env.resolves.get(), env.downloads.get(), env.pauses.get()),
        (3, 1, 2)
    );
}

#[test]
fn an_older_answer_never_downloads_or_poses_as_an_update() {
    let root = TestRoot::new("older");
    let env = FakeEnv::new(Some(NEW), spec(OLD));
    let event = download(&root, &env);

    assert_eq!(event.kind, PackageEventKind::Failed);
    assert!(
        event.message.contains(OLD) && event.message.contains("不高于"),
        "{}",
        event.message
    );
    assert_eq!(env.downloads.get(), 0);
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

#[test]
fn a_verified_download_is_reused_instead_of_downloaded_again() {
    let root = TestRoot::new("reuse");
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    assert_eq!(download(&root, &env).kind, PackageEventKind::Ready);
    let again = download(&root, &env);

    assert_eq!(again.kind, PackageEventKind::Ready);
    assert_eq!(env.downloads.get(), 1);
}

#[test]
fn a_cached_file_changed_after_verification_is_replaced() {
    let root = TestRoot::new("tampered-cache");
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let first = download(&root, &env).package.unwrap();
    flip_last_byte(Path::new(&first.path));
    let again = download(&root, &env);

    assert_eq!(again.kind, PackageEventKind::Ready);
    assert_eq!(env.downloads.get(), 2);
    let again = again.package.unwrap();
    assert_eq!(again.sha256, first.sha256);
    // The changed file is no longer the assistant's: it stays, unreferenced,
    // and the fresh copy takes the next free name.
    assert_ne!(again.path, first.path);
    assert!(Path::new(&first.path).exists());
    // Its first name went; the one left belongs to the fresh copy.
    assert_eq!(file_identity(Path::new(&first.path)).2, 1);
    root.staging_linked_to(Path::new(&again.path));
    assert_eq!(
        pkg::find_ready(root.path(), Some(OLD)).unwrap().path,
        PathBuf::from(&again.path)
    );
}

type RejectionCase = (&'static str, Spec, Trust, fn(&Rejection) -> bool);

#[test]
fn wrong_or_untrusted_packages_are_rejected_and_not_kept() {
    let cases: Vec<RejectionCase> = vec![
        (
            "product",
            Spec {
                name: "OpenAI.Other",
                ..spec(NEW)
            },
            Trust::Good,
            |r| matches!(r, Rejection::WrongProduct { .. }),
        ),
        (
            "publisher",
            Spec {
                publisher: "CN=Contoso",
                ..spec(NEW)
            },
            Trust::Good,
            |r| matches!(r, Rejection::WrongPublisher { .. }),
        ),
        (
            "arch",
            Spec {
                arch: "arm64",
                ..spec(NEW)
            },
            Trust::Good,
            |r| matches!(r, Rejection::WrongArchitecture { .. }),
        ),
        (
            "entry",
            Spec {
                entry: "app/helper.exe",
                ..spec(NEW)
            },
            Trust::Good,
            |r| matches!(r, Rejection::NotMainPackage),
        ),
        (
            "version",
            Spec {
                version: "26.1215".into(),
                ..spec(NEW)
            },
            Trust::Good,
            |r| matches!(r, Rejection::BadVersion { .. }),
        ),
        (
            "unsigned",
            Spec {
                signed: false,
                ..spec(NEW)
            },
            Trust::Good,
            |r| matches!(r, Rejection::Unsigned),
        ),
        // A p7x entry is present, but Windows says the signature does not hold.
        ("broken", spec(NEW), Trust::Broken, |r| {
            matches!(r, Rejection::Signature { .. })
        }),
        ("signer", spec(NEW), Trust::OtherSigner, |r| {
            matches!(r, Rejection::SignerMismatch { .. })
        }),
        ("root", spec(NEW), Trust::OtherRoot, |r| {
            matches!(r, Rejection::NotMicrosoftRoot { .. })
        }),
    ];
    for (label, served, trust, expected) in cases {
        let root = TestRoot::new(label);
        let mut env = FakeEnv::new(None, served);
        env.trust = FakeTrust(trust);
        let event = download(&root, &env);
        assert_eq!(
            event.kind,
            PackageEventKind::Failed,
            "{label}: {}",
            event.message
        );
        let rejection = event.rejection.expect(label);
        assert!(expected(&rejection), "{label}: {rejection:?}");
        assert!(
            root.cache_entries().is_empty(),
            "{label}: {:?}",
            root.cache_entries()
        );
    }
}

#[test]
fn a_store_update_in_the_background_makes_the_download_unnecessary() {
    let root = TestRoot::new("background");
    let env = FakeEnv::new(Some(OLD), spec(NEW)).then_registered(Some(NEW));
    let event = download(&root, &env);

    assert_eq!(event.kind, PackageEventKind::NotNeeded, "{}", event.message);
    assert_eq!(event.registered_version.as_deref(), Some(NEW));
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

#[test]
fn cancelling_a_download_leaves_no_files() {
    let root = TestRoot::new("cancel");
    let mut env = FakeEnv::new(Some(OLD), spec(NEW));
    env.cancel_on_progress = Some(Arc::new(AtomicBool::new(false)));
    let event = download(&root, &env);

    assert_eq!(event.kind, PackageEventKind::Cancelled);
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

#[test]
fn a_cancel_pressed_while_the_file_is_saved_is_still_honored() {
    let root = TestRoot::new("cancel-saving");
    let mut env = FakeEnv::new(Some(OLD), spec(NEW));
    env.cancel_before_save = Some(Arc::new(AtomicBool::new(false)));
    let event = download(&root, &env);

    assert_eq!(event.kind, PackageEventKind::Cancelled, "{}", event.message);
    assert_eq!(env.registered_reads.get(), 2);
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

#[test]
fn a_cancel_pressed_while_a_kept_package_is_checked_again_is_honored() {
    let root = TestRoot::new("cancel-reuse");
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let kept = download(&root, &env).package.unwrap();

    let cancel = AtomicBool::new(false);
    let event = prepare(
        root.path(),
        &PackageSource::Download,
        &env,
        &cancel,
        &mut |event| {
            if event.phase == Some(PackagePhase::Verifying) {
                cancel.store(true, Ordering::SeqCst);
            }
        },
    );
    assert_eq!(event.kind, PackageEventKind::Cancelled, "{}", event.message);

    // It was verified before this job: the next try needs no download.
    assert!(Path::new(&kept.path).is_file());
    assert_eq!(download(&root, &env).kind, PackageEventKind::Ready);
    assert_eq!(env.downloads.get(), 1);
}

#[test]
fn a_local_file_is_judged_by_content_and_the_original_stays() {
    let root = TestRoot::new("local");
    let it_dir = TestRoot::new("local-source");
    // IT renamed the file; the name says nothing about what is inside.
    let original = it_dir.path().join("chatgpt-latest.msix");
    write_package(&original, &spec(NEW));
    let before = std::fs::read(&original).unwrap();
    let env = FakeEnv::new(Some(OLD), spec(OLD));
    let event = run(
        &root,
        PackageSource::LocalFile {
            path: original.clone(),
        },
        &env,
    )
    .0;

    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    assert_eq!(event.package.unwrap().version, NEW);
    assert_eq!(std::fs::read(&original).unwrap(), before);
    assert_eq!(env.downloads.get(), 0);
}

#[test]
fn a_file_named_like_a_newer_build_is_judged_by_its_manifest() {
    let root = TestRoot::new("misnamed");
    let it_dir = TestRoot::new("misnamed-source");
    let disguised = it_dir
        .path()
        .join("OpenAI.Codex_99.0.0.0_x64__2p2nqsd0c76g0.msix");
    write_package(&disguised, &spec(OLD));
    let env = FakeEnv::new(Some(OLD), spec(OLD));
    let event = run(&root, PackageSource::LocalFile { path: disguised }, &env).0;

    assert_eq!(event.kind, PackageEventKind::Failed);
    assert!(
        matches!(event.rejection, Some(Rejection::NotNewer { .. })),
        "{:?}",
        event.rejection
    );
    assert!(root.cache_entries().is_empty());
}

#[test]
fn a_bundle_uses_the_inner_package_for_this_computer() {
    let dir = TestRoot::new("bundle");
    let path = dir.path().join("codex.msixbundle");
    write_bundle(
        &path,
        &[("arm64", "26.1215.5372.0"), ("x64", "26.1215.5372.0")],
    );
    let identity = pkg::read_identity(File::open(&path).unwrap(), X64).unwrap();
    assert_eq!(
        (
            identity.architecture.as_str(),
            identity.version.as_str(),
            identity.bundle
        ),
        ("x64", NEW, true)
    );

    write_bundle(&path, &[("arm64", "26.1215.5372.0")]);
    assert!(matches!(
        pkg::read_identity(File::open(&path).unwrap(), X64),
        Err(Rejection::WrongArchitecture { .. })
    ));
}

// -- Hand-over to Windows ----------------------------------------------------

#[test]
fn a_chosen_folder_keeps_its_own_packages_and_an_abandoned_one_is_cleaned() {
    use codex_windows_cn::installer::{ensure_official_root_writable, release_official_root};

    let base = TestRoot::new("chosen");
    // Not there yet: the wizard creates it before the first download.
    let chosen = base.path().join("工具 箱").join("100% CodexCN");
    let created = ensure_official_root_writable(&chosen).unwrap();
    assert_eq!(created, vec![base.path().join("工具 箱"), chosen.clone()]);

    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let cancel = AtomicBool::new(false);
    let event = prepare(
        &chosen,
        &PackageSource::Download,
        &env,
        &cancel,
        &mut |_| {},
    );
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    let ready = pkg::find_ready(&chosen, Some(OLD)).expect("package in the chosen folder");
    assert_eq!(ready.path, pkg::cache_dir(&chosen).join(canonical(NEW)));
    assert!(cached_status(&chosen, &env).is_some());
    // Another folder sees nothing of it.
    let other = TestRoot::new("chosen-other");
    assert!(cached_status(other.path(), &env).is_none());

    // A folder holding a setup is never cleaned this way.
    std::fs::write(chosen.join("updater.json"), b"{}").unwrap();
    assert!(release_official_root(&chosen, &created).is_empty());
    assert!(ready.path.is_file());
    std::fs::remove_file(chosen.join("updater.json")).unwrap();

    // Setup finished elsewhere: only the assistant's files go, and the
    // folders created for this choice once they are empty.
    let foreign = pkg::cache_dir(&chosen).join("IT 提供的说明.txt");
    std::fs::write(&foreign, b"keep").unwrap();
    let removed = release_official_root(&chosen, &created);
    assert!(removed.contains(&ready.path), "{removed:?}");
    assert!(!ready.path.exists());
    assert!(foreign.is_file());
    assert!(chosen.is_dir());

    std::fs::remove_file(&foreign).unwrap();
    release_official_root(&chosen, &created);
    assert!(!base.path().join("工具 箱").exists());
}

fn ready_root(label: &str, env: &FakeEnv) -> TestRoot {
    let root = TestRoot::new(label);
    let event = download(&root, env);
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    root
}

#[test]
fn app_installer_gets_the_reverified_file_and_success_is_not_assumed() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("app-installer", &env);
    let result = install(root.path(), InstallMethod::AppInstaller, &env);

    match result {
        InstallResult::HandedOver {
            method,
            baseline,
            target,
            ..
        } => {
            assert_eq!(method, InstallMethod::AppInstaller);
            assert_eq!(baseline.as_deref(), Some(OLD));
            assert_eq!(target, NEW);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(env.launched.borrow().len(), 1);
    assert!(env.launched.borrow()[0].ends_with(canonical(NEW)));
    // The file stays until Windows reports the new version.
    assert!(pkg::find_ready(root.path(), Some(OLD)).is_some());
}

#[test]
fn first_install_hands_over_without_a_baseline() {
    let env = FakeEnv::new(None, spec(NEW));
    let root = ready_root("first-hand-over", &env);
    match install(root.path(), InstallMethod::AppInstaller, &env) {
        InstallResult::HandedOver {
            baseline: None,
            target,
            ..
        } => assert_eq!(target, NEW),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_background_store_update_before_install_needs_no_installer() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("store-first", &env);
    env.set_registered(Some(NEW));
    let result = install(root.path(), InstallMethod::AppInstaller, &env);

    assert!(
        matches!(result, InstallResult::AlreadyCurrent { ref version, .. } if version == NEW),
        "{result:?}"
    );
    assert!(env.launched.borrow().is_empty());
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

#[test]
fn a_file_changed_after_verification_is_never_handed_over() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("changed", &env);
    let path = pkg::find_ready(root.path(), None).unwrap().path;
    flip_last_byte(&path);
    let result = install(root.path(), InstallMethod::AppInstaller, &env);

    assert!(
        matches!(result, InstallResult::Rejected { ref message } if message.contains("不会删除")),
        "{result:?}"
    );
    assert!(env.launched.borrow().is_empty());
    // Bytes the assistant did not write are not deleted, only disowned.
    assert_eq!(root.cache_entries(), vec![canonical(NEW)]);
    assert!(pkg::find_ready(root.path(), None).is_none());
}

#[test]
fn a_package_failing_verification_later_is_deleted_when_unchanged() {
    let mut env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("untrusted-later", &env);
    env.trust = FakeTrust(Trust::OtherRoot);
    let result = install(root.path(), InstallMethod::AppInstaller, &env);

    assert!(
        matches!(result, InstallResult::Rejected { ref message } if message.contains("已删除")),
        "{result:?}"
    );
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

#[test]
fn cancelled_or_blocked_app_installer_keeps_the_file_for_another_try() {
    for (code, block) in [
        (0x800704C7, InstallBlock::Cancelled),
        (0x80073D1E, InstallBlock::Policy),
        (0x800704EC, InstallBlock::Policy),
        // App Installer not registered for the file type (the 0x80270254 the
        // earlier activation got, or no shell association): never success.
        (0x80270254, InstallBlock::Unavailable),
        (0x80070483, InstallBlock::Unavailable),
    ] {
        let mut env = FakeEnv::new(Some(OLD), spec(NEW));
        env.launch = Err(code);
        let root = ready_root("blocked", &env);
        let result = install(root.path(), InstallMethod::AppInstaller, &env);
        assert!(
            matches!(&result, InstallResult::Blocked { block: b, .. } if *b == block),
            "{result:?}"
        );
        if block == InstallBlock::Unavailable {
            let InstallResult::Blocked { message, .. } = &result else {
                unreachable!()
            };
            assert!(message.contains(&format!("0x{code:08X}")), "{message}");
        }
        assert!(pkg::find_ready(root.path(), Some(OLD)).is_some());
    }
}

#[test]
fn missing_app_installer_is_reported_and_leaves_the_file_for_it() {
    let mut env = FakeEnv::new(Some(OLD), spec(NEW));
    env.app_installer = false;
    let root = ready_root("no-app-installer", &env);
    let result = install(root.path(), InstallMethod::AppInstaller, &env);

    assert!(
        matches!(
            result,
            InstallResult::Blocked {
                block: InstallBlock::Unavailable,
                ..
            }
        ),
        "{result:?}"
    );
    assert!(env.launched.borrow().is_empty());
    assert!(pkg::find_ready(root.path(), Some(OLD)).is_some());
}

#[test]
fn the_administrator_path_is_only_for_the_same_account() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("not-admin", &env);
    let result = install(root.path(), InstallMethod::Elevated, &env);
    assert!(
        matches!(
            result,
            InstallResult::Blocked {
                block: InstallBlock::NeedsAdmin,
                ..
            }
        ),
        "{result:?}"
    );
    assert!(env.deployed.borrow().is_empty());
}

#[test]
fn administrator_install_outcomes() {
    let cases: [(Result<ElevatedDeploy, String>, Option<InstallBlock>); 4] = [
        (
            Ok(ElevatedDeploy::NotStarted("用户取消".into())),
            Some(InstallBlock::Cancelled),
        ),
        (
            Ok(ElevatedDeploy::Finished(DeployReport::windows(
                0x80073D02, "",
            ))),
            Some(InstallBlock::InUse),
        ),
        (
            Ok(ElevatedDeploy::Finished(DeployReport::windows(
                0x80073CFF, "",
            ))),
            Some(InstallBlock::Policy),
        ),
        (
            Ok(ElevatedDeploy::Finished(DeployReport::windows(0, ""))),
            None,
        ),
    ];
    for (outcome, block) in cases {
        let mut env = FakeEnv::new(Some(OLD), spec(NEW));
        env.can_elevate = true;
        env.elevated = outcome;
        let root = ready_root("elevated", &env);
        let result = install(root.path(), InstallMethod::Elevated, &env);
        match (block, &result) {
            (Some(expected), InstallResult::Blocked { block, .. }) => assert_eq!(*block, expected),
            (None, InstallResult::HandedOver { target, .. }) => assert_eq!(target, NEW),
            _ => panic!("{result:?}"),
        }
        assert_eq!(env.deployed.borrow().len(), 1);
    }
}

#[test]
fn administrator_install_reports_the_programs_windows_waited_on() {
    let in_use = "Windows 提示旧版仍有程序在运行（0x80073D02）……\n· 浏览器扩展连接 extension-host.exe（CodexChromeNativeHost，由 ego.exe 启动）";
    let cases = [
        (
            DeployReport {
                in_use: Some(format!("已取消等待，没有安装。{in_use}")),
                cancelled: true,
                ..DeployReport::windows(0x80073D02, "need to be closed")
            },
            InstallBlock::Cancelled,
            "已取消等待",
        ),
        (
            DeployReport {
                in_use: Some(in_use.to_string()),
                ..DeployReport::windows(0x80073D02, "need to be closed")
            },
            InstallBlock::InUse,
            "ego.exe",
        ),
        // An older helper without the details still never blames ChatGPT.
        (
            DeployReport::windows(0x80073D02, ""),
            InstallBlock::InUse,
            "0x80073D02",
        ),
    ];
    for (report, expected, text) in cases {
        let mut env = FakeEnv::new(Some(OLD), spec(NEW));
        env.can_elevate = true;
        env.elevated = Ok(ElevatedDeploy::Finished(report));
        let root = ready_root("elevated-in-use", &env);
        let result = install(root.path(), InstallMethod::Elevated, &env);
        let InstallResult::Blocked { block, message, .. } = &result else {
            panic!("{result:?}");
        };
        assert_eq!(*block, expected);
        assert!(message.contains(text), "{message}");
        assert!(!message.contains("ChatGPT 正在运行"), "{message}");
        // The verified file stays for the next try.
        assert!(pkg::find_ready(root.path(), Some(OLD)).is_some());
    }
}

#[test]
fn what_was_stopped_for_the_update_is_passed_on_whatever_the_result() {
    let recovery = Recovery {
        restored: vec!["ego.exe 的扩展连接".into()],
        unrestored: vec!["沙箱服务还没有恢复运行（拒绝访问）".into()],
    };
    for (code, in_use) in [
        (0, None),
        (0x80073CFF, None),
        (0x80073D02, Some("仍在运行".to_string())),
    ] {
        let mut env = FakeEnv::new(Some(OLD), spec(NEW));
        env.can_elevate = true;
        env.elevated = Ok(ElevatedDeploy::Finished(DeployReport {
            in_use,
            recovery: recovery.clone(),
            ..DeployReport::windows(code, "")
        }));
        let root = ready_root("elevated-recovery", &env);
        match install(root.path(), InstallMethod::Elevated, &env) {
            InstallResult::HandedOver {
                recovery: passed, ..
            } => {
                assert_eq!(code, 0);
                assert_eq!(passed, recovery);
            }
            InstallResult::Blocked {
                recovery: passed, ..
            } => {
                assert_ne!(code, 0);
                assert_eq!(passed, recovery);
            }
            other => panic!("{other:?}"),
        }
    }
    // The helper's own summary keeps both lists on the way to the window.
    let report = DeployReport::from(codex_windows_cn::package_in_use::Outcome {
        restored: vec!["沙箱服务".into()],
        ..Default::default()
    });
    let json = serde_json::to_string(&report).unwrap();
    let read: DeployReport = serde_json::from_str(&json).unwrap();
    assert_eq!(read, report);
    assert_eq!(read.recovery.restored, ["沙箱服务"]);
}

#[test]
fn deploy_reports_from_an_older_helper_still_read() {
    let report: DeployReport = serde_json::from_str(r#"{"code":2147958018,"text":"x"}"#).unwrap();
    assert_eq!(report, DeployReport::windows(0x80073D02, "x"));
}

#[test]
fn the_elevated_copy_must_match_the_verified_file() {
    let source = TestRoot::new("copy-source");
    let admin = TestRoot::new("copy-admin");
    let other = TestRoot::new("copy-admin-other");
    let path = source.path().join("pkg.msix");
    write_package(&path, &spec(NEW));
    let sha256 = pkg::sha256_of(&File::open(&path).unwrap()).unwrap();
    let expect = Expectation {
        registered: Some(OLD),
        architectures: X64,
    };

    let copy = verified_copy(
        &path,
        admin.path(),
        &sha256,
        &expect,
        &FakeTrust(Trust::Good),
    )
    .unwrap();
    assert!(copy.path.starts_with(admin.path()));
    assert_eq!(copy.version, NEW);
    let wrong = verified_copy(
        &path,
        other.path(),
        &"0".repeat(64),
        &expect,
        &FakeTrust(Trust::Good),
    );
    assert!(wrong.is_err());
}

#[test]
fn reading_the_status_never_changes_the_folder() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("status-read-only", &env);
    assert_eq!(
        cached_status(root.path(), &env).unwrap().kind,
        PackageEventKind::Ready
    );
    let before = root.cache_entries();

    env.set_registered(Some(NEW));
    assert!(cached_status(root.path(), &env).is_none());
    assert_eq!(root.cache_entries(), before);
}

#[test]
fn after_windows_reports_the_new_version_only_the_assistants_package_goes() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("forget-installed", &env);
    let note = pkg::cache_dir(root.path()).join("IT 说明.txt");
    std::fs::write(&note, "keep").unwrap();

    // Not installed yet: nothing goes.
    assert!(forget_installed(root.path(), &env).is_empty());
    assert!(pkg::find_ready(root.path(), Some(OLD)).is_some());

    env.set_registered(Some(NEW));
    let ready = pkg::find_ready(root.path(), None).unwrap().path;
    let removed = forget_installed(root.path(), &env);
    assert!(removed.contains(&ready), "{removed:?}");
    assert_eq!(root.cache_entries(), vec!["IT 说明.txt".to_string()]);
}

/// Windows can hold the deletion of a freshly downloaded package for minutes
/// (ADR 0005). So the first name of a saved package is not deleted while the
/// user waits for "ready", nor while the package may still be installed.
#[test]
fn the_first_name_of_a_saved_package_goes_with_a_later_cleanup() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("first-name", &env);
    let saved = pkg::find_ready(root.path(), Some(OLD)).unwrap();
    root.staging_linked_to(&saved.path);
    let first = root.staging_files();

    // Preparing again reuses the package; a registration below it changes
    // nothing either.
    assert_eq!(download(&root, &env).kind, PackageEventKind::Ready);
    assert!(pkg::prune_installed(root.path(), OLD).is_empty());
    assert_eq!(root.staging_files(), first);
    assert!(saved.path.is_file());

    // The next package replaces it, together with its first name.
    let env = FakeEnv::new(Some(NEW), spec(NEWER));
    let event = download(&root, &env);
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    assert!(!saved.path.exists() && !first[0].exists());
    root.staging_linked_to(Path::new(&event.package.unwrap().path));

    // Installed: nothing stays.
    env.set_registered(Some(NEWER));
    forget_installed(root.path(), &env);
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

/// ChatGPT was updated from somewhere else to a build below the one being
/// downloaded. The window follows and cleans up while the download runs:
/// what Windows has now goes, the running job keeps its folder.
#[test]
fn a_cleanup_during_a_download_leaves_the_running_job_alone() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("cleanup-during-download", &env);
    let saved = pkg::find_ready(root.path(), Some(OLD)).unwrap().path;
    let first = root.staging_files();

    let mut env = FakeEnv::new(Some(NEW), spec(NEWER));
    env.cleanup_during_download = Some(root.path().to_path_buf());
    let event = download(&root, &env);

    let cleaned = env.cleaned.borrow();
    assert!(cleaned.contains(&saved), "{cleaned:?}");
    assert!(
        cleaned.iter().any(|dir| first[0].parent() == Some(dir)),
        "{cleaned:?}"
    );
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    let package = event.package.unwrap();
    assert_eq!(package.version, NEWER);
    assert_eq!(
        root.cache_entries(),
        vec![
            root.staging_linked_to(Path::new(&package.path)),
            canonical(NEWER),
            receipt_name(&canonical(NEWER)),
        ]
    );
}

/// App Installer may still read the package when Windows already reports the
/// new version. Both names stay with the receipt then, whichever of them is
/// being read, so that the next cleanup can still take all of it.
#[cfg(windows)]
#[test]
fn a_package_still_being_read_stays_whole_until_the_next_cleanup() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("still-read", &env);
    let saved = pkg::find_ready(root.path(), Some(OLD)).unwrap().path;
    let before = root.cache_entries();
    env.set_registered(Some(NEW));

    let sharing_everything = std::fs::File::open(&saved).unwrap();
    for name in [&saved, &root.staging_files()[0]] {
        let _reader = pkg::open_locked(name).unwrap();
        assert_eq!(
            forget_installed(root.path(), &env),
            Vec::<PathBuf>::new(),
            "read through {}",
            name.display()
        );
        assert_eq!(root.cache_entries(), before);
        root.staging_linked_to(&saved);
    }
    // A reader that would even allow the deletion still keeps the package.
    assert_eq!(forget_installed(root.path(), &env), Vec::<PathBuf>::new());
    assert_eq!(pkg::prune(root.path(), None), Vec::<PathBuf>::new());
    assert_eq!(root.cache_entries(), before);

    drop(sharing_everything);
    let removed = forget_installed(root.path(), &env);
    assert!(removed.contains(&saved), "{removed:?}");
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

// -- What the user reads when something fails ----------------------------------

/// The message carries no English library wording or request URLs.
fn assert_plain_message(message: &str) {
    assert!(!message.contains("://"), "{message}");
    let lower = message.to_ascii_lowercase();
    for english in ["error", "failed", "url", "displaycatalog", "zip", "eocd"] {
        assert!(!lower.contains(english), "{english:?} in {message}");
    }
}

#[test]
fn a_failed_download_names_the_cause_without_the_raw_chain() {
    let root = TestRoot::new("download-error");
    let cases = [
        (
            "DisplayCatalog lookup failed: error sending request for url (https://displaycatalog.mp.microsoft.com/v7.0/products/9PLM9XGG6VKS?market=US&languages=en-US): client error (Connect): tunnel error: failed to create underlying connection: tcp connect error: 由于目标计算机积极拒绝，无法连接。 (os error 10061)",
            &["下载失败：", "代理", "10061"][..],
        ),
        (
            "HTTP status client error (403 Forbidden) for url (https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/x)",
            &["下载失败：", "拒绝了请求", "HTTP 403"][..],
        ),
        (
            "FE3 GetExtendedUpdateInfo2 failed: no usable MSIX URL in GetExtendedUpdateInfo2 response",
            &["下载失败：", "下载链接"][..],
        ),
    ];
    for (chain, expected) in cases {
        let mut env = FakeEnv::new(Some(OLD), spec(NEW));
        env.download_error = Some(chain.to_string());
        let event = download(&root, &env);
        assert_eq!(event.kind, PackageEventKind::Failed, "{}", event.message);
        assert_plain_message(&event.message);
        for part in expected {
            assert!(
                event.message.contains(part),
                "{part:?} missing: {}",
                event.message
            );
        }
        assert!(!event.message.contains("联网"), "{}", event.message);
        assert_eq!(
            env.resolves.get(),
            1,
            "a failure is not retried as an old answer"
        );
        assert!(pkg::find_ready(root.path(), None).is_none());
        assert!(
            root.cache_entries().is_empty(),
            "{:?}",
            root.cache_entries()
        );
    }
}

#[test]
fn a_local_file_that_is_not_a_package_is_described_in_chinese() {
    let root = TestRoot::new("not-a-package");
    let picked = root.path().join("IT 安装包.msix");
    std::fs::write(&picked, b"this is a text file renamed to msix").unwrap();
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let event = local(&root, &picked, &env);
    assert_eq!(event.kind, PackageEventKind::Failed, "{}", event.message);
    assert!(
        matches!(event.rejection, Some(Rejection::NotPackage { .. })),
        "{:?}",
        event.rejection
    );
    assert!(
        event.message.contains("不完整或已损坏"),
        "{}",
        event.message
    );
    assert_plain_message(&event.message);
    // The pick stays as it was and nothing is kept.
    assert_eq!(
        std::fs::read(&picked).unwrap(),
        b"this is a text file renamed to msix"
    );
    assert!(
        root.cache_entries().is_empty(),
        "{:?}",
        root.cache_entries()
    );
}

// -- Folder ownership ----------------------------------------------------------
//
// The package folder can be opened by the user and IT may drop files there.
// Only a package with a receipt the assistant wrote, still holding the bytes
// recorded in it, is the assistant's to reuse or delete.

fn receipt_name(file: &str) -> String {
    format!("{file}.verified.json")
}

fn local(root: &TestRoot, path: &Path, env: &FakeEnv) -> PackageEvent {
    run(
        root,
        PackageSource::LocalFile {
            path: path.to_path_buf(),
        },
        env,
    )
    .0
}

#[test]
fn pruning_leaves_files_the_assistant_did_not_create() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("foreign", &env);
    let foreign = pkg::cache_dir(root.path()).join("IT 说明.txt");
    std::fs::write(&foreign, "keep").unwrap();
    pkg::prune(root.path(), None);
    assert_eq!(root.cache_entries(), vec!["IT 说明.txt".to_string()]);
}

#[test]
fn a_users_package_under_the_assistants_name_is_never_replaced_or_deleted() {
    let root = TestRoot::new("same-name");
    let cache = pkg::cache_dir(root.path());
    std::fs::create_dir_all(&cache).unwrap();
    // IT copied the very build into the folder under the Store name.
    let theirs = cache.join(canonical(NEW));
    write_package(&theirs, &spec(NEW));
    let before = std::fs::read(&theirs).unwrap();

    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let event = download(&root, &env);
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    let ours = PathBuf::from(event.package.unwrap().path);
    assert_ne!(ours, theirs);
    assert_eq!(std::fs::read(&theirs).unwrap(), before);

    // Uninstall-style cleanup takes only the assistant's copy.
    pkg::prune(root.path(), None);
    assert!(!ours.exists());
    assert_eq!(root.cache_entries(), vec![canonical(NEW)]);
    assert_eq!(std::fs::read(&theirs).unwrap(), before);
}

#[test]
fn a_local_file_picked_from_the_folder_itself_stays() {
    let root = TestRoot::new("pick-from-folder");
    let cache = pkg::cache_dir(root.path());
    std::fs::create_dir_all(&cache).unwrap();
    let theirs = cache.join(canonical(NEW));
    write_package(&theirs, &spec(NEW));
    let before = std::fs::read(&theirs).unwrap();
    let env = FakeEnv::new(Some(OLD), spec(OLD));

    let event = local(&root, &theirs, &env);
    assert_eq!(event.kind, PackageEventKind::Ready, "{}", event.message);
    assert_eq!(std::fs::read(&theirs).unwrap(), before);
    // Picking it again replaces only the assistant's own copy.
    let again = local(&root, &theirs, &env);
    assert_eq!(again.kind, PackageEventKind::Ready, "{}", again.message);
    let ours = PathBuf::from(again.package.unwrap().path);
    assert_eq!(ours, PathBuf::from(event.package.unwrap().path));
    // Theirs, ours, our receipt and one staging folder. The pick was copied:
    // our names never point to the user's file.
    assert_eq!(root.cache_entries().len(), 4, "{:?}", root.cache_entries());
    root.staging_linked_to(&ours);
    assert_eq!(file_identity(&theirs).2, 1);
    assert_eq!(std::fs::read(&theirs).unwrap(), before);
}

#[test]
fn receipts_the_assistant_did_not_write_are_ignored_and_kept() {
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("foreign-receipts", &env);
    let cache = pkg::cache_dir(root.path());
    let ours = pkg::find_ready(root.path(), None).unwrap();
    let ours_receipt = std::fs::read_to_string(cache.join(receipt_name(&canonical(NEW)))).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&ours_receipt).unwrap();

    // 1. The same receipt without the assistant's owner marker, next to a
    //    user's copy of an older build.
    let older = canonical("26.1215.4000.0");
    write_package(&cache.join(&older), &spec("26.1215.4000.0"));
    json["owner"] = "someone-else".into();
    json["file"] = older.clone().into();
    json["version"] = "26.1215.4000.0".into();
    std::fs::write(cache.join(receipt_name(&older)), json.to_string()).unwrap();
    // 2. An owner-marked receipt claiming a file that is not a package name.
    let notes = cache.join("notes.txt");
    std::fs::write(&notes, b"package bytes").unwrap();
    let mut claim: serde_json::Value = serde_json::from_str(&ours_receipt).unwrap();
    claim["file"] = "notes.txt".into();
    std::fs::write(cache.join("notes.txt.verified.json"), claim.to_string()).unwrap();
    // 3. Not JSON at all.
    let garbage = receipt_name(&canonical("26.1215.4100.0"));
    std::fs::write(cache.join(&garbage), b"{not json").unwrap();

    assert_eq!(pkg::find_ready(root.path(), None).unwrap().path, ours.path);
    pkg::prune(root.path(), None);
    assert_eq!(
        root.cache_entries(),
        vec![
            canonical("26.1215.4000.0"),
            receipt_name(&canonical("26.1215.4000.0")),
            garbage,
            "notes.txt".to_string(),
            "notes.txt.verified.json".to_string(),
        ]
    );
}

#[test]
fn only_marked_staging_folders_of_the_assistant_are_removed() {
    let root = TestRoot::new("staging");
    let cache = pkg::cache_dir(root.path());
    // A folder left by an interrupted run.
    let leftover = pkg::new_staging_dir(root.path()).unwrap();
    std::fs::write(leftover.join("local-package.msix"), b"partial").unwrap();
    // Look-alikes the assistant did not make.
    let lookalikes = [
        ".staging-old",
        ".staging-1-2-3",
        ".staging-1-2-3-4",
        ".staging-backup-2",
    ];
    for name in lookalikes {
        std::fs::create_dir_all(cache.join(name)).unwrap();
        std::fs::write(cache.join(name).join("keep.msix"), b"keep").unwrap();
    }
    let plain = cache.join(".staging-9-9-9");
    std::fs::write(&plain, b"a file, not a folder").unwrap();
    // Marked, but holding a subfolder someone put there.
    let nested = pkg::new_staging_dir(root.path()).unwrap();
    std::fs::write(nested.join("download.msix"), b"partial").unwrap();
    std::fs::create_dir_all(nested.join("sub")).unwrap();
    std::fs::write(nested.join("sub").join("keep.txt"), b"keep").unwrap();

    let removed = pkg::prune(root.path(), None);
    assert_eq!(removed, vec![leftover.clone()]);
    assert!(!leftover.exists());
    for name in lookalikes {
        assert!(cache.join(name).join("keep.msix").exists(), "{name}");
    }
    assert!(plain.is_file());
    assert!(nested.join("sub").join("keep.txt").exists());
    assert!(!nested.join("download.msix").exists());
}

#[cfg(unix)]
#[test]
fn a_redirected_package_folder_is_never_read_or_changed() {
    use std::os::unix::fs::symlink;
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    // A real, assistant-made package folder somewhere else …
    let elsewhere = ready_root("redirect-target", &env);
    let target = pkg::cache_dir(elsewhere.path());
    let before = elsewhere.cache_entries();
    // … that this root's package folder points to.
    let root = TestRoot::new("redirected");
    symlink(&target, pkg::cache_dir(root.path())).unwrap();

    assert!(pkg::find_ready(root.path(), None).is_none());
    assert!(pkg::prune(root.path(), None).is_empty());
    assert!(cached_status(root.path(), &env).is_none());
    let event = download(&root, &env);
    assert_eq!(event.kind, PackageEventKind::Failed, "{}", event.message);
    assert_eq!(elsewhere.cache_entries(), before);
}

#[cfg(unix)]
#[test]
fn links_inside_the_folder_are_never_followed_or_removed() {
    use std::os::unix::fs::symlink;
    let env = FakeEnv::new(Some(OLD), spec(NEW));
    let root = ready_root("links", &env);
    let cache = pkg::cache_dir(root.path());
    let outside = TestRoot::new("links-outside");
    let victim = outside.path().join("victim.msix");
    write_package(&victim, &spec(NEW));
    let before = std::fs::read(&victim).unwrap();

    // Swap the assistant's package for a link to an outside file with the
    // same bytes, and add a link that looks like a staging folder.
    let ours = cache.join(canonical(NEW));
    std::fs::remove_file(&ours).unwrap();
    symlink(&victim, &ours).unwrap();
    symlink(outside.path(), cache.join(".staging-1-2-3")).unwrap();

    assert!(pkg::find_ready(root.path(), None).is_none());
    pkg::prune(root.path(), None);
    assert_eq!(std::fs::read(&victim).unwrap(), before);
    assert!(std::fs::symlink_metadata(&ours).is_ok());
    assert!(std::fs::symlink_metadata(cache.join(".staging-1-2-3")).is_ok());
}

fn flip_last_byte(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;
    std::fs::write(path, bytes).unwrap();
}

// -- Real Microsoft files (Windows, verify only) -----------------------------

/// Verify real downloaded files with Windows' own signature check. Never
/// installs: no App Installer, no package manager, no registry writes.
///
/// ```powershell
/// $env:CODEX_OFFICIAL_MSIX = "D:\pkgs\OpenAI.Codex_26.1215.4371.0_x64__2p2nqsd0c76g0.msix;D:\pkgs\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix"
/// cargo test --test official_install real_package_files_verify_only -- --ignored --nocapture
/// ```
#[cfg(windows)]
#[test]
#[ignore = "needs CODEX_OFFICIAL_MSIX pointing at real Microsoft package files"]
fn real_package_files_verify_only() {
    let list = std::env::var("CODEX_OFFICIAL_MSIX").expect("set CODEX_OFFICIAL_MSIX");
    let registered = codex_windows_cn::package_runtime::detect()
        .ok()
        .flatten()
        .map(|package| package.version);
    println!("Windows 当前注册版本：{registered:?}");
    for path in list.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let path = Path::new(path);
        let expect = Expectation {
            registered: None,
            architectures: pkg::platform_architectures(),
        };
        let verified = pkg::verify_file(path, &expect, &pkg::WindowsTrust)
            .unwrap_or_else(|rejection| panic!("{}: {rejection}", path.display()));
        println!("{}\n{verified:#?}", path.display());
        assert_eq!(verified.publisher, PUBLISHER);
        let offered = registered
            .as_deref()
            .map_or(true, |current| pkg::is_newer(&verified.version, current));
        println!(
            "相对 Windows 当前版本：{}",
            if offered {
                "会作为更新提供"
            } else {
                "不会作为更新提供（不高于已安装版本）"
            }
        );
        // Same file with one byte changed must fail Windows' check.
        let dir = std::env::temp_dir().join(format!("codex-verify-tamper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "msix".into());
        let copy = dir.join(format!("tampered.{extension}"));
        std::fs::copy(path, &copy).unwrap();
        let mut bytes = std::fs::read(&copy).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xFF;
        std::fs::write(&copy, bytes).unwrap();
        let tampered = pkg::verify_file(&copy, &expect, &pkg::WindowsTrust);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(tampered.is_err(), "a modified copy must not verify");
        println!("改动 1 字节的副本被拒绝：{}", tampered.unwrap_err());
    }
}
