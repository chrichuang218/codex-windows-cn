//! Official package files: check an `OpenAI.Codex` MSIX downloaded from
//! Microsoft (or handed over by IT) before Windows installs it, keep the
//! verified file for IT, and hand it to Windows.
//!
//! Trust comes from the file's content and Windows' signature check, never
//! from its name or from an `AppxSignature.p7x` entry merely being present.
//! Nothing here installs silently: App Installer shows Windows' own
//! confirmation, and the administrator path only runs after a UAC prompt for
//! the same Windows account. Success is decided later by the version Windows
//! registers for this user, not by any step in this module.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const PACKAGE_NAME: &str = "OpenAI.Codex";
/// Store-assigned publisher of the official package; hashes to
/// [`PUBLISHER_ID`], the suffix of the registered package family.
pub const PUBLISHER: &str = "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B";
pub const PUBLISHER_ID: &str = "2p2nqsd0c76g0";
/// Folder inside the official assistant root that holds verified packages.
pub const CACHE_DIR: &str = "official-packages";
const RECEIPT_SUFFIX: &str = ".verified.json";
const STAGING_PREFIX: &str = ".staging-";
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

/// Identity read from the manifest inside the package file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageIdentity {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub architecture: String,
    pub bundle: bool,
    /// Main packages declare the ChatGPT or Codex desktop entry point.
    /// Bundles carry it in the inner package and report `true`.
    pub has_desktop_entry: bool,
}

/// Why a file was not accepted. Every variant leaves the file unused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Rejection {
    NotPackage { detail: String },
    Unsigned,
    WrongProduct { name: String },
    WrongPublisher { publisher: String },
    NotMainPackage,
    WrongArchitecture { architecture: String },
    BadVersion { version: String },
    NotNewer { version: String, registered: String },
    Signature { detail: String },
    SignerMismatch { signer: String },
    NotMicrosoftRoot { root: String },
    Io { detail: String },
}

impl Rejection {
    pub fn message(&self) -> String {
        match self {
            Self::NotPackage { detail } => format!("这不是可识别的 MSIX 安装包：{detail}"),
            Self::Unsigned => "安装包没有数字签名，已拒绝使用".into(),
            Self::WrongProduct { name } => {
                format!("安装包是 {name}，不是 ChatGPT 官方应用（{PACKAGE_NAME}），已拒绝使用")
            }
            Self::WrongPublisher { publisher } => {
                format!("安装包的发布者是 {publisher}，不是微软商店中的官方发布者，已拒绝使用")
            }
            Self::NotMainPackage => "安装包不含 ChatGPT 主程序，已拒绝使用".into(),
            Self::WrongArchitecture { architecture } => {
                format!("安装包是 {architecture} 架构，与这台电脑不符，已拒绝使用")
            }
            Self::BadVersion { version } => format!("安装包版本号无效（{version}），已拒绝使用"),
            Self::NotNewer {
                version,
                registered,
            } => format!(
                "安装包版本 {version} 不高于 Windows 中已安装的 {registered}，不会用它替换现有安装"
            ),
            Self::Signature { detail } => format!("签名校验未通过：{detail}"),
            Self::SignerMismatch { signer } => {
                format!("签名证书属于 {signer}，与安装包发布者不一致，已拒绝使用")
            }
            Self::NotMicrosoftRoot { root } => {
                format!("签名证书链不是微软根证书（{root}），已拒绝使用")
            }
            Self::Io { detail } => format!("无法读取安装包：{detail}"),
        }
    }
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Rejection {}

impl From<std::io::Error> for Rejection {
    fn from(cause: std::io::Error) -> Self {
        Self::Io {
            detail: cause.to_string(),
        }
    }
}

/// What Windows reported about the package signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignerInfo {
    pub subject: String,
    pub issuer: String,
    pub root: String,
    /// The chain ends in a Microsoft root (Windows' own Microsoft-root policy).
    pub microsoft_root: bool,
    pub revocation_checked: bool,
}

/// Seam for the Windows signature check, so verification can be exercised
/// with synthetic packages.
pub trait SignatureCheck {
    fn check(&self, file: &File, path: &Path) -> Result<SignerInfo, String>;
}

/// What the file has to match on this computer.
#[derive(Debug, Clone, Copy)]
pub struct Expectation<'a> {
    /// Version Windows has registered for this user, if any.
    pub registered: Option<&'a str>,
    /// Allowed package architectures, most preferred first.
    pub architectures: &'a [&'a str],
}

/// A file that passed every check. Stored next to the file as its receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedPackage {
    #[serde(default)]
    pub path: PathBuf,
    pub version: String,
    pub architecture: String,
    pub publisher: String,
    pub signer: String,
    pub signer_root: String,
    pub sha256: String,
    pub size: u64,
    pub revocation_checked: bool,
    pub bundle: bool,
}

/// Strict four-part MSIX version.
pub fn version_key(version: &str) -> Option<[u16; 4]> {
    let mut parts = version.trim().split('.');
    let mut key = [0u16; 4];
    for slot in &mut key {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    parts.next().is_none().then_some(key)
}

/// `candidate` is strictly newer than `baseline`. Malformed input never is.
pub fn is_newer(candidate: &str, baseline: &str) -> bool {
    match (version_key(candidate), version_key(baseline)) {
        (Some(candidate), Some(baseline)) => candidate > baseline,
        _ => false,
    }
}

/// Windows' publisher ID: the first 8 bytes of SHA-256 over the UTF-16LE
/// publisher, in 13 Crockford base32 characters.
pub fn publisher_id(publisher: &str) -> String {
    const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let utf16: Vec<u8> = publisher
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let digest = Sha256::digest(&utf16);
    let mut value = u64::from_be_bytes(digest[..8].try_into().expect("8 bytes"));
    let mut out = [0u8; 13];
    // 64 bits padded to 65: the last character carries the low 4 bits.
    out[12] = ALPHABET[((value & 0xF) << 1) as usize];
    value >>= 4;
    for slot in out[..12].iter_mut().rev() {
        *slot = ALPHABET[(value & 0x1F) as usize];
        value >>= 5;
    }
    String::from_utf8(out.to_vec()).expect("ascii")
}

/// Read the package identity from the manifest inside the archive.
pub fn read_identity<R: Read + Seek>(
    reader: R,
    architectures: &[&str],
) -> Result<PackageIdentity, Rejection> {
    let mut archive = zip::ZipArchive::new(reader).map_err(|cause| Rejection::NotPackage {
        detail: archive_problem(&cause),
    })?;
    if archive.index_for_name("AppxSignature.p7x").is_none() {
        return Err(Rejection::Unsigned);
    }
    if let Some(xml) = read_entry(&mut archive, "AppxMetadata/AppxBundleManifest.xml")? {
        return parse_bundle_manifest(&xml, architectures);
    }
    let xml =
        read_entry(&mut archive, "AppxManifest.xml")?.ok_or_else(|| Rejection::NotPackage {
            detail: "缺少 AppxManifest.xml".into(),
        })?;
    if archive.index_for_name("AppxBlockMap.xml").is_none() {
        return Err(Rejection::NotPackage {
            detail: "缺少 AppxBlockMap.xml".into(),
        });
    }
    parse_package_manifest(&xml)
}

fn read_entry<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Option<String>, Rejection> {
    if archive.index_for_name(name).is_none() {
        return Ok(None);
    }
    let entry = archive.by_name(name).map_err(|_| unreadable_entry(name))?;
    let mut xml = String::new();
    entry
        .take(MAX_MANIFEST_BYTES)
        .read_to_string(&mut xml)
        .map_err(|_| unreadable_entry(name))?;
    Ok(Some(xml))
}

// The zip and XML libraries word their errors in English; the user is told
// what it means for the file instead.

fn archive_problem(cause: &zip::result::ZipError) -> String {
    use zip::result::ZipError;
    match cause {
        ZipError::Io(error) => format!("文件读取失败：{error}"),
        ZipError::UnsupportedArchive(_)
        | ZipError::CompressionMethodNotSupported(_)
        | ZipError::InvalidPassword => "文件使用了无法识别的压缩方式".into(),
        _ => "文件不完整或已损坏，也可能根本不是安装包".into(),
    }
}

fn unreadable_entry(name: &str) -> Rejection {
    Rejection::NotPackage {
        detail: format!("{name} 无法读取，文件可能已损坏"),
    }
}

type Attributes = Vec<(String, String)>;

fn attributes(element: &quick_xml::events::BytesStart) -> Result<Attributes, Rejection> {
    let mut out = Vec::new();
    for attr in element.attributes() {
        let attr = attr.map_err(xml_error)?;
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(xml_error)?;
        let key = String::from_utf8_lossy(attr.key.local_name().as_ref()).into_owned();
        out.push((key, value.into_owned()));
    }
    Ok(out)
}

fn attr<'a>(attrs: &'a Attributes, key: &str) -> &'a str {
    attrs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
        .unwrap_or("")
}

fn xml_error<E>(_: E) -> Rejection {
    Rejection::NotPackage {
        detail: "安装包清单格式无效".into(),
    }
}

fn parse_package_manifest(xml: &str) -> Result<PackageIdentity, Rejection> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut identity: Option<Attributes> = None;
    let mut has_desktop_entry = false;
    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                b"Identity" if identity.is_none() => identity = Some(attributes(&e)?),
                // Same rule as the launcher: Skydive and entries with
                // arguments reuse ChatGPT.exe but are not the main app.
                b"Application" => {
                    let attrs = attributes(&e)?;
                    let exe = attr(&attrs, "Executable")
                        .replace('\\', "/")
                        .to_ascii_lowercase();
                    let main =
                        attr(&attrs, "Id") != "Skydive" && attr(&attrs, "Parameters").is_empty();
                    has_desktop_entry |=
                        main && (exe == "app/chatgpt.exe" || exe == "app/codex.exe");
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let identity = identity.ok_or_else(|| Rejection::NotPackage {
        detail: "清单中没有 Identity".into(),
    })?;
    Ok(PackageIdentity {
        name: attr(&identity, "Name").to_string(),
        publisher: attr(&identity, "Publisher").to_string(),
        version: attr(&identity, "Version").to_string(),
        architecture: match attr(&identity, "ProcessorArchitecture") {
            "" => "neutral".to_string(),
            arch => arch.to_ascii_lowercase(),
        },
        bundle: false,
        has_desktop_entry,
    })
}

// A bundle's own version is not what Windows registers: the installed main
// package carries the version of the inner application package it chose.
fn parse_bundle_manifest(xml: &str, architectures: &[&str]) -> Result<PackageIdentity, Rejection> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut identity: Option<Attributes> = None;
    let mut applications: Vec<(String, String)> = Vec::new();
    loop {
        match reader.read_event().map_err(xml_error)? {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                b"Identity" if identity.is_none() => identity = Some(attributes(&e)?),
                b"Package" => {
                    let attrs = attributes(&e)?;
                    let kind = attr(&attrs, "Type");
                    if kind.is_empty() || kind.eq_ignore_ascii_case("application") {
                        let arch = match attr(&attrs, "Architecture") {
                            "" => "neutral".to_string(),
                            arch => arch.to_ascii_lowercase(),
                        };
                        applications.push((arch, attr(&attrs, "Version").to_string()));
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let identity = identity.ok_or_else(|| Rejection::NotPackage {
        detail: "捆绑包清单中没有 Identity".into(),
    })?;
    let chosen = architectures
        .iter()
        .find_map(|wanted| applications.iter().find(|(arch, _)| arch == wanted));
    let (architecture, version) = match chosen {
        Some(found) => found.clone(),
        None => {
            let offered: Vec<_> = applications.iter().map(|(arch, _)| arch.as_str()).collect();
            return Err(Rejection::WrongArchitecture {
                architecture: if offered.is_empty() {
                    "未知".into()
                } else {
                    offered.join("/")
                },
            });
        }
    };
    Ok(PackageIdentity {
        name: attr(&identity, "Name").to_string(),
        publisher: attr(&identity, "Publisher").to_string(),
        version,
        architecture,
        bundle: true,
        has_desktop_entry: true,
    })
}

/// Product, publisher, entry point, architecture and version checks.
pub fn check_identity(identity: &PackageIdentity, expect: &Expectation) -> Result<(), Rejection> {
    if identity.name != PACKAGE_NAME {
        return Err(Rejection::WrongProduct {
            name: identity.name.clone(),
        });
    }
    if identity.publisher != PUBLISHER || publisher_id(&identity.publisher) != PUBLISHER_ID {
        return Err(Rejection::WrongPublisher {
            publisher: identity.publisher.clone(),
        });
    }
    if !identity.has_desktop_entry {
        return Err(Rejection::NotMainPackage);
    }
    if !expect
        .architectures
        .iter()
        .any(|arch| arch.eq_ignore_ascii_case(&identity.architecture))
    {
        return Err(Rejection::WrongArchitecture {
            architecture: identity.architecture.clone(),
        });
    }
    if version_key(&identity.version).is_none() {
        return Err(Rejection::BadVersion {
            version: identity.version.clone(),
        });
    }
    if let Some(registered) = expect.registered {
        if !is_newer(&identity.version, registered) {
            return Err(Rejection::NotNewer {
                version: identity.version.clone(),
                registered: registered.to_string(),
            });
        }
    }
    Ok(())
}

/// The signing certificate must be the publisher's own and chain to a
/// Microsoft root; a valid signature by anyone else is not enough.
pub fn check_signer(signer: &SignerInfo) -> Result<(), Rejection> {
    if signer.subject.trim() != PUBLISHER {
        return Err(Rejection::SignerMismatch {
            signer: signer.subject.clone(),
        });
    }
    if !signer.microsoft_root {
        return Err(Rejection::NotMicrosoftRoot {
            root: signer.root.clone(),
        });
    }
    Ok(())
}

/// Opt-in stage timing on stderr for verify-only runs on Windows, enabled by
/// the `CODEX_VERIFY_TRACE` environment variable; silent otherwise. Only
/// reports how long each step took, never changes what is checked.
pub fn trace_enabled() -> bool {
    std::env::var_os("CODEX_VERIFY_TRACE").is_some()
}

pub(crate) fn traced<T>(stage: &str, run: impl FnOnce() -> T) -> T {
    if !trace_enabled() {
        return run();
    }
    let started = std::time::Instant::now();
    eprintln!("[verify-trace] {stage}：开始");
    let out = run();
    eprintln!(
        "[verify-trace] {stage}：结束，用时 {:.1}s",
        started.elapsed().as_secs_f64()
    );
    out
}

/// Verify an already opened file. Callers that hand the file to Windows keep
/// the handle (opened with [`open_locked`]) so it cannot change in between.
pub fn verify_open(
    file: &File,
    path: &Path,
    expect: &Expectation,
    signature: &dyn SignatureCheck,
) -> Result<VerifiedPackage, Rejection> {
    let size = file.metadata()?.len();
    if size == 0 {
        return Err(Rejection::NotPackage {
            detail: "文件为空".into(),
        });
    }
    let mut reader = file;
    reader.seek(SeekFrom::Start(0))?;
    let identity = traced("读取清单", || {
        read_identity(reader, expect.architectures)
    })?;
    check_identity(&identity, expect)?;
    let signer = traced("签名校验", || signature.check(file, path))
        .map_err(|detail| Rejection::Signature { detail })?;
    check_signer(&signer)?;
    let sha256 = traced("计算 SHA-256", || sha256_of(file))?;
    Ok(VerifiedPackage {
        path: path.to_path_buf(),
        version: identity.version,
        architecture: identity.architecture,
        publisher: identity.publisher,
        signer: signer.subject,
        signer_root: signer.root,
        sha256,
        size,
        revocation_checked: signer.revocation_checked,
        bundle: identity.bundle,
    })
}

pub fn verify_file(
    path: &Path,
    expect: &Expectation,
    signature: &dyn SignatureCheck,
) -> Result<VerifiedPackage, Rejection> {
    let file = open_locked(path)?;
    verify_open(&file, path, expect, signature)
}

/// Open for reading while refusing writers, renames and deletes, so the bytes
/// checked are the bytes Windows gets.
pub fn open_locked(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

/// Open a file that is about to be deleted. Refused while any program has it
/// open for reading or writing, and nobody else can start reading it until
/// the returned handle is closed. Windows applies this to the file, not to
/// one of its names, while deleting one of several hard links can succeed
/// although the file is being read through another one.
fn claim_for_removal(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_DELETE: u32 = 0x4;
        options.share_mode(FILE_SHARE_DELETE);
    }
    options.open(path)
}

pub fn sha256_of(file: &File) -> std::io::Result<String> {
    let mut reader = file;
    reader.seek(SeekFrom::Start(0))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

// -- Verified package folder ------------------------------------------------

pub fn cache_dir(root: &Path) -> PathBuf {
    root.join(CACHE_DIR)
}

/// The name follows the Store moniker; it is derived from the verified
/// identity, never read back from a file name.
pub fn canonical_name(version: &str, architecture: &str, bundle: bool) -> String {
    let extension = if bundle { "msixbundle" } else { "msix" };
    format!("{PACKAGE_NAME}_{version}_{architecture}__{PUBLISHER_ID}.{extension}")
}

fn receipt_path(package: &Path) -> PathBuf {
    let mut name = package.file_name().unwrap_or_default().to_os_string();
    name.push(RECEIPT_SUFFIX);
    package.with_file_name(name)
}

// Ownership: the folder is visible to the user ("打开文件位置") and IT may
// put files there, so a name alone never makes a file the assistant's. A
// package is the assistant's only while a receipt it wrote (owner marker,
// naming exactly the file next to it) sits beside it, and it is deleted only
// while its bytes still match the SHA-256 in that receipt. Links and other
// reparse points are never followed or removed, and nothing is overwritten.

const RECEIPT_OWNER: &str = "codex-windows-cn";
const MAX_RECEIPT_BYTES: u64 = 64 * 1024;
/// Written into every staging folder when it is created.
const STAGING_MARKER: &str = ".codex-windows-cn-staging";
/// The canonical name, then "<name> (2)" … when someone else's file
/// already uses it.
const NAME_SLOTS: u32 = 9;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    owner: String,
    file: String,
    #[serde(flatten)]
    package: VerifiedPackage,
}

/// Metadata of `path` itself, or `None` for links, junctions and other
/// reparse points.
fn plain_metadata(path: &Path) -> Option<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    Some(meta)
}

fn is_plain_dir(path: &Path) -> bool {
    plain_metadata(path).is_some_and(|meta| meta.is_dir())
}

fn plain_file_len(path: &Path) -> Option<u64> {
    plain_metadata(path)
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
}

fn package_file_name(version: &str, architecture: &str, bundle: bool, slot: u32) -> String {
    let canonical = canonical_name(version, architecture, bundle);
    if slot <= 1 {
        return canonical;
    }
    let (stem, extension) = canonical
        .rsplit_once('.')
        .unwrap_or((canonical.as_str(), ""));
    format!("{stem} ({slot}).{extension}")
}

/// The folder the assistant keeps packages in, unless it is missing or has
/// been replaced by a link or junction (then nothing is read or changed).
fn plain_cache_dir(root: &Path) -> Option<PathBuf> {
    let cache = cache_dir(root);
    is_plain_dir(&cache).then_some(cache)
}

/// A package the assistant placed, as its receipt describes it. `package.path`
/// is rebuilt from the folder and the validated name, never read from JSON.
struct Owned {
    receipt: PathBuf,
    package: VerifiedPackage,
}

fn read_receipt(cache: &Path, name: &str) -> Option<Owned> {
    let file = name.strip_suffix(RECEIPT_SUFFIX)?;
    let receipt_path = cache.join(name);
    if plain_file_len(&receipt_path)? > MAX_RECEIPT_BYTES {
        return None;
    }
    let receipt: Receipt = serde_json::from_slice(&std::fs::read(&receipt_path).ok()?).ok()?;
    let package = receipt.package;
    version_key(&package.version)?;
    let named = (1..=NAME_SLOTS).any(|slot| {
        package_file_name(
            &package.version,
            &package.architecture,
            package.bundle,
            slot,
        ) == file
    });
    if receipt.owner != RECEIPT_OWNER || receipt.file != file || !named {
        return None;
    }
    Some(Owned {
        receipt: receipt_path,
        package: VerifiedPackage {
            path: cache.join(file),
            ..package
        },
    })
}

fn owned_packages(cache: &Path) -> Vec<Owned> {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| read_receipt(cache, entry.file_name().to_str()?))
        .collect()
}

/// Delete one package the assistant placed, then its receipt. A file whose
/// bytes changed since is no longer treated as the assistant's: it stays and
/// only the receipt goes, so it is never offered again. A file some program
/// still has open, or that cannot be read or deleted right now, stays whole
/// with its receipt for a later attempt.
fn remove_owned(owned: &Owned, removed: &mut Vec<PathBuf>) {
    let package = &owned.package;
    if plain_file_len(&package.path) == Some(package.size) {
        // Held until the name is gone, so the bytes compared are the bytes
        // deleted.
        let Ok(file) = claim_for_removal(&package.path) else {
            return;
        };
        let Ok(actual) = sha256_of(&file) else {
            return;
        };
        if actual.eq_ignore_ascii_case(&package.sha256) {
            if std::fs::remove_file(&package.path).is_err() {
                return;
            }
            removed.push(package.path.clone());
        }
    }
    if std::fs::remove_file(&owned.receipt).is_ok() {
        removed.push(owned.receipt.clone());
    }
}

/// A new, empty folder for one download or copy, marked as the assistant's.
pub fn new_staging_dir(root: &Path) -> std::io::Result<PathBuf> {
    let cache = cache_dir(root);
    std::fs::create_dir_all(&cache)?;
    if !is_plain_dir(&cache) {
        return Err(std::io::Error::other(format!(
            "{} 是链接或重定向文件夹，助手不会在其中写入",
            cache.display()
        )));
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..16u32 {
        let dir = cache.join(format!(
            "{STAGING_PREFIX}{}-{nanos}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                if let Err(cause) = write_new(&dir.join(STAGING_MARKER), b"") {
                    let _ = std::fs::remove_dir(&dir);
                    return Err(cause);
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "无法创建临时下载文件夹",
    ))
}

/// Staging folders a job in this process is still filling. A cleanup can run
/// at the same time, after Windows reported a version installed from
/// somewhere else, and must not take the folder away from the job.
static STAGING_IN_USE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn staging_in_use() -> MutexGuard<'static, Vec<PathBuf>> {
    STAGING_IN_USE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The staging folder of one running job. Cleanups leave it alone; it is
/// removed when the job ends without having saved a package from it.
pub struct Staging(PathBuf);

impl Staging {
    pub fn new(root: &Path) -> std::io::Result<Self> {
        // Held while the folder is created, so that a cleanup which can see
        // the folder also finds it listed.
        let mut in_use = staging_in_use();
        let dir = new_staging_dir(root)?;
        in_use.push(dir.clone());
        Ok(Self(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Leave the folder for a later cleanup instead of removing it now.
    pub fn leave(mut self) -> PathBuf {
        let dir = std::mem::take(&mut self.0);
        std::mem::forget(self);
        staging_in_use().retain(|used| *used != dir);
        dir
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        remove_staging_dir(&self.0);
        staging_in_use().retain(|used| *used != self.0);
    }
}

/// `.staging-<pid>-<time>-<attempt>`, exactly as `new_staging_dir` names it.
fn is_staging_name(name: &str) -> bool {
    name.strip_prefix(STAGING_PREFIX).is_some_and(|rest| {
        let parts: Vec<&str> = rest.split('-').collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Empty and remove a staging folder the assistant made: a plain folder with
/// its marker. Only plain files directly inside are deleted; links and
/// subfolders are left, and then the folder (with its marker) stays too.
pub fn remove_staging_dir(dir: &Path) -> bool {
    let marker = dir.join(STAGING_MARKER);
    if !is_plain_dir(dir) || plain_file_len(&marker).is_none() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut left = false;
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        if path == marker {
            continue;
        }
        if plain_file_len(&path).is_none() || std::fs::remove_file(&path).is_err() {
            left = true;
        }
    }
    !left && std::fs::remove_file(&marker).is_ok() && std::fs::remove_dir(dir).is_ok()
}

/// Remove a folder no job uses any more, unless some program has a file in
/// it open. The folder may hold the first name of a saved package, and a
/// package that is being read keeps both of its names.
fn remove_idle_staging_dir(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let being_read = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .any(|path| plain_file_len(&path).is_some() && claim_for_removal(&path).is_err());
    !being_read && remove_staging_dir(dir)
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()
}

/// Give `src` the name `dest` in one step that the file system refuses when
/// anything already exists at `dest`. Never a check followed by a move that
/// may overwrite.
///
/// A hard link, so `src` stays as a second name of the same bytes until a
/// later [`prune`]. Renaming or deleting `src` opens it for deletion, and on
/// Windows that has held a freshly downloaded package for 3.5 to 5 minutes,
/// while a link to it was complete long before (measurements in ADR 0005).
fn place_new(src: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(src, dest) {
        // A volume without hard links: slower at worst, never overwriting.
        #[cfg(windows)]
        Err(cause) if cause.kind() != std::io::ErrorKind::AlreadyExists => traced(
            &format!("无法建立硬链接（{cause}），改用同卷改名"),
            || rename_new(src, dest),
        ),
        placed => placed,
    }
}

/// A rename without `MOVEFILE_REPLACE_EXISTING` (fails with
/// `ERROR_ALREADY_EXISTS`) and without `MOVEFILE_COPY_ALLOWED` (never turns
/// into a copy; the staging folder sits inside the destination folder, so
/// this is a same-volume rename).
#[cfg(windows)]
fn rename_new(src: &Path, dest: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};

    let wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let (from, to) = (wide(src), wide(dest));
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| {
        // HRESULT_FROM_WIN32 back to the Win32 code, so that
        // ERROR_ALREADY_EXISTS maps to `ErrorKind::AlreadyExists`.
        let code = e.code().0 as u32;
        let os = if code & 0xFFFF_0000 == 0x8007_0000 {
            code & 0xFFFF
        } else {
            code
        };
        std::io::Error::from_raw_os_error(os as i32)
    })
}

/// Place a verified file from its staging folder in the folder and write its
/// receipt. An earlier copy of the same build the assistant placed is
/// replaced; a file of the same name it did not place stays untouched and the
/// next free name is used instead. `staged` usually still exists afterwards
/// (see [`place_new`]) and is not to be deleted while the user waits.
pub fn commit(
    root: &Path,
    staged: &Path,
    verified: &VerifiedPackage,
) -> std::io::Result<VerifiedPackage> {
    let Some(cache) = plain_cache_dir(root) else {
        return Err(std::io::Error::other(
            "安装包文件夹不存在或是链接，助手不会在其中写入",
        ));
    };
    let mut removed = Vec::new();
    for owned in owned_packages(&cache) {
        let old = &owned.package;
        if old.version == verified.version
            && old.architecture == verified.architecture
            && old.bundle == verified.bundle
        {
            traced("删除助手此前放置的同版本副本", || {
                remove_owned(&owned, &mut removed)
            });
        }
    }
    for slot in 1..=NAME_SLOTS {
        let name = package_file_name(
            &verified.version,
            &verified.architecture,
            verified.bundle,
            slot,
        );
        let dest = cache.join(&name);
        let receipt = receipt_path(&dest);
        if std::fs::symlink_metadata(&dest).is_ok() || std::fs::symlink_metadata(&receipt).is_ok() {
            continue;
        }
        match traced(
            &format!("成品放置 {name}（硬链接，不覆盖）"),
            || place_new(staged, &dest),
        ) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        let stored = VerifiedPackage {
            path: dest.clone(),
            ..verified.clone()
        };
        let raw = serde_json::to_vec_pretty(&Receipt {
            owner: RECEIPT_OWNER.into(),
            file: name,
            package: stored.clone(),
        })
        .map_err(std::io::Error::other)?;
        if let Err(cause) = traced("写入校验记录", || write_new(&receipt, &raw)) {
            // Without its receipt the file would look like someone else's.
            let _ = std::fs::remove_file(&dest);
            return Err(cause);
        }
        return Ok(stored);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "安装包文件夹中同名文件过多，请移走不需要的文件后重试",
    ))
}

/// The newest package the assistant placed that is above `registered`. The
/// file is only located here; callers verify it again before using it.
pub fn find_ready(root: &Path, registered: Option<&str>) -> Option<VerifiedPackage> {
    let cache = plain_cache_dir(root)?;
    owned_packages(&cache)
        .into_iter()
        .map(|owned| owned.package)
        .filter(|package| plain_file_len(&package.path) == Some(package.size))
        .filter(|package| registered.map_or(true, |current| is_newer(&package.version, current)))
        .max_by_key(|package| version_key(&package.version))
}

/// A name the assistant gives a package it placed: the canonical name for a
/// version and architecture, or one of its `… (n)` variants.
pub fn is_package_file_name(name: &str) -> bool {
    let (stem, bundle) = match name.strip_suffix(".msixbundle") {
        Some(stem) => (stem, true),
        None => match name.strip_suffix(".msix") {
            Some(stem) => (stem, false),
            None => return false,
        },
    };
    let base = stem
        .rsplit_once(" (")
        .filter(|(_, slot)| slot.ends_with(')'))
        .map_or(stem, |(base, _)| base);
    let Some(identity) = base
        .strip_prefix(PACKAGE_NAME)
        .and_then(|rest| rest.strip_prefix('_'))
        .and_then(|rest| rest.strip_suffix(PUBLISHER_ID))
        .and_then(|rest| rest.strip_suffix("__"))
    else {
        return false;
    };
    let Some((version, architecture)) = identity.split_once('_') else {
        return false;
    };
    version_key(version).is_some()
        && !architecture.is_empty()
        && architecture.bytes().all(|b| b.is_ascii_alphanumeric())
        && (1..=NAME_SLOTS)
            .any(|slot| package_file_name(version, architecture, bundle, slot) == name)
}

/// The elevated helper reads the file named in a request it cannot trust.
/// It only accepts a package the assistant placed: a plain file with one of
/// its package names, directly inside a plain `official-packages` folder of
/// a plain assistant folder. Links and junctions are refused, so the request
/// cannot make it read some other file with administrator rights.
pub fn check_deploy_source(path: &Path) -> Result<(), String> {
    let refused = || "安装请求中的文件不是助手保存的安装包，已停止".to_string();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(refused)?;
    let cache = path.parent().ok_or_else(refused)?;
    let in_cache = cache
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(CACHE_DIR));
    let root_plain = cache.parent().is_some_and(is_plain_dir);
    if !is_package_file_name(name)
        || !in_cache
        || !is_plain_dir(cache)
        || !root_plain
        || plain_file_len(path).is_none()
    {
        return Err(refused());
    }
    Ok(())
}

/// Folders named like the assistant's staging folders that no running job
/// uses. Listed before anything is deleted: a deletion can take minutes, and
/// a job started meanwhile is not affected.
fn idle_staging_dirs(cache: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_str().is_some_and(is_staging_name))
        .map(|entry| entry.path())
        .collect();
    let in_use = staging_in_use();
    dirs.retain(|dir| !in_use.contains(dir));
    dirs
}

/// What a finished save leaves in the folder.
pub struct Saved<'a> {
    pub package: &'a Path,
    /// The staging folder still holding the package's first name.
    pub staging: Option<&'a Path>,
}

/// Remove the packages and staging folders this assistant created, except
/// `keep` and the folder of a running job. Anything else in the folder is
/// left alone.
pub fn prune(root: &Path, keep: Option<Saved>) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Some(cache) = plain_cache_dir(root) else {
        return removed;
    };
    let package = keep.as_ref().map(|saved| saved.package);
    let staging = keep.as_ref().and_then(|saved| saved.staging);
    let idle = idle_staging_dirs(&cache);
    for owned in owned_packages(&cache) {
        if Some(owned.package.path.as_path()) != package {
            remove_owned(&owned, &mut removed);
        }
    }
    for dir in idle {
        if Some(dir.as_path()) != staging && remove_idle_staging_dir(&dir) {
            removed.push(dir);
        }
    }
    let _ = std::fs::remove_dir(&cache);
    removed
}

/// Remove the assistant's packages Windows already has (not newer than
/// `registered`), after the user's install took effect. While a newer one
/// stays, the staging folders stay too: one of them may hold its first name,
/// and a deletion Windows holds up there would get in the way of installing
/// it ([`open_locked`] shares the file with readers only).
pub fn prune_installed(root: &Path, registered: &str) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Some(cache) = plain_cache_dir(root) else {
        return removed;
    };
    // Listed first: a job that ended before this has its receipt in place, so
    // its package counts as newer below; one that ends later is not listed.
    let idle = idle_staging_dirs(&cache);
    let (newer, installed): (Vec<_>, Vec<_>) = owned_packages(&cache)
        .into_iter()
        .partition(|owned| is_newer(&owned.package.version, registered));
    for owned in &installed {
        remove_owned(owned, &mut removed);
    }
    if newer.is_empty() {
        for dir in idle {
            if remove_idle_staging_dir(&dir) {
                removed.push(dir);
            }
        }
    }
    let _ = std::fs::remove_dir(&cache);
    removed
}

/// Copy a package the user picked (for example from IT) into a staging
/// folder. The original is only read.
pub fn copy_into(
    src: &Path,
    dir: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> anyhow::Result<()>,
) -> anyhow::Result<PathBuf> {
    use anyhow::Context;
    let extension = src
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| e == "msix" || e == "msixbundle")
        .context("请选择 .msix 或 .msixbundle 安装包")?;
    let mut input = File::open(src).with_context(|| format!("无法打开 {}", src.display()))?;
    let total = input.metadata().ok().map(|m| m.len());
    let dest = dir.join(format!("local-package.{extension}"));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)
        .with_context(|| format!("无法写入 {}", dest.display()))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut output, &buf[..n])?;
        done += n as u64;
        progress(done, total)?;
    }
    output.sync_all()?;
    Ok(dest)
}

// -- Windows installers -----------------------------------------------------

/// How the user asked Windows to install the verified file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallMethod {
    /// Windows App Installer opens the file and asks the user to confirm.
    AppInstaller,
    /// UAC prompt, then Windows' package manager for the same account.
    Elevated,
}

/// Why Windows did not install the package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallBlock {
    Cancelled,
    InUse,
    Policy,
    NeedsAdmin,
    Downgrade,
    DiskFull,
    /// App Installer is missing or disabled on this computer.
    Unavailable,
    Other,
}

const fn hresult_from_win32(code: u32) -> u32 {
    0x8007_0000 | code
}

const CANCELLED: u32 = hresult_from_win32(1223); // ERROR_CANCELLED
const PACKAGES_IN_USE: u32 = hresult_from_win32(15618);
const INSTALL_POLICY_FAILURE: u32 = hresult_from_win32(15615);
const DEPLOYMENT_BLOCKED_BY_POLICY: u32 = hresult_from_win32(15617);
const DEPLOYMENT_BLOCKED_BY_PROFILE_POLICY: u32 = hresult_from_win32(15651);
const APPINSTALLER_ACTIVATION_BLOCKED: u32 = hresult_from_win32(15646);
const ACCESS_DISABLED_BY_POLICY: u32 = hresult_from_win32(1260);
const ACCESS_DENIED: u32 = hresult_from_win32(5);
const INSTALL_PACKAGE_DOWNGRADE: u32 = hresult_from_win32(15622);
const INSTALL_OUT_OF_DISK_SPACE: u32 = hresult_from_win32(15604);
const DISK_FULL: u32 = hresult_from_win32(112);
/// The shell has no handler registered for the file type.
const NO_ASSOCIATION: u32 = hresult_from_win32(1155);
/// E_APPLICATION_NOT_REGISTERED, from app activation.
const APPLICATION_NOT_REGISTERED: u32 = 0x8027_0254;

/// Classify HRESULTs from App Installer activation and package deployment.
pub fn classify_install_error(code: u32) -> InstallBlock {
    match code {
        CANCELLED => InstallBlock::Cancelled,
        PACKAGES_IN_USE => InstallBlock::InUse,
        INSTALL_POLICY_FAILURE
        | DEPLOYMENT_BLOCKED_BY_POLICY
        | DEPLOYMENT_BLOCKED_BY_PROFILE_POLICY
        | APPINSTALLER_ACTIVATION_BLOCKED
        | ACCESS_DISABLED_BY_POLICY => InstallBlock::Policy,
        ACCESS_DENIED => InstallBlock::NeedsAdmin,
        INSTALL_PACKAGE_DOWNGRADE => InstallBlock::Downgrade,
        INSTALL_OUT_OF_DISK_SPACE | DISK_FULL => InstallBlock::DiskFull,
        NO_ASSOCIATION | APPLICATION_NOT_REGISTERED => InstallBlock::Unavailable,
        _ => InstallBlock::Other,
    }
}

pub fn install_block_message(block: InstallBlock, code: u32) -> String {
    match block {
        InstallBlock::Cancelled => "已取消，Windows 没有安装".into(),
        InstallBlock::InUse => format!(
            "Windows 提示旧版仍有程序在运行（0x{code:08X}），没有安装。已校验的安装包仍保留"
        ),
        InstallBlock::Policy => format!(
            "Windows 策略阻止了安装（0x{code:08X}）。已校验的安装包仍保留，可交给 IT 安装"
        ),
        InstallBlock::NeedsAdmin => {
            "安装需要管理员权限。已校验的安装包仍保留，可交给 IT 安装".into()
        }
        InstallBlock::Downgrade => "Windows 中已有更高版本，没有安装这个较低版本".into(),
        InstallBlock::DiskFull => "磁盘空间不足，Windows 没有安装".into(),
        InstallBlock::Unavailable if code != 0 => format!(
            "Windows 无法用应用安装程序（App Installer）打开安装包（0x{code:08X}）。已校验的安装包仍保留，可改用其他安装方式或交给 IT 安装"
        ),
        InstallBlock::Unavailable => {
            "这台电脑没有可用的 Windows 应用安装程序（App Installer）。已校验的安装包仍保留，可交给 IT 安装".into()
        }
        InstallBlock::Other => format!("Windows 没有完成安装（0x{code:08X}）"),
    }
}

/// Shell verb for opening a package file with App Installer's registration:
/// the registration's default verb when it is `open` or `Install`, else
/// `open`, else `Install`, in the registry's spelling. Other verbs App
/// Installer may register are never used.
pub fn app_installer_verb(default: Option<&str>, verbs: &[String]) -> Option<String> {
    let registered = |name: &str| {
        verbs
            .iter()
            .find(|verb| verb.eq_ignore_ascii_case(name))
            .cloned()
    };
    default
        .filter(|verb| verb.eq_ignore_ascii_case("open") || verb.eq_ignore_ascii_case("install"))
        .and_then(registered)
        .or_else(|| registered("open"))
        .or_else(|| registered("install"))
}

/// The manifest declares an application with this `Id` (used to confirm the
/// App Installer entry before opening files with it).
pub fn declares_application(xml: &str, id: &str) -> bool {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == b"Application" => {
                let found = e.attributes().flatten().any(|attr| {
                    attr.key.local_name().as_ref() == b"Id" && attr.value.as_ref() == id.as_bytes()
                });
                if found {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// `file:///` URI for Windows' package manager.
pub fn file_uri(path: &Path) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
    const PATH: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'%')
        .add(b'<')
        .add(b'>')
        .add(b'?')
        .add(b'`')
        .add(b'{')
        .add(b'}');
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw).replace('\\', "/");
    format!("file:///{}", utf8_percent_encode(&raw, PATH))
}

#[cfg(windows)]
pub use self::windows_impl::*;

#[cfg(windows)]
mod windows_impl;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publisher_constant_matches_the_registered_family() {
        assert_eq!(publisher_id(PUBLISHER), PUBLISHER_ID);
        assert_eq!(
            publisher_id(
                "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"
            ),
            "8wekyb3d8bbwe"
        );
    }

    #[test]
    fn versions_are_strict_four_part_numbers() {
        assert_eq!(version_key("26.1215.5372.0"), Some([26, 1215, 5372, 0]));
        for bad in [
            "26.1215.5372",
            "26.1215.5372.0.1",
            "26.1215.x.0",
            "",
            "26..1.0",
            "70000.1.1.1",
            "+1.1.1.1",
        ] {
            assert_eq!(version_key(bad), None, "{bad}");
        }
        assert!(is_newer("26.1215.5372.0", "26.1215.4371.0"));
        assert!(!is_newer("26.1215.4371.0", "26.1215.4371.0"));
        assert!(!is_newer("26.1215.4371.0", "26.1215.5372.0"));
        assert!(!is_newer("garbage", "26.1215.4371.0"));
    }

    #[test]
    fn package_file_names_are_recognized_exactly() {
        for ok in [
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix",
            "OpenAI.Codex_26.1215.5372.0_arm64__2p2nqsd0c76g0.msixbundle",
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0 (2).msix",
            "OpenAI.Codex_26.1215.5372.0_neutral__2p2nqsd0c76g0 (9).msixbundle",
        ] {
            assert!(is_package_file_name(ok), "{ok}");
        }
        for bad in [
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix.verified.json",
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0 (10).msix",
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0 (1).msix",
            "OpenAI.Codex_26.1215.5372_x64__2p2nqsd0c76g0.msix",
            "OpenAI.Codex_26.1215.5372.0_x64__8wekyb3d8bbwe.msix",
            "Other.App_26.1215.5372.0_x64__2p2nqsd0c76g0.msix",
            "OpenAI.Codex_26.1215.5372.0_x-64__2p2nqsd0c76g0.msix",
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.MSIX",
            "SAM",
            "",
        ] {
            assert!(!is_package_file_name(bad), "{bad}");
        }
    }

    #[test]
    fn deploy_requests_only_read_packages_the_assistant_placed() {
        let root = std::env::temp_dir().join(format!(
            "codex-windows-cn-deploy-source-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cache = cache_dir(&root);
        std::fs::create_dir_all(&cache).unwrap();
        let name = "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix";
        std::fs::write(cache.join(name), b"package").unwrap();
        std::fs::write(root.join(name), b"package").unwrap();
        std::fs::write(cache.join("notes.msix"), b"other").unwrap();

        assert_eq!(check_deploy_source(&cache.join(name)), Ok(()));
        for refused in [
            root.join(name),
            cache.join("notes.msix"),
            cache.join("OpenAI.Codex_26.1215.6000.0_x64__2p2nqsd0c76g0.msix"),
            cache.join(name).join("x"),
            PathBuf::new(),
        ] {
            assert!(
                check_deploy_source(&refused).is_err(),
                "{}",
                refused.display()
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn file_uri_escapes_spaces_and_non_ascii() {
        assert_eq!(
            file_uri(Path::new(r"C:\Users\张 三\a#b.msix")),
            "file:///C:/Users/%E5%BC%A0%20%E4%B8%89/a%23b.msix"
        );
        assert_eq!(
            file_uri(Path::new(r"\\?\C:\x\y.msix")),
            "file:///C:/x/y.msix"
        );
    }

    #[test]
    fn app_installer_entry_is_found_by_id_only() {
        let xml = r#"<Package><Applications>
          <Application Id="winget" Executable="winget.exe"/>
          <Application Id="App" Executable="AppInstaller.exe"><Extensions/></Application>
        </Applications></Package>"#;
        assert!(declares_application(xml, "App"));
        assert!(!declares_application(xml, "AppInstaller"));
        assert!(!declares_application("<Package/>", "App"));
        assert!(!declares_application("<broken", "App"));
    }

    #[test]
    fn files_that_are_not_packages_are_described_without_library_wording() {
        let mut broken = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut broken);
            let options = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                ("AppxSignature.p7x", "PKCX"),
                ("AppxBlockMap.xml", "<BlockMap/>"),
                (
                    "AppxManifest.xml",
                    r#"<Package><Identity Name="a" Name="b"/></Package>"#,
                ),
            ] {
                zip.start_file(name, options).unwrap();
                std::io::Write::write_all(&mut zip, body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let cases: [(Vec<u8>, &str); 3] = [
            (b"plain text, not an archive".to_vec(), "不完整或已损坏"),
            (b"PK\x03\x04cut off".to_vec(), "不完整或已损坏"),
            (broken.into_inner(), "清单格式无效"),
        ];
        for (bytes, expected) in cases {
            let rejection =
                read_identity(std::io::Cursor::new(bytes), &["x64", "neutral"]).unwrap_err();
            let message = rejection.message();
            assert!(
                matches!(rejection, Rejection::NotPackage { .. }),
                "{message}"
            );
            assert!(message.contains(expected), "{message}");
            let lower = message.to_ascii_lowercase();
            for english in ["zip", "eocd", "archive", "attribute", "duplicate", "error"] {
                assert!(!lower.contains(english), "{message}");
            }
        }
    }

    #[test]
    fn placing_a_package_never_replaces_an_existing_file() {
        let dir = std::env::temp_dir().join(format!(
            "codex-place-new-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("staging")).unwrap();
        let staged = dir.join("staging").join("download.msix");
        let theirs = dir.join("OpenAI.Codex.msix");
        std::fs::write(&staged, b"assistant").unwrap();
        std::fs::write(&theirs, b"it department").unwrap();

        let refused = place_new(&staged, &theirs).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&theirs).unwrap(), b"it department");
        assert_eq!(std::fs::read(&staged).unwrap(), b"assistant");

        // A folder of that name is refused too and left as it was.
        let folder = dir.join("folder.msix");
        std::fs::create_dir(&folder).unwrap();
        assert!(place_new(&staged, &folder).is_err());
        assert!(folder.is_dir());
        assert_eq!(std::fs::read(&staged).unwrap(), b"assistant");

        // A free name: the file is there, and removing its first name later
        // does not take it away.
        let free = dir.join("OpenAI.Codex (2).msix");
        place_new(&staged, &free).unwrap();
        let _ = std::fs::remove_file(&staged);
        assert_eq!(std::fs::read(&free).unwrap(), b"assistant");
        assert_eq!(std::fs::read(&theirs).unwrap(), b"it department");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn install_errors_are_classified() {
        assert_eq!(classify_install_error(0x800704C7), InstallBlock::Cancelled);
        assert_eq!(classify_install_error(0x80073D02), InstallBlock::InUse);
        assert_eq!(classify_install_error(0x80073CFF), InstallBlock::Policy);
        assert_eq!(classify_install_error(0x80073D01), InstallBlock::Policy);
        assert_eq!(classify_install_error(0x800704EC), InstallBlock::Policy);
        assert_eq!(classify_install_error(0x80073D1E), InstallBlock::Policy);
        assert_eq!(classify_install_error(0x80070005), InstallBlock::NeedsAdmin);
        assert_eq!(classify_install_error(0x80073D06), InstallBlock::Downgrade);
        assert_eq!(classify_install_error(0x80073CF4), InstallBlock::DiskFull);
        assert_eq!(classify_install_error(0x80073CF9), InstallBlock::Other);
        assert_eq!(
            classify_install_error(0x80270254),
            InstallBlock::Unavailable
        );
        assert_eq!(
            classify_install_error(0x80070483),
            InstallBlock::Unavailable
        );
    }

    #[test]
    fn install_messages_name_the_windows_code_without_blaming_chatgpt() {
        let in_use = install_block_message(InstallBlock::InUse, 0x80073D02);
        assert!(in_use.contains("0x80073D02"), "{in_use}");
        assert!(!in_use.contains("ChatGPT 正在运行"), "{in_use}");
        let refused = install_block_message(InstallBlock::Unavailable, 0x80270254);
        assert!(refused.contains("0x80270254"), "{refused}");
        assert!(!install_block_message(InstallBlock::Unavailable, 0).contains("0x"));
    }

    #[test]
    fn app_installer_opens_files_with_open_or_install_only() {
        let verbs = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        // Registry seen with App Installer 1.30: both verbs, default "open".
        assert_eq!(
            app_installer_verb(Some("open"), &verbs(&["Install", "open"])).as_deref(),
            Some("open")
        );
        assert_eq!(
            app_installer_verb(Some("Install"), &verbs(&["open", "Install"])).as_deref(),
            Some("Install")
        );
        assert_eq!(
            app_installer_verb(None, &verbs(&["Install", "Open"])).as_deref(),
            Some("Open")
        );
        assert_eq!(
            app_installer_verb(Some(""), &verbs(&["install"])).as_deref(),
            Some("install")
        );
        // A default that is not registered, or not an opening verb, is skipped.
        assert_eq!(
            app_installer_verb(Some("edit"), &verbs(&["edit", "Install"])).as_deref(),
            Some("Install")
        );
        assert_eq!(
            app_installer_verb(Some("open"), &verbs(&["Install"])).as_deref(),
            Some("Install")
        );
        assert_eq!(
            app_installer_verb(Some("runas"), &verbs(&["runas", "print"])),
            None
        );
        assert_eq!(app_installer_verb(None, &[]), None);
    }
}
