//! Verify official package files exactly as the assistant does, without
//! installing anything: no App Installer, no package manager, no registry or
//! Store. Read-only queries only (current registration, App Installer
//! presence, whether elevation keeps this account).
//!
//! ```powershell
//! cargo run --example verify_official_msix -- "D:\pkgs\OpenAI.Codex_26.1215.4371.0_x64__2p2nqsd0c76g0.msix" "D:\pkgs\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix"
//! ```
//!
//! Each file is checked twice: as is (must pass), and as a temporary copy
//! with one byte changed (must be rejected by Windows' signature check). The
//! copy lives in a new folder under %TEMP% and is deleted afterwards; each
//! step of that check prints when it started, how long it took and whether
//! the copy was deleted.
//!
//! For a step-by-step timing of every check (manifest, WinVerifyTrust VERIFY
//! and CLOSE, SHA-256) set `$env:CODEX_VERIFY_TRACE = "1"` before running;
//! it only prints timings to stderr and changes nothing that is checked.
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use codex_windows_cn::official_package::{self as pkg, Expectation};
    use std::path::Path;

    let paths: Vec<_> = std::env::args_os().skip(1).collect();
    anyhow::ensure!(
        !paths.is_empty(),
        "usage: verify_official_msix PACKAGE.msix [PACKAGE.msix ...]"
    );
    let registered = match codex_windows_cn::package_runtime::detect() {
        Ok(package) => package.map(|package| package.version),
        Err(cause) => {
            println!("读取 Windows 注册版本失败：{cause:#}");
            None
        }
    };
    let architectures = pkg::platform_architectures();
    println!(
        "Windows 当前注册版本：{}",
        registered.as_deref().unwrap_or("未安装")
    );
    println!("本机可用架构：{}", architectures.join(", "));
    println!(
        "App Installer：{}",
        match pkg::app_installer_available() {
            Ok(true) => "可用".to_string(),
            Ok(false) => "不可用".to_string(),
            Err(cause) => format!("无法确认（{cause:#}）"),
        }
    );
    println!(
        "管理员安装（同一账户提权）：{}",
        if pkg::can_elevate_same_user() {
            "可提供"
        } else {
            "不提供"
        }
    );

    let mut failures = 0;
    for path in &paths {
        let path = Path::new(path);
        println!("\n== {}", path.display());
        // Content checks only; the comparison with the registration is shown
        // separately so both downloaded versions can be inspected.
        let expect = Expectation {
            registered: None,
            architectures,
        };
        let started = std::time::Instant::now();
        let verdict = pkg::verify_file(path, &expect, &pkg::WindowsTrust);
        println!("（原文件校验用时 {:.1}s）", started.elapsed().as_secs_f64());
        match verdict {
            Ok(verified) => {
                println!("校验通过");
                println!(
                    "  产品 / 版本 / 架构：{} {} {}",
                    pkg::PACKAGE_NAME,
                    verified.version,
                    verified.architecture
                );
                println!("  发布者：{}", verified.publisher);
                println!("  签名证书：{}", verified.signer);
                println!("  证书链根：{}（微软根证书）", verified.signer_root);
                println!(
                    "  吊销检查：{}",
                    if verified.revocation_checked {
                        "已联网检查"
                    } else {
                        "无法联网，未检查"
                    }
                );
                println!("  大小：{} 字节", verified.size);
                println!("  SHA-256：{}", verified.sha256);
                println!(
                    "  相对 Windows 当前版本：{}",
                    match registered.as_deref() {
                        None => "未安装，会作为首次安装提供".to_string(),
                        Some(current) if pkg::is_newer(&verified.version, current) =>
                            format!("高于 {current}，会作为更新提供"),
                        Some(current) => format!("不高于 {current}，不会作为更新提供"),
                    }
                );
            }
            Err(rejection) => {
                failures += 1;
                println!("校验未通过：{rejection}");
                continue;
            }
        }
        match tampered_copy_is_rejected(path, &expect) {
            Ok(reason) => println!("改动 1 字节的临时副本被拒绝：{reason}"),
            Err(message) => {
                failures += 1;
                println!("篡改检查失败：{message}");
            }
        }
    }
    anyhow::ensure!(failures == 0, "{failures} 项检查未通过");
    println!("\n全部检查通过，没有安装或修改任何内容。");
    Ok(())
}

#[cfg(windows)]
fn tampered_copy_is_rejected(
    path: &std::path::Path,
    expect: &codex_windows_cn::official_package::Expectation,
) -> Result<String, String> {
    use codex_windows_cn::official_package as pkg;
    let dir = std::env::temp_dir().join(format!(
        "codex-verify-tamper-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir(&dir).map_err(|cause| format!("无法创建临时文件夹：{cause}"))?;
    let clock = std::time::Instant::now();
    let step = |text: &str| println!("  [篡改检查 +{:.1}s] {text}", clock.elapsed().as_secs_f64());
    let result = (|| {
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "msix".into());
        let copy = dir.join(format!("tampered.{extension}"));
        step(&format!("开始写入改动 1 字节的副本 {}", copy.display()));
        let mut bytes = std::fs::read(path).map_err(|cause| cause.to_string())?;
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xFF;
        std::fs::write(&copy, bytes).map_err(|cause| cause.to_string())?;
        step("副本已写入，开始校验（Windows 签名校验可能较慢，请等待结果）");
        let started = std::time::Instant::now();
        let verdict = pkg::verify_file(&copy, expect, &pkg::WindowsTrust);
        step(&format!(
            "校验结束，用时 {:.1}s",
            started.elapsed().as_secs_f64()
        ));
        match verdict {
            Ok(_) => Err("改动后的副本仍然通过了校验".to_string()),
            Err(rejection) => Ok(rejection.to_string()),
        }
    })();
    step("开始删除临时副本");
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => step("临时副本已删除"),
        Err(cause) => step(&format!(
            "临时副本未能删除（{cause}），请手动删除 {}",
            dir.display()
        )),
    }
    result
}

#[cfg(not(windows))]
fn main() {
    eprintln!("verify_official_msix uses Windows' signature check and only runs on Windows.");
}
