//! Check on a real machine how the assistant hands a package to App
//! Installer, using the assistant's own code. Never installs: it does not
//! call the package manager, the administrator helper or the Store, and
//! writes nothing to the registry.
//!
//! ```powershell
//! # Read-only: verify the file, show App Installer's file type registration
//! # and the programs of the official installation that are running now.
//! cargo run --example open_app_installer -- "D:\pkgs\OpenAI.Codex_26.1215.8310.0_x64__2p2nqsd0c76g0.msix"
//! # Also open Windows' confirmation page for the verified file, exactly as
//! # "用 Windows 安装窗口打开" does. Close it there to leave everything as is.
//! cargo run --example open_app_installer -- "D:\pkgs\…msix" --open
//! ```
//!
//! The file is verified like a download (product, publisher, architecture,
//! Microsoft signature) and must be newer than the version Windows has
//! registered, as in the assistant. Installing happens only if you confirm
//! in App Installer's own window.
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use codex_windows_cn::official_package::{self as pkg, Expectation};
    use codex_windows_cn::package_in_use;
    use std::path::PathBuf;

    let mut file: Option<PathBuf> = None;
    let mut open = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--open" {
            open = true;
        } else if file.is_none() {
            file = Some(PathBuf::from(arg));
        } else {
            anyhow::bail!("usage: open_app_installer PACKAGE.msix [--open]");
        }
    }
    let file =
        file.ok_or_else(|| anyhow::anyhow!("usage: open_app_installer PACKAGE.msix [--open]"))?;

    let installed = codex_windows_cn::package_runtime::detect().unwrap_or_else(|cause| {
        println!("读取 Windows 注册版本失败：{cause:#}");
        None
    });
    let registered = installed.as_ref().map(|package| package.version.clone());
    println!(
        "Windows 当前注册版本：{}",
        registered.as_deref().unwrap_or("未安装")
    );
    println!(
        "App Installer：{}",
        match pkg::app_installer_available() {
            Ok(true) => "可用".to_string(),
            Ok(false) => "不可用".to_string(),
            Err(cause) => format!("无法确认（{cause:#}）"),
        }
    );
    let extension = file
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    match pkg::app_installer_handler(&extension) {
        Some(handler) => println!(
            "{extension} 的 App Installer 注册：ProgID {}，使用 verb “{}”",
            handler.prog_id, handler.verb
        ),
        None => println!("{extension} 没有 App Installer 的打开或安装注册"),
    }

    let desktop = installed
        .as_ref()
        .map(|package| package.desktop_programs())
        .unwrap_or_default();
    let context = package_in_use::Context {
        product: installed
            .as_ref()
            .map_or("ChatGPT", |package| package.app_kind.display_name()),
        main_app: installed
            .as_ref()
            .and_then(|package| package.aumid.split_once('!'))
            .map(|(_, app)| app),
        desktop: &desktop,
    };
    let running = package_in_use::running_apps(&pkg::session_processes(), &context);
    if running.is_empty() {
        println!("当前会话中没有带官方安装身份的进程");
    } else {
        println!("当前会话中带官方安装身份的进程（只有它们会妨碍更新）：");
        for app in &running {
            println!("  · {}", package_in_use::describe(app, &context));
        }
    }

    println!("\n== {}", file.display());
    let expect = Expectation {
        registered: registered.as_deref(),
        architectures: pkg::platform_architectures(),
    };
    let verified = match pkg::verify_file(&file, &expect, &pkg::WindowsTrust) {
        Ok(verified) => verified,
        Err(rejection) => anyhow::bail!("校验未通过，不会打开：{rejection}"),
    };
    println!(
        "校验通过：{} {} {}，签名证书 {}，SHA-256 {}",
        pkg::PACKAGE_NAME,
        verified.version,
        verified.architecture,
        verified.signer,
        verified.sha256
    );
    if !open {
        println!("\n只做了检查。加 --open 会打开 Windows 的安装确认页（不会自动安装）。");
        return Ok(());
    }
    match pkg::launch_app_installer(&file) {
        Ok(()) => println!(
            "\n已交给 Windows 用 App Installer 打开。请在确认页核对发布者和版本；不想安装就关闭那个窗口。"
        ),
        Err(error) => {
            let code = error.code().0 as u32;
            let block = pkg::classify_install_error(code);
            anyhow::bail!(
                "{}（{}）",
                pkg::install_block_message(block, code),
                error.message()
            );
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "open_app_installer uses Windows' shell and signature check and only runs on Windows."
    );
}
