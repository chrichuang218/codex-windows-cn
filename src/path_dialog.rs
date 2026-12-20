//! Native pickers via IFileOpenDialog: a folder picker (FOS_PICKFOLDERS) for
//! the official assistant's location and a file picker for a local `.msix` /
//! `.msixbundle`.
//! Both return `Ok(None)` if the user cancelled.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

/// User-cancelled = `0x800704C7` (ERROR_CANCELLED wrapped as HRESULT).
const ERROR_CANCELLED_HR: u32 = 0x800704C7;

/// Folder picker for the official assistant's location. Opens in `initial`
/// when it exists; only file-system folders can be chosen.
pub fn pick_folder(initial: Option<&Path>, title: &str) -> Result<Option<PathBuf>> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHCreateItemFromParsingName, FOS_PATHMUSTEXIST};
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Result<Option<PathBuf>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .context("CoCreateInstance(FileOpenDialog)")?;
            let opts = dialog.GetOptions().context("GetOptions")?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                .context("SetOptions")?;
            let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
            if let Some(initial) = initial.filter(|path| path.is_dir()) {
                let wide: Vec<u16> = initial
                    .as_os_str()
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                // A folder that cannot be opened just leaves the default.
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }

            match dialog.Show(HWND::default()) {
                Ok(()) => {}
                Err(e) if e.code().0 as u32 == ERROR_CANCELLED_HR => return Ok(None),
                Err(e) => return Err(e).context("IFileOpenDialog::Show"),
            }

            let item: IShellItem = dialog.GetResult().context("GetResult")?;
            let pw = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .context("GetDisplayName")?;
            let path = pw.to_string().context("path is not valid UTF-16");
            CoTaskMemFree(Some(pw.0 as *mut _));
            Ok(Some(PathBuf::from(path?)))
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

/// Pick a local Windows app package for the portable installer's
/// "本地 MSIX" download option.
pub fn pick_msix_file() -> Result<Option<PathBuf>> {
    use windows::core::w;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> Result<Option<PathBuf>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .context("CoCreateInstance(FileOpenDialog)")?;
            let opts = dialog.GetOptions().context("GetOptions")?;
            dialog
                .SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
                .context("SetOptions")?;
            let filters = [
                COMDLG_FILTERSPEC {
                    pszName: w!("Windows 应用包 (*.msix; *.msixbundle)"),
                    pszSpec: w!("*.msix;*.msixbundle"),
                },
                COMDLG_FILTERSPEC {
                    pszName: w!("所有文件 (*.*)"),
                    pszSpec: w!("*.*"),
                },
            ];
            dialog.SetFileTypes(&filters).context("SetFileTypes")?;
            let _ = dialog.SetTitle(w!("选择本地 MSIX 安装包"));

            match dialog.Show(HWND::default()) {
                Ok(()) => {}
                Err(e) if e.code().0 as u32 == ERROR_CANCELLED_HR => return Ok(None),
                Err(e) => return Err(e).context("IFileOpenDialog::Show"),
            }

            let item: IShellItem = dialog.GetResult().context("GetResult")?;
            let pw = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .context("GetDisplayName")?;
            let path = pw.to_string().context("path is not valid UTF-16");
            CoTaskMemFree(Some(pw.0 as *mut _));
            Ok(Some(PathBuf::from(path?)))
        })();
        CoUninitialize();
        result
    }
}
