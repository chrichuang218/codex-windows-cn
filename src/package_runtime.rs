//! Discover and activate the signed desktop package for this Windows user.
//! Package files are owned by Windows, never by the portable version manager.
use crate::versions::AppKind;
use crate::winrt::Apartment;
use anyhow::{bail, ensure, Context, Result};
use quick_xml::{events::Event, Reader};
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR};

const FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";

#[derive(Clone, Debug)]
pub struct OfficialPackage {
    pub version: String,
    pub app_kind: AppKind,
    pub executable: PathBuf,
    pub full_name: String,
    pub aumid: String,
    pub has_skydive: bool,
}

pub fn detect() -> Result<Option<OfficialPackage>> {
    use windows::ApplicationModel::PackageSignatureKind;
    use windows::Management::Deployment::{PackageManager, PackageTypes};
    let _apartment = Apartment::enter()?;
    let packages = PackageManager::new()?
        .FindPackagesByUserSecurityIdPackageFamilyNameWithPackageTypes(
            &HSTRING::new(),
            &HSTRING::from(FAMILY),
            PackageTypes::Main,
        )?;
    let iter = packages.First()?;
    if !iter.HasCurrent()? {
        return Ok(None);
    }
    let package = iter.Current()?;
    let id = package.Id()?;
    ensure!(
        id.FamilyName()? == FAMILY
            && !package.IsDevelopmentMode()?
            && package.SignatureKind()? == PackageSignatureKind::Store,
        "Windows 注册的应用不是正式商店签名版"
    );
    ensure!(package.Status()?.VerifyIsOK()?, "Windows 报告应用需要修复");
    let dir = PathBuf::from(package.InstalledLocation()?.Path()?.to_os_string());
    let manifest = std::fs::read_to_string(dir.join("AppxManifest.xml"))
        .context("无法读取 Windows 安装清单")?;
    let (app_kind, app_id, executable, skydive) = entrypoints(&manifest)?;
    let executable = dir.join(executable);
    ensure!(executable.is_file(), "官方安装的启动文件不存在");
    let v = id.Version()?;
    Ok(Some(OfficialPackage {
        version: format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision),
        app_kind,
        executable,
        full_name: id.FullName()?.to_string(),
        aumid: format!("{FAMILY}!{app_id}"),
        has_skydive: skydive && dir.join("app/resources/skydive/Skydive.exe").is_file(),
    }))
}

// The Skydive application also points to ChatGPT.exe, with --open-skydive.
// Select the normal entrypoint by executable and role, not manifest order.
fn entrypoints(xml: &str) -> Result<(AppKind, String, PathBuf, bool)> {
    let mut reader = Reader::from_str(xml);
    let mut main = None;
    let mut skydive = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"Application" => {
                let mut id = String::new();
                let mut exe = PathBuf::new();
                let mut has_args = false;
                for attr in e.attributes() {
                    let attr = attr?;
                    let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)?;
                    match attr.key.local_name().as_ref() {
                        b"Id" => id = value.into_owned(),
                        b"Executable" => exe = PathBuf::from(value.replace('/', "\\")),
                        b"Parameters" => has_args = !value.is_empty(),
                        _ => {}
                    }
                }
                if id == "Skydive" {
                    skydive = true;
                } else if !id.is_empty() && !has_args {
                    match exe.to_string_lossy().to_ascii_lowercase().as_str() {
                        r"app\chatgpt.exe" => main = Some((AppKind::ChatGpt, id, exe)),
                        r"app\codex.exe" if main.is_none() => {
                            main = Some((AppKind::Codex, id, exe))
                        }
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let (kind, id, exe) = main.context("安装清单中没有 ChatGPT 或 Codex 主入口")?;
    Ok((kind, id, exe, skydive))
}

impl OfficialPackage {
    pub fn matches_process(&self, pid: u32, image: &Path) -> bool {
        use windows::core::PWSTR;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Storage::Packaging::Appx::GetPackageFullName;
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        if !image
            .as_os_str()
            .eq_ignore_ascii_case(self.executable.as_os_str())
        {
            return false;
        }
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let status = GetPackageFullName(handle, &mut len, PWSTR(name.as_mut_ptr()));
            let _ = CloseHandle(handle);
            status.is_ok()
                && len > 0
                && name[..len as usize - 1]
                    .iter()
                    .copied()
                    .eq(self.full_name.encode_utf16())
        }
    }

    /// The desktop programs in the package folder: ChatGPT (or Codex) and
    /// Skydive.
    pub fn desktop_programs(&self) -> Vec<String> {
        let mut programs = vec![self.executable.to_string_lossy().into_owned()];
        if let Some(dir) = self.executable.parent().filter(|_| self.has_skydive) {
            let skydive = dir.join(r"resources\skydive\Skydive.exe");
            programs.push(skydive.to_string_lossy().into_owned());
        }
        programs
    }

    pub fn activate(&self) -> Result<u32> {
        self.activate_id(&self.aumid)
    }

    /// Open the application `app` of this package, for example `Skydive`.
    pub fn activate_app(&self, app: &str) -> Result<u32> {
        self.activate_id(&format!("{FAMILY}!{app}"))
    }

    fn activate_id(&self, aumid: &str) -> Result<u32> {
        use windows::Win32::System::Com::{
            CoAllowSetForegroundWindow, CoCreateInstance, CLSCTX_LOCAL_SERVER,
        };
        use windows::Win32::UI::Shell::{
            ApplicationActivationManager, IApplicationActivationManager, AO_NONE,
        };
        let _apartment = Apartment::enter()?;
        let id = HSTRING::from(aumid);
        let pid = unsafe {
            let manager: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
            // Windows may restrict foreground focus when invoked from the background.
            if let Err(err) = CoAllowSetForegroundWindow(&manager, None) {
                eprintln!("Windows 没有授予前台切换权限: {err}");
            }
            manager.ActivateApplication(&id, PCWSTR::null(), AO_NONE)?
        };
        if pid == 0 {
            bail!("Windows 未返回应用进程");
        }
        Ok(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_application_is_not_skydive_or_a_command_helper() {
        let xml = r#"<Applications xmlns:uap10="urn:test">
          <Application Id="Legacy" Executable="app\Codex.exe"/>
          <Application Id="Desktop" Executable="app/ChatGPT.exe"/>
          <Application Id="Skydive" Executable="app/ChatGPT.exe" uap10:Parameters="--open-skydive"/>
          <Application Id="Extra" Executable="app/ChatGPT.exe" uap10:Parameters="--other"/>
          <Application Id="Helper" Executable="app/resources/codex.exe"/>
        </Applications>"#;
        let (kind, id, _, sky) = entrypoints(xml).unwrap();
        assert_eq!(
            (kind, id.as_str(), sky),
            (AppKind::ChatGpt, "Desktop", true)
        );
        assert!(
            entrypoints(r#"<Application Id="Skydive" Executable="app/ChatGPT.exe"/>"#).is_err()
        );
    }

    #[test]
    fn desktop_programs_are_named_by_their_full_path() {
        let mut package = OfficialPackage {
            version: "26.1218.6710.0".into(),
            app_kind: AppKind::ChatGpt,
            executable: PathBuf::from(r"C:\Pkg\app\ChatGPT.exe"),
            full_name: String::new(),
            aumid: format!("{FAMILY}!App"),
            has_skydive: true,
        };
        assert_eq!(
            package.desktop_programs(),
            [
                r"C:\Pkg\app\ChatGPT.exe",
                r"C:\Pkg\app\resources\skydive\Skydive.exe"
            ]
        );
        package.has_skydive = false;
        assert_eq!(package.desktop_programs(), [r"C:\Pkg\app\ChatGPT.exe"]);
    }

    #[test]
    fn legacy_entry_does_not_assume_skydive() {
        let (kind, id, _, sky) =
            entrypoints(r#"<Application Id="Legacy" Executable="app\Codex.exe"/>"#).unwrap();
        assert_eq!((kind, id.as_str(), sky), (AppKind::Codex, "Legacy", false));
    }

    #[test]
    #[ignore = "Requires a signed OpenAI.Codex installation for this user"]
    fn installed_windows_package() {
        let package = detect().unwrap().expect("official installation");
        println!("{package:?}");
        assert!(package.executable.is_file());
    }
}
