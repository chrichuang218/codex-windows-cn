//! Windows side of official package handling: WinVerifyTrust, App Installer,
//! the package manager and the account checks for the elevated helper.
use super::{declares_application, file_uri, SignatureCheck, SignerInfo};
use crate::winrt::Apartment;
use anyhow::{bail, Context, Result};
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Foundation::Collections::IIterable;
use windows::Foundation::{AsyncStatus, IAsyncOperationWithProgress, Uri};
use windows::Management::Deployment::{
    DeploymentOptions, DeploymentProgress, DeploymentResult, PackageManager,
};
use windows::Win32::Foundation::{CloseHandle, LocalFree, BOOL, HANDLE, HLOCAL, HWND};

const APP_INSTALLER_FAMILY: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
const APP_INSTALLER_APP_ID: &str = "App";
const APP_INSTALLER_AUMID: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe!App";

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

/// App Installer is registered and healthy for this user, its manifest
/// declares the entry [`launch_app_installer`] opens files with, and the
/// shell has that entry's file type registration for `.msix`. Read-only.
pub fn app_installer_available() -> Result<bool> {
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
    Ok(declares_application(&manifest, APP_INSTALLER_APP_ID)
        && app_installer_handler(".msix").is_some())
}

/// How the shell opens a package file with App Installer: the ProgID App
/// Installer registered for the file type and the verb to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInstallerHandler {
    pub prog_id: String,
    pub verb: String,
}

/// App Installer's own registration for `extension` (`.msix`, `.msixbundle`):
/// among the ProgIDs registered for the extension, the one whose application
/// is App Installer. The user's default program for the extension does not
/// matter, so the file never goes to another handler. Read-only.
pub fn app_installer_handler(extension: &str) -> Option<AppInstallerHandler> {
    let mut candidates = registry_value_names(&format!(r"{extension}\OpenWithProgids"));
    if let Some(default) = registry_string(extension, None).filter(|value| !value.is_empty()) {
        candidates.insert(0, default);
    }
    let prog_id = candidates.into_iter().find(|prog_id| {
        registry_string(&format!(r"{prog_id}\Application"), Some("AppUserModelID"))
            .is_some_and(|aumid| aumid.eq_ignore_ascii_case(APP_INSTALLER_AUMID))
    })?;
    let shell = format!(r"{prog_id}\Shell");
    let default_verb = registry_string(&shell, None);
    let verb = super::app_installer_verb(default_verb.as_deref(), &registry_subkeys(&shell))?;
    Some(AppInstallerHandler { prog_id, verb })
}

fn wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A string value under HKEY_CLASSES_ROOT; `None` reads the key's default.
fn registry_string(subkey: &str, value: Option<&str>) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ};
    let subkey = wide_nul(subkey);
    let value = value.map(wide_nul);
    let value_ptr = value
        .as_ref()
        .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr()));
    unsafe {
        let mut size = 0u32;
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(subkey.as_ptr()),
            value_ptr,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let mut buf = vec![0u16; (size as usize).div_ceil(2).max(1)];
        let mut size = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(subkey.as_ptr()),
            value_ptr,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Names of the values (or, with `keys`, the subkeys) of a key under
/// HKEY_CLASSES_ROOT; empty when the key does not exist.
fn registry_names(subkey: &str, keys: bool) -> Vec<String> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ,
    };
    let subkey = wide_nul(subkey);
    let mut names = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CLASSES_ROOT,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return names;
        }
        // Value and key names are at most 16383 characters.
        let mut buf = vec![0u16; 16384];
        for index in 0.. {
            let mut len = buf.len() as u32;
            let status = if keys {
                RegEnumKeyExW(
                    key,
                    index,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                    None,
                    PWSTR::null(),
                    None,
                    None,
                )
            } else {
                RegEnumValueW(
                    key,
                    index,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status.is_err() {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    names
}

fn registry_value_names(subkey: &str) -> Vec<String> {
    registry_names(subkey, false)
}

fn registry_subkeys(subkey: &str) -> Vec<String> {
    registry_names(subkey, true)
}

/// Open the file with App Installer exactly as the shell opens it on a
/// double-click, through App Installer's own file type registration. App
/// Installer shows the publisher and version and installs only after the
/// user confirms there; the outcome is read from the registration later.
///
/// `IApplicationActivationManager::ActivateForFile` is not used: called
/// directly with the `open` verb (v0.1.25) it failed with `0x80270254`
/// (E_APPLICATION_NOT_REGISTERED) against App Installer 1.30, while the
/// shell's default open of the same file (`Invoke-Item`) showed the
/// confirmation page. `ActivateForFile` with `Install` was not tried.
pub fn launch_app_installer(path: &Path) -> windows::core::Result<()> {
    use windows::Win32::Foundation::ERROR_NO_ASSOCIATION;
    let extension = path
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    let handler = app_installer_handler(&extension)
        .ok_or_else(|| windows::core::Error::from(ERROR_NO_ASSOCIATION.to_hresult()))?;
    let file = HSTRING::from(path.as_os_str());
    // The shell may hand the file to a COM handler; it gets the apartment
    // ShellExecuteEx documents, on a thread of its own.
    std::thread::scope(|scope| {
        scope
            .spawn(|| shell_open(&file, &handler))
            .join()
            .unwrap_or_else(|_| {
                Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_FAIL,
                ))
            })
    })
}

fn shell_open(file: &HSTRING, handler: &AppInstallerHandler) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
        SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let class = HSTRING::from(&handler.prog_id);
    let verb = HSTRING::from(&handler.verb);
    unsafe {
        let initialized =
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            // The class names App Installer's ProgID, whatever the user's
            // default program for the extension is. Errors are reported by
            // the assistant, not by a shell dialog.
            fMask: SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpClass: PCWSTR(class.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let result = ShellExecuteExW(&mut info);
        if initialized {
            CoUninitialize();
        }
        result
    }
}

/// Every process in this Windows session, with the package identity of
/// those that have one, for telling which programs keep a package in use.
pub fn session_processes() -> Vec<crate::package_in_use::ProcessInfo> {
    list_processes(false)
}

/// The same for all sessions, for what a Windows service started.
pub fn all_processes() -> Vec<crate::package_in_use::ProcessInfo> {
    list_processes(true)
}

fn list_processes(all_sessions: bool) -> Vec<crate::package_in_use::ProcessInfo> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut processes = Vec::new();
    unsafe {
        let mut session = 0;
        if ProcessIdToSessionId(std::process::id(), &mut session).is_err() {
            return processes;
        }
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return processes;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let pid = entry.th32ProcessID;
            let mut other = 0;
            let wanted =
                all_sessions || (ProcessIdToSessionId(pid, &mut other).is_ok() && other == session);
            if pid != 0 && wanted {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let mut info = crate::package_in_use::ProcessInfo {
                    pid,
                    parent: entry.th32ParentProcessID,
                    image: String::from_utf16_lossy(&entry.szExeFile[..end]),
                    path: String::new(),
                    created: 0,
                    app: None,
                };
                if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    (info.created, info.path, info.app) = process_details(handle);
                    let _ = CloseHandle(handle);
                }
                processes.push(info);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    processes
}

/// Creation time, image path and application user model ID of an open
/// process, as far as Windows tells them.
unsafe fn process_details(process: HANDLE) -> (u64, String, Option<String>) {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::{
        GetProcessTimes, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    };
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let created = match GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user)
    {
        Ok(()) => (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
        Err(_) => 0,
    };
    let mut path = [0u16; 1024];
    let mut size = path.len() as u32;
    let path = match QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_FORMAT(0),
        PWSTR(path.as_mut_ptr()),
        &mut size,
    ) {
        Ok(()) => String::from_utf16_lossy(&path[..size as usize]),
        Err(_) => String::new(),
    };
    let mut aumid = [0u16; 512];
    let mut len = aumid.len() as u32;
    let app = (GetApplicationUserModelId(process, &mut len, PWSTR(aumid.as_mut_ptr())).is_ok()
        && len > 1)
        .then(|| String::from_utf16_lossy(&aumid[..len as usize - 1]));
    (created, path, app)
}

/// The command line `process` was started with, read only while its ID still
/// belongs to it. May hold secrets: only for comparing, not for showing.
pub fn command_line(process: &crate::package_in_use::ProcessInfo) -> Option<String> {
    use windows::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows::Win32::Foundation::UNICODE_STRING;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if process.created == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process.pid).ok()?;
        let line = (|| {
            let (created, path, _) = process_details(handle);
            if created != process.created || path != process.path {
                return None;
            }
            let class = ProcessCommandLineInformation;
            let mut size = 0u32;
            // Too small on purpose: tells the size.
            let _ = NtQueryInformationProcess(handle, class, std::ptr::null_mut(), 0, &mut size);
            if (size as usize) < std::mem::size_of::<UNICODE_STRING>() {
                return None;
            }
            // Of `u64` for the alignment of the structure at its start. The
            // text it points to follows in the same buffer.
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let mut written = 0u32;
            let status = NtQueryInformationProcess(
                handle,
                class,
                buffer.as_mut_ptr() as *mut c_void,
                size,
                &mut written,
            );
            if !status.is_ok() {
                return None;
            }
            let text = &*(buffer.as_ptr() as *const UNICODE_STRING);
            if text.Buffer.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(text.Buffer.0, usize::from(text.Length) / 2);
            Some(String::from_utf16_lossy(units))
        })();
        let _ = CloseHandle(handle);
        line
    }
}

/// End one process of the official app that did not end by itself. The
/// process is opened first and everything it was chosen by is read again from
/// that handle, so neither a reused process ID nor another account's process
/// can be hit. A process that is already gone counts as ended.
pub fn end_official_process(chosen: &crate::package_in_use::ProcessInfo) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, TerminateProcess, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    let refused = |error: windows::core::Error| {
        format!(
            "Windows 拒绝了（{}，0x{:08X}）",
            error.message().trim().trim_end_matches('。'),
            error.code().0 as u32
        )
    };
    unsafe {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        let process = match OpenProcess(access, false, chosen.pid) {
            Ok(process) => process,
            Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
            Err(error) => return Err(refused(error)),
        };
        let result = (|| {
            if WaitForSingleObject(process, 0) == WAIT_OBJECT_0 {
                return Ok(());
            }
            let (created, path, app) = process_details(process);
            let (mut own, mut other) = (0, 0);
            let same_session = ProcessIdToSessionId(std::process::id(), &mut own).is_ok()
                && ProcessIdToSessionId(chosen.pid, &mut other).is_ok()
                && own == other;
            let same_user = matches!(
                (user_sid_of(process), user_sid_of(GetCurrentProcess())),
                (Ok(theirs), Ok(ours)) if theirs == ours
            );
            if chosen.created == 0
                || created != chosen.created
                || path != chosen.path
                || app != chosen.app
                || !crate::package_in_use::is_package_path(&path)
                || !same_session
                || !same_user
            {
                return Err("无法确认进程仍是当前账户的官方应用".to_string());
            }
            TerminateProcess(process, 0).map_err(refused)
        })();
        let _ = CloseHandle(process);
        result
    }
}

/// A process this one watches for exit, such as the assistant window that
/// asked the administrator helper for an install.
pub struct WatchedProcess(HANDLE);

impl WatchedProcess {
    pub fn open(pid: u32) -> Option<Self> {
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        if pid == 0 {
            return None;
        }
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
            .ok()
            .map(Self)
    }

    pub fn exited(&self) -> bool {
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for WatchedProcess {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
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
    use windows::Win32::System::Threading::GetCurrentProcess;
    user_sid_of(unsafe { GetCurrentProcess() })
}

/// String SID of the account running `process`.
fn user_sid_of(process: HANDLE) -> Result<String> {
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::OpenProcessToken;
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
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

/// Unpack the new version next to the installed one without switching to it.
/// The installed version keeps running and stays registered. Needs
/// administrator rights. [`deploy`] afterwards finds the files in place, so
/// the time the old version has to be closed is short.
pub fn stage(path: &Path) -> Result<(), DeployError> {
    run_deployment(path, |manager, uri| {
        manager.StagePackageAsync(uri, None::<&IIterable<Uri>>)
    })
}

/// Install or update for this account through Windows' package manager.
/// No force or development options: a running app, a downgrade or a
/// blocking policy make Windows refuse, and the refusal is returned. Callers
/// pass a copy only administrators can change (see [`admin_staging_dir`]).
/// Safe to call again in the same process, as the helper does after a wait.
pub fn deploy(path: &Path) -> Result<(), DeployError> {
    run_deployment(path, |manager, uri| {
        manager.AddPackageAsync(uri, None::<&IIterable<Uri>>, DeploymentOptions::None)
    })
}

type Deployment = IAsyncOperationWithProgress<DeploymentResult, DeploymentProgress>;

fn run_deployment(
    path: &Path,
    start: impl FnOnce(&PackageManager, &Uri) -> windows::core::Result<Deployment>,
) -> Result<(), DeployError> {
    let refused = with_package_manager(path, |manager, uri| {
        let operation = start(manager, uri)?;
        let result = operation.get()?;
        if operation.Status()? == AsyncStatus::Completed {
            return Ok(None);
        }
        let code = operation
            .ErrorCode()
            .map(|code| code.0 as u32)
            .unwrap_or(0x8000_4005);
        let text = result
            .ErrorText()
            .map(|text| text.to_string())
            .unwrap_or_default();
        Ok(Some(DeployError { code, text }))
    })
    .map_err(|error| DeployError {
        code: error.code().0 as u32,
        text: error.message(),
    })?;
    refused.map_or(Ok(()), Err)
}

/// What [`check_deploy_bindings`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployBindings {
    /// The file URI Windows would install from.
    pub uri: String,
    /// Versions of the official package registered for this account.
    pub registered: Vec<String>,
}

/// Read-only run of what [`deploy`] uses: the same apartment, file URI and
/// package manager, then this account's registrations of the official
/// package instead of an installation. Nothing is installed or changed, the
/// file need not exist and no administrator rights are needed. Called
/// several times in one process, it goes through the cached activation
/// factories the elevated helper uses again after a wait.
pub fn check_deploy_bindings(path: &Path) -> windows::core::Result<DeployBindings> {
    with_package_manager(path, |manager, uri| {
        let packages = manager.FindPackagesByUserSecurityIdPackageFamilyName(
            &HSTRING::new(),
            &HSTRING::from(format!("{}_{}", super::PACKAGE_NAME, super::PUBLISHER_ID)),
        )?;
        let mut registered = Vec::new();
        let iter = packages.First()?;
        while iter.HasCurrent()? {
            let version = iter.Current()?.Id()?.Version()?;
            registered.push(format!(
                "{}.{}.{}.{}",
                version.Major, version.Minor, version.Build, version.Revision
            ));
            iter.MoveNext()?;
        }
        Ok(DeployBindings {
            uri: uri.AbsoluteUri()?.to_string(),
            registered,
        })
    })
}

/// The file URI and the package manager, made the same way for [`deploy`]
/// and [`check_deploy_bindings`]. Both come from activation factories the
/// `windows` crate caches for the process (see [`crate::winrt`]).
fn with_package_manager<R>(
    path: &Path,
    use_them: impl FnOnce(&PackageManager, &Uri) -> windows::core::Result<R>,
) -> windows::core::Result<R> {
    let _apartment = Apartment::enter()?;
    let uri = Uri::CreateUri(&HSTRING::from(file_uri(path)))?;
    let manager = PackageManager::new()?;
    use_them(&manager, &uri)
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
