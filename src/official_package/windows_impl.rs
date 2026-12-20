//! Windows side of official package handling: WinVerifyTrust, App Installer,
//! the package manager and the account checks for the elevated helper.
use super::{declares_application, file_uri, SignatureCheck, SignerInfo};
use anyhow::{bail, Context, Result};
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, BOOL, HANDLE, HLOCAL, HWND};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

const APP_INSTALLER_FAMILY: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
const APP_INSTALLER_APP_ID: &str = "App";
const APP_INSTALLER_AUMID: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe!App";

struct Apartment;
impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

/// Package architectures this computer can run, most preferred first.
pub fn platform_architectures() -> &'static [&'static str] {
    use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64};
    use windows::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
    let mut process = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    let arm64 = unsafe {
        IsWow64Process2(
            GetCurrentProcess(),
            &mut process,
            Some(&mut native as *mut _),
        )
        .is_ok()
            && native == IMAGE_FILE_MACHINE_ARM64
    };
    if arm64 {
        &["arm64", "x64", "neutral"]
    } else {
        &["x64", "neutral"]
    }
}

/// Windows' own signature check (WinVerifyTrust), on the open handle.
pub struct WindowsTrust;

const CRYPT_E_NO_REVOCATION_CHECK: i32 = 0x8009_2012_u32 as i32;
const CRYPT_E_REVOCATION_OFFLINE: i32 = 0x8009_2013_u32 as i32;

impl SignatureCheck for WindowsTrust {
    fn check(&self, file: &File, path: &Path) -> Result<SignerInfo, String> {
        match win_verify(file, path, true) {
            // Offline networks still get a full signature and chain check;
            // the receipt records that revocation was not reachable.
            Err(code)
                if code == CRYPT_E_REVOCATION_OFFLINE || code == CRYPT_E_NO_REVOCATION_CHECK =>
            {
                win_verify(file, path, false).map_err(trust_message)
            }
            other => other.map_err(trust_message),
        }
    }
}

fn trust_message(code: i32) -> String {
    let text = match code as u32 {
        0x800B_0100 => "文件没有数字签名",
        0x8009_6010 => "文件内容与签名不符，可能已损坏或被改动",
        0x800B_0109 => "签名证书不受这台电脑信任",
        0x800B_0101 => "签名证书已过期",
        0x800B_010C => "签名证书已被吊销",
        0x800B_0111 => "签名证书被明确设为不信任",
        0x800B_0003 => "Windows 无法识别这个文件的签名格式",
        0x800B_0004 => "签名不是 Windows 认可的类型",
        0x8009_2013 => "无法联网检查证书吊销状态",
        _ => "",
    };
    if text.is_empty() {
        format!("Windows 签名校验失败（0x{:08X}）", code as u32)
    } else {
        format!("{text}（0x{:08X}）", code as u32)
    }
}

fn win_verify(file: &File, path: &Path, revocation: bool) -> Result<SignerInfo, i32> {
    use windows::Win32::Security::WinTrust::*;
    let wide_path: Vec<u16> = path.as_os_str().encode_wide_nul();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide_path.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: if revocation {
            WTD_REVOKE_WHOLECHAIN
        } else {
            WTD_REVOKE_NONE
        },
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: if revocation {
            WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
        } else {
            WTD_REVOCATION_CHECK_NONE
        },
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let stage = if revocation {
        "WinVerifyTrust VERIFY（含吊销检查）"
    } else {
        "WinVerifyTrust VERIFY（不查吊销）"
    };
    let status = super::traced(stage, || unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        )
    });
    if super::trace_enabled() {
        eprintln!("[verify-trace] {stage} 返回 0x{:08X}", status as u32);
    }
    let result = if status == 0 {
        unsafe { signer_info(data.hWVTStateData) }.ok_or(0x800B_0100_u32 as i32)
    } else {
        Err(status)
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    super::traced("WinVerifyTrust CLOSE", || unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        )
    });
    result.map(|mut info| {
        info.revocation_checked = revocation;
        info
    })
}

unsafe fn signer_info(state: HANDLE) -> Option<SignerInfo> {
    use windows::Win32::Security::WinTrust::{
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    };
    let provider = WTHelperProvDataFromStateData(state);
    if provider.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(provider, 0, BOOL(0), 0);
    if signer.is_null() {
        return None;
    }
    let signer = &*signer;
    if signer.csCertChain == 0 || signer.pasCertChain.is_null() {
        return None;
    }
    let leaf = (*signer.pasCertChain).pCert;
    let root = (*signer.pasCertChain.add(signer.csCertChain as usize - 1)).pCert;
    if leaf.is_null() || root.is_null() {
        return None;
    }
    Some(SignerInfo {
        subject: name_string(&(*(*leaf).pCertInfo).Subject),
        issuer: name_string(&(*(*leaf).pCertInfo).Issuer),
        root: name_string(&(*(*root).pCertInfo).Subject),
        microsoft_root: is_microsoft_root(signer.pChainContext),
        revocation_checked: false,
    })
}

unsafe fn name_string(blob: &windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB) -> String {
    use windows::Win32::Security::Cryptography::{
        CertNameToStrW, CERT_NAME_STR_REVERSE_FLAG, CERT_STRING_TYPE, CERT_X500_NAME_STR,
        X509_ASN_ENCODING,
    };
    // CN first, the order package manifests use.
    let kind = CERT_STRING_TYPE(CERT_X500_NAME_STR.0 | CERT_NAME_STR_REVERSE_FLAG);
    let len = CertNameToStrW(X509_ASN_ENCODING, blob, kind, None);
    if len <= 1 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize];
    let written = CertNameToStrW(X509_ASN_ENCODING, blob, kind, Some(&mut buf));
    String::from_utf16_lossy(&buf[..written.saturating_sub(1) as usize])
}

unsafe fn is_microsoft_root(
    chain: *mut windows::Win32::Security::Cryptography::CERT_CHAIN_CONTEXT,
) -> bool {
    use windows::Win32::Security::Cryptography::{
        CertVerifyCertificateChainPolicy, CERT_CHAIN_POLICY_FLAGS,
        CERT_CHAIN_POLICY_MICROSOFT_ROOT, CERT_CHAIN_POLICY_PARA, CERT_CHAIN_POLICY_STATUS,
        MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG,
        MICROSOFT_ROOT_CERT_CHAIN_POLICY_DISABLE_FLIGHT_ROOT_FLAG,
    };
    if chain.is_null() {
        return false;
    }
    // Store signing chains end in either the product or the application
    // Microsoft root; test and flight roots are never accepted.
    [
        MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG,
        0,
    ]
    .into_iter()
    .any(|flags| {
        let para = CERT_CHAIN_POLICY_PARA {
            cbSize: std::mem::size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
            dwFlags: CERT_CHAIN_POLICY_FLAGS(
                flags | MICROSOFT_ROOT_CERT_CHAIN_POLICY_DISABLE_FLIGHT_ROOT_FLAG,
            ),
            pvExtraPolicyPara: std::ptr::null_mut(),
        };
        let mut status = CERT_CHAIN_POLICY_STATUS {
            cbSize: std::mem::size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
            ..Default::default()
        };
        CertVerifyCertificateChainPolicy(
            CERT_CHAIN_POLICY_MICROSOFT_ROOT,
            chain,
            &para,
            &mut status,
        )
        .as_bool()
            && status.dwError == 0
    })
}

trait EncodeWideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}
impl EncodeWideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}

/// App Installer is registered and healthy for this user, and its manifest
/// declares the entry [`launch_app_installer`] activates. Read-only.
pub fn app_installer_available() -> Result<bool> {
    use windows::Management::Deployment::PackageManager;
    let _apartment = Apartment::enter()?;
    let packages = PackageManager::new()?.FindPackagesByUserSecurityIdPackageFamilyName(
        &HSTRING::new(),
        &HSTRING::from(APP_INSTALLER_FAMILY),
    )?;
    let iter = packages.First()?;
    if !iter.HasCurrent()? {
        return Ok(false);
    }
    let package = iter.Current()?;
    if !package.Status()?.VerifyIsOK()? {
        return Ok(false);
    }
    let dir = std::path::PathBuf::from(package.InstalledLocation()?.Path()?.to_os_string());
    let manifest = std::fs::read_to_string(dir.join("AppxManifest.xml"))
        .context("无法读取应用安装程序的清单")?;
    Ok(declares_application(&manifest, APP_INSTALLER_APP_ID))
}

/// Open the file in App Installer, which shows the publisher and version
/// and installs only after the user confirms there. Returns once its
/// window is up; the outcome is read from the registration afterwards.
pub fn launch_app_installer(path: &Path) -> windows::core::Result<u32> {
    use windows::Win32::System::Com::{
        CoAllowSetForegroundWindow, CoCreateInstance, CLSCTX_LOCAL_SERVER,
    };
    use windows::Win32::UI::Shell::{
        ApplicationActivationManager, IApplicationActivationManager, IShellItem, IShellItemArray,
        SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem,
    };
    let _apartment = Apartment::enter()?;
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item)?;
        let manager: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        let _ = CoAllowSetForegroundWindow(&manager, None);
        manager.ActivateForFile(&HSTRING::from(APP_INSTALLER_AUMID), &items, w!("open"))
    }
}

fn token_information<T: Default>(
    class: windows::Win32::Security::TOKEN_INFORMATION_CLASS,
) -> Option<T> {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut value = T::default();
        let mut len = 0u32;
        let result = GetTokenInformation(
            token,
            class,
            Some(&mut value as *mut T as *mut c_void),
            std::mem::size_of::<T>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        result.ok().map(|_| value)
    }
}

/// Elevating keeps this Windows account: an administrator behind UAC
/// (split token) or an already elevated process. Standard users would
/// have to enter another account, which installs for that account, so
/// the administrator path is not offered to them.
pub fn can_elevate_same_user() -> bool {
    use windows::Win32::Security::{
        TokenElevation, TokenElevationType, TokenElevationTypeFull, TokenElevationTypeLimited,
        TOKEN_ELEVATION, TOKEN_ELEVATION_TYPE,
    };
    match token_information::<TOKEN_ELEVATION_TYPE>(TokenElevationType) {
        Some(kind) if kind == TokenElevationTypeLimited || kind == TokenElevationTypeFull => true,
        _ => token_information::<TOKEN_ELEVATION>(TokenElevation)
            .is_some_and(|elevation| elevation.TokenIsElevated != 0),
    }
}

/// String SID of the account running this process.
pub fn current_user_sid() -> Result<String> {
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        // u64 storage keeps TOKEN_USER suitably aligned.
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let result = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut c_void),
            (buf.len() * 8) as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        result.context("无法读取当前账户")?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).context("无法读取当前账户")?;
        let sid = text.to_string().context("无法读取当前账户")?;
        let _ = LocalFree(HLOCAL(text.0 as *mut c_void));
        Ok(sid)
    }
}

/// Failure reported by Windows' package manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployError {
    pub code: u32,
    pub text: String,
}

/// Install or update for this account through Windows' package manager.
/// No force or development options: a running app, a downgrade or a
/// blocking policy make Windows refuse, and the refusal is returned. Callers
/// pass a copy only administrators can change (see [`admin_staging_dir`]).
pub fn deploy(path: &Path) -> Result<(), DeployError> {
    use windows::Foundation::Collections::IIterable;
    use windows::Foundation::{AsyncStatus, Uri};
    use windows::Management::Deployment::{DeploymentOptions, PackageManager};
    let failed = |error: windows::core::Error| DeployError {
        code: error.code().0 as u32,
        text: error.message(),
    };
    let _apartment = Apartment::enter().map_err(failed)?;
    let uri = Uri::CreateUri(&HSTRING::from(file_uri(path))).map_err(failed)?;
    let operation = PackageManager::new()
        .map_err(failed)?
        .AddPackageAsync(&uri, None::<&IIterable<Uri>>, DeploymentOptions::None)
        .map_err(failed)?;
    let result = operation.get().map_err(failed)?;
    if operation.Status().map_err(failed)? == AsyncStatus::Completed {
        return Ok(());
    }
    let code = operation
        .ErrorCode()
        .map(|code| code.0 as u32)
        .unwrap_or(0x8000_4005);
    let text = result
        .ErrorText()
        .map(|text| text.to_string())
        .unwrap_or_default();
    Err(DeployError { code, text })
}

/// A new folder directly under ProgramData, created by the elevated
/// helper. Standard users can add files there but cannot change, rename
/// or delete the administrator's files, so the copy that is verified is
/// the copy Windows installs.
pub fn admin_staging_dir() -> Result<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let base = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT, None)
            .context("无法定位 ProgramData")?;
        let text = raw.to_string();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        std::path::PathBuf::from(text.context("无法定位 ProgramData")?)
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..16u32 {
        let dir = base.join(format!(
            "CodexWindowsCN-install-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).context("无法创建管理员临时文件夹"),
        }
    }
    bail!("无法创建管理员临时文件夹")
}

/// The elevated helper refuses to run for another account than the one
/// that asked: an installation there would not reach this user.
pub fn ensure_same_account(expected_sid: &str) -> Result<()> {
    let actual = current_user_sid()?;
    if !actual.eq_ignore_ascii_case(expected_sid) {
        bail!("管理员窗口使用的不是当前 Windows 账户，安装会落到另一个账户，已停止");
    }
    Ok(())
}
