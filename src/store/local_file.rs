//! Local-file "fetcher": user already has the MSIX on disk.
//!
//! This is not really a fetcher — nothing is fetched. Given a path to a
//! pre-downloaded `.msix`/`.msixbundle`, we validate it, copy it to a new,
//! uniquely named file in the destination directory (so downstream
//! extraction code sees the same shape as the Direct/Winget paths), and
//! synthesize a `DownloadResult` with version/moniker parsed from the
//! filename.
//!
//! The user's file is only ever read. The copy never reuses an existing
//! name, so neither the selected file (even when it already sits in the
//! destination directory) nor any other file of the same name is truncated
//! here or removed by the post-install cleanup, which deletes only the copy.
//!
//! Intended as a manual escape hatch for users behind restrictive
//! networks who obtained the MSIX from elsewhere (a different machine,
//! a USB stick, rg-adguard, etc.). The installer must provide an explicit
//! path to the local package.

use super::DownloadResult;
use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};

/// Copy `src` into `dest_dir` and return a DownloadResult describing it.
/// Version/moniker are parsed from the filename, which for a genuine Store
/// MSIX looks like `OpenAI.Codex_26.422.2437.0_x64__2p2nqsd0c76g0.msix`.
pub fn from_file(
    src: &Path,
    dest_dir: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> Result<()>,
) -> Result<DownloadResult> {
    let metadata =
        std::fs::metadata(src).map_err(|_| anyhow!("找不到所选的安装包：{}", src.display()))?;
    if !metadata.is_file() {
        bail!("所选路径不是文件：{}", src.display());
    }
    let extension = src
        .extension()
        .and_then(|e| e.to_str())
        .filter(|s| s.eq_ignore_ascii_case("msix") || s.eq_ignore_ascii_case("msixbundle"))
        .ok_or_else(|| {
            anyhow!(
                "所选文件不是 .msix 或 .msixbundle 安装包：{}",
                src.display()
            )
        })?
        .to_ascii_lowercase();

    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow!("安装包文件名包含无法识别的字符：{}", src.display()))?
        .to_string();
    let version = package_version(&stem)?;

    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("无法创建 {}", dest_dir.display()))?;
    let dest = copy_to_new_file(src, dest_dir, &extension, progress)?;

    Ok(DownloadResult {
        msix_path: dest,
        moniker: stem,
        version,
    })
}

/// Version from a Store moniker `Publisher.App_version_arch__id`. The value
/// names the folder under `versions/` that installation replaces, so only
/// two to four dot-separated numbers are accepted (e.g. `26.1215.4371.0`).
pub fn package_version(stem: &str) -> Result<String> {
    let version = stem.split('_').nth(1).unwrap_or("").trim();
    if version.is_empty() {
        bail!(
            "无法从文件名中识别版本号：{stem}\n\
             请使用 Microsoft Store 安装包的原始文件名，\
             例如 OpenAI.ChatGPT_26.1215.4371.0_x64__2p2nqsd0c76g0.msix。"
        );
    }
    if !is_package_version(version) {
        bail!(
            "文件名中的版本号“{version}”无效：版本号只能由数字和点组成，\
             例如 26.1215.4371.0。"
        );
    }
    Ok(version.to_string())
}

/// Two to four non-empty, all-digit parts of at most nine digits each.
pub fn is_package_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (2..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|part| (1..=9).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
        && crate::versions::is_version_name(version)
}

/// Copy `src` to a file that did not exist before (`create_new`), named
/// `local-<pid>-<time>-<n>.<ext>`. A failed or cancelled copy removes only
/// that new file. Errors from `progress` (cancellation) pass through as is.
fn copy_to_new_file(
    src: &Path,
    dest_dir: &Path,
    extension: &str,
    progress: &mut dyn FnMut(u64, Option<u64>) -> Result<()>,
) -> Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    for attempt in 0..16u32 {
        let dest = dest_dir.join(format!(
            "local-{}-{nanos}-{attempt}.{extension}",
            std::process::id()
        ));
        let output = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("无法在 {} 中创建安装包副本", dest_dir.display()))
            }
        };
        if let Err(error) = copy_with_progress(src, output, progress) {
            // Created above by this call; nothing else refers to it yet.
            let _ = std::fs::remove_file(&dest);
            return Err(error);
        }
        return Ok(dest);
    }
    bail!(
        "无法在 {} 中为安装包副本找到可用的文件名",
        dest_dir.display()
    )
}

fn copy_with_progress(
    src: &Path,
    mut output: std::fs::File,
    progress: &mut dyn FnMut(u64, Option<u64>) -> Result<()>,
) -> Result<()> {
    use std::io::{Read, Write};
    const FAILED: &str = "复制本地安装包失败";
    let total = std::fs::metadata(src).ok().map(|m| m.len());
    let mut input = std::fs::File::open(src).context(FAILED)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut written = 0u64;
    loop {
        let n = input.read(&mut buf).context(FAILED)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n]).context(FAILED)?;
        written += n as u64;
        progress(written, total)?;
    }
    output.flush().context(FAILED)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "codex-windows-cn-local-{name}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NAME: &str = "OpenAI.ChatGPT_26.1215.4371.0_x64__2p2nqsd0c76g0.msix";

    fn no_progress() -> impl FnMut(u64, Option<u64>) -> Result<()> {
        |_, _| Ok(())
    }

    #[test]
    fn a_package_already_in_the_downloads_folder_is_left_intact() {
        let dir = TempDir::new("same-folder");
        let downloads = dir.0.join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let src = downloads.join(NAME);
        std::fs::write(&src, b"original package bytes").unwrap();

        let result = from_file(&src, &downloads, &mut no_progress()).unwrap();

        assert_ne!(result.msix_path, src);
        assert_eq!(std::fs::read(&src).unwrap(), b"original package bytes");
        assert_eq!(
            std::fs::read(&result.msix_path).unwrap(),
            b"original package bytes"
        );
        assert_eq!(result.version, "26.1215.4371.0");
        // The post-install cleanup removes only the copy.
        std::fs::remove_file(&result.msix_path).unwrap();
        assert!(src.is_file());
    }

    #[test]
    fn an_existing_file_with_the_same_name_is_not_overwritten() {
        let dir = TempDir::new("same-name");
        let src_dir = dir.0.join("U 盘 100%");
        let downloads = dir.0.join("downloads");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        let src = src_dir.join(NAME);
        std::fs::write(&src, b"new").unwrap();
        let other = downloads.join(NAME);
        std::fs::write(&other, b"someone else's file").unwrap();

        let result = from_file(&src, &downloads, &mut no_progress()).unwrap();

        assert_ne!(result.msix_path, other);
        assert_eq!(std::fs::read(&other).unwrap(), b"someone else's file");
        assert_eq!(std::fs::read(&result.msix_path).unwrap(), b"new");
        assert_eq!(std::fs::read(&src).unwrap(), b"new");
    }

    #[test]
    fn a_cancelled_copy_removes_only_its_own_partial_file() {
        let dir = TempDir::new("cancel");
        let downloads = dir.0.join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let src = dir.0.join(NAME);
        std::fs::write(&src, vec![7u8; 1024]).unwrap();
        let bystander = downloads.join("keep.msix");
        std::fs::write(&bystander, b"keep").unwrap();

        let error =
            from_file(&src, &downloads, &mut |_, _| Err(anyhow!("安装已取消"))).unwrap_err();

        // Passed through unchanged so the wizard still shows it as cancelled.
        assert_eq!(format!("{error:#}"), "安装已取消");
        let left: Vec<_> = std::fs::read_dir(&downloads)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("keep.msix")]);
        assert!(src.is_file());
    }

    #[test]
    fn invalid_versions_are_refused_in_chinese_before_anything_is_copied() {
        let dir = TempDir::new("bad-version");
        let downloads = dir.0.join("downloads");
        for name in [
            "OpenAI.ChatGPT.msix",
            "OpenAI.ChatGPT__x64__id.msix",
            "OpenAI.ChatGPT_..\\..\\x_x64__id.msix",
            "OpenAI.ChatGPT_.._x64__id.msix",
            "OpenAI.ChatGPT_26_x64__id.msix",
            "OpenAI.ChatGPT_26.1215.beta_x64__id.msix",
            "OpenAI.ChatGPT_+26.1_x64__id.msix",
            "OpenAI.ChatGPT_26..1_x64__id.msix",
            "OpenAI.ChatGPT_1.2.3.4.5_x64__id.msix",
        ] {
            let src = dir.0.join(name);
            if std::fs::write(&src, b"x").is_err() {
                continue; // a name this file system cannot hold
            }
            let error = from_file(&src, &downloads, &mut no_progress()).unwrap_err();
            let text = format!("{error:#}");
            assert!(text.contains("版本号"), "{name}: {text}");
            assert!(!downloads.exists(), "{name}: copied before validating");
            let _ = std::fs::remove_file(&src);
        }
    }

    #[test]
    fn valid_store_versions_are_accepted() {
        for version in ["26.1215.4371.0", "1.0", "26.422.2437.0"] {
            assert!(is_package_version(version), "{version}");
        }
        for version in [
            "",
            "1",
            ".1",
            "1.",
            "1..2",
            "a.b",
            "1.2.3.4.5",
            "1.2 ",
            "1234567890.1",
        ] {
            assert!(!is_package_version(version), "{version:?}");
        }
    }

    #[test]
    fn missing_or_wrong_files_are_reported_in_chinese() {
        let dir = TempDir::new("missing");
        let missing = from_file(&dir.0.join(NAME), &dir.0, &mut no_progress()).unwrap_err();
        assert!(format!("{missing:#}").contains("找不到所选的安装包"));
        let folder = dir.0.join("folder.msix");
        std::fs::create_dir_all(&folder).unwrap();
        let not_file = from_file(&folder, &dir.0, &mut no_progress()).unwrap_err();
        assert!(format!("{not_file:#}").contains("不是文件"));
        let zip = dir.0.join("OpenAI.ChatGPT_26.1.0.0_x64__id.zip");
        std::fs::write(&zip, b"x").unwrap();
        let wrong = from_file(&zip, &dir.0, &mut no_progress()).unwrap_err();
        assert!(format!("{wrong:#}").contains(".msix"));
    }
}
