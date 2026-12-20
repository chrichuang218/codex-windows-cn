use codex_windows_cn::bridge::{
    install_event_for_root, install_event_from_msg, install_options_from_request,
    installer_defaults, BridgeFetcher, BridgeInstallMode, InstallEvent, InstallEventKind,
    InstallRequest,
};
use codex_windows_cn::installer::{check_portable_root, InstallMsg};
use codex_windows_cn::{config::InstallMode, store::Fetcher};
use std::path::{Path, PathBuf};

#[test]
fn installer_defaults_offer_a_recommended_user_install_path() {
    let defaults = installer_defaults();

    assert_eq!(defaults.recommended_mode, BridgeInstallMode::User);
    assert_eq!(defaults.recommended_fetcher, BridgeFetcher::Direct);
    assert_eq!(
        defaults
            .modes
            .iter()
            .map(|mode| mode.mode)
            .collect::<Vec<_>>(),
        vec![
            BridgeInstallMode::Portable,
            BridgeInstallMode::User,
            BridgeInstallMode::System,
        ]
    );
    assert_eq!(
        defaults.fetchers,
        vec![
            BridgeFetcher::Direct,
            BridgeFetcher::Winget,
            BridgeFetcher::LocalFile,
        ]
    );

    let user_mode = defaults
        .modes
        .iter()
        .find(|mode| mode.mode == BridgeInstallMode::User)
        .expect("user install mode should be available");
    assert_eq!(user_mode.label, "当前用户");
    assert!(user_mode.default_root.ends_with(r"\Codex"));
    assert!(user_mode.create_shortcut);
    assert!(user_mode.create_desktop_shortcut);
    assert!(!user_mode.create_assistant_desktop_shortcut);
    assert!(user_mode.register_uninstall);
    assert_eq!(user_mode.keep_versions, 5);
    assert!(!user_mode.keep_all_versions);
    assert!(user_mode.use_current_junction);

    let portable_mode = defaults
        .modes
        .iter()
        .find(|mode| mode.mode == BridgeInstallMode::Portable)
        .expect("portable install mode should be available");
    assert_eq!(portable_mode.label, "自选文件夹");
    assert!(!portable_mode.create_shortcut);
    assert!(!portable_mode.create_desktop_shortcut);
    assert!(!portable_mode.create_assistant_desktop_shortcut);
    assert!(!portable_mode.register_uninstall);
}

#[test]
fn install_request_builds_installer_options_without_touching_disk() {
    let request = InstallRequest {
        mode: BridgeInstallMode::User,
        root: r"C:\Users\tester\AppData\Local\Codex".into(),
        create_shortcut: true,
        create_desktop_shortcut: true,
        create_assistant_desktop_shortcut: true,
        register_uninstall: true,
        keep_versions: 2,
        keep_all_versions: false,
        fetcher: BridgeFetcher::Direct,
        use_current_junction: true,
        local_msix: None,
    };

    let options = install_options_from_request(request).expect("valid install request");

    assert_eq!(options.mode, InstallMode::User);
    assert_eq!(
        options.root,
        PathBuf::from(r"C:\Users\tester\AppData\Local\Codex")
    );
    assert!(options.create_shortcut);
    assert!(options.create_desktop_shortcut);
    assert!(options.create_assistant_desktop_shortcut);
    assert!(options.register_uninstall);
    assert_eq!(options.keep_versions, 2);
    assert_eq!(options.fetcher, Fetcher::Direct);
    assert!(options.use_current_junction);
    assert!(options.local_msix.is_none());
}

#[test]
fn local_msix_install_requires_and_passes_the_selected_file() {
    let request = |local_msix: Option<&str>| InstallRequest {
        mode: BridgeInstallMode::Portable,
        root: r"D:\Codex".into(),
        create_shortcut: false,
        create_desktop_shortcut: false,
        create_assistant_desktop_shortcut: false,
        register_uninstall: false,
        keep_versions: 3,
        keep_all_versions: false,
        fetcher: BridgeFetcher::LocalFile,
        use_current_junction: true,
        local_msix: local_msix.map(Into::into),
    };

    for missing in [None, Some(""), Some("   ")] {
        assert_eq!(
            install_options_from_request(request(missing))
                .err()
                .as_deref(),
            Some("使用本地 MSIX 时需要选择文件")
        );
    }
    let path = r"D:\Downloads\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix";
    let options = install_options_from_request(request(Some(path))).expect("local file");
    assert_eq!(options.fetcher, Fetcher::LocalFile);
    assert_eq!(options.local_msix, Some(PathBuf::from(path)));
}

#[test]
fn local_msix_failures_are_explained_in_chinese() {
    let cases = [
        (
            r"MSIX file does not exist: D:\Downloads\missing.msix",
            "找不到所选的本地 MSIX 文件，请重新选择。",
        ),
        (
            r"file is not an .msix or .msixbundle: D:\Downloads\setup.exe",
            "所选文件不是 .msix 或 .msixbundle 安装包，请重新选择。",
        ),
        (
            "filename doesn't look like a Store MSIX moniker (expected 'Publisher.App_version_arch__id'): D:\\x.msix",
            "无法从文件名识别版本。请保留 Microsoft Store 原始文件名，例如 OpenAI.Codex_26.422.2437.0_x64__2p2nqsd0c76g0.msix。",
        ),
    ];
    for (raw, summary) in cases {
        let event = install_event_from_msg(InstallMsg::Error(raw.into()));
        assert_eq!(event.title, "安装失败");
        assert_eq!(event.message.as_deref(), Some(summary), "{raw}");
        assert_eq!(event.detail, raw);
    }
}

#[test]
fn install_worker_messages_are_reported_as_chinese_events() {
    let event = install_event_from_msg(InstallMsg::Phase {
        phase: "Downloading".into(),
        detail: "via Direct".into(),
    });

    assert_eq!(
        event,
        InstallEvent {
            kind: InstallEventKind::Phase,
            title: "正在下载".into(),
            detail: "通过直连 Microsoft Store".into(),
            progress: None,
            version: None,
            message: None,
            product_name: None,
        }
    );
}

#[test]
fn install_done_does_not_assume_the_downloaded_product_name() {
    let event = install_event_from_msg(InstallMsg::Done {
        version: "26.707.3748.0".into(),
    });

    assert_eq!(event.title, "安装完成");
    assert_eq!(event.detail, "已安装便携版 26.707.3748.0");
}

#[test]
fn install_progress_event_keeps_download_title_and_size_detail() {
    let event = install_event_from_msg(InstallMsg::ProgressDetail {
        phase: "Downloading".into(),
        detail: "538 / 639 MB".into(),
        progress: Some(0.842),
    });

    assert_eq!(
        event,
        InstallEvent {
            kind: InstallEventKind::Progress,
            title: "正在下载".into(),
            detail: "538 / 639 MB".into(),
            progress: Some(0.842),
            version: None,
            message: None,
            product_name: None,
        }
    );
}

#[test]
fn install_progress_event_keeps_extract_title_and_file_count() {
    let event = install_event_from_msg(InstallMsg::ProgressDetail {
        phase: "Extracting".into(),
        detail: "318 / 900 files".into(),
        progress: Some(0.353),
    });

    assert_eq!(
        event,
        InstallEvent {
            kind: InstallEventKind::Progress,
            title: "正在解压".into(),
            detail: "318 / 900 files".into(),
            progress: Some(0.353),
            version: None,
            message: None,
            product_name: None,
        }
    );
}

#[test]
fn install_progress_event_keeps_finalizing_title_and_detail() {
    let event = install_event_from_msg(InstallMsg::ProgressDetail {
        phase: "Finalizing".into(),
        detail: "正在写入启动器和配置。".into(),
        progress: None,
    });

    assert_eq!(
        event,
        InstallEvent {
            kind: InstallEventKind::Progress,
            title: "正在完成".into(),
            detail: "正在写入启动器和配置。".into(),
            progress: None,
            version: None,
            message: None,
            product_name: None,
        }
    );
}

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(name: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "codex-windows-cn-install-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn version_with(&self, version: &str, executables: &[&str]) {
        let dir = self.0.join("versions").join(version);
        std::fs::create_dir_all(&dir).unwrap();
        for exe in executables {
            std::fs::write(dir.join(exe), b"exe").unwrap();
        }
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn done_for(root: &Path, version: &str) -> InstallEvent {
    install_event_for_root(
        root,
        InstallMsg::Done {
            version: version.into(),
        },
    )
}

#[test]
fn finished_install_names_chatgpt_when_the_target_has_both_apps() {
    // Local package 26.1215.4371.0 ships ChatGPT.exe and Codex.exe.
    let root = TempRoot::new("both");
    root.version_with("26.1215.4371.0", &["ChatGPT.exe", "Codex.exe"]);
    let event = done_for(&root.0, "26.1215.4371.0");
    assert_eq!(event.kind, InstallEventKind::Done);
    assert_eq!(event.product_name.as_deref(), Some("ChatGPT"));
    assert_eq!(event.detail, "已安装 ChatGPT 便携版 26.1215.4371.0");
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["productName"], "ChatGPT");
}

#[test]
fn finished_install_names_codex_only_when_only_codex_is_there() {
    let root = TempRoot::new("codex");
    root.version_with("26.707.3748.0", &["Codex.exe"]);
    assert_eq!(
        done_for(&root.0, "26.707.3748.0").product_name.as_deref(),
        Some("Codex")
    );
}

#[test]
fn finished_install_reads_the_target_not_the_installer_folder() {
    // Nothing installed at the target: no guessed name, so the wizard does
    // not show the default "Codex" as if it were confirmed.
    let root = TempRoot::new("empty");
    let event = done_for(&root.0, "26.1215.4371.0");
    assert_eq!(event.product_name, None);
    assert!(serde_json::to_value(&event)
        .unwrap()
        .get("productName")
        .is_none());
    // Progress events are untouched.
    let progress = install_event_for_root(&root.0, InstallMsg::Progress(Some(0.5)));
    assert_eq!(progress.product_name, None);
}

#[test]
fn copying_a_local_package_is_not_called_downloading() {
    let event = install_event_from_msg(InstallMsg::ProgressDetail {
        phase: "Copying".into(),
        detail: "12 / 600 MB".into(),
        progress: Some(0.02),
    });
    assert_eq!(event.title, "正在复制本地安装包");
    assert!(!event.title.contains("下载"));
}

#[test]
fn portable_install_refuses_an_official_assistant_folder() {
    let root = TempRoot::new("official");
    let config = root.0.join("updater.json");
    std::fs::write(
        &config,
        r#"{"install_mode":"user","runtime":"official","current_version":"26.1215.4371.0"}"#,
    )
    .unwrap();
    std::fs::write(root.0.join("codex-launcher.exe"), b"official assistant").unwrap();

    let error = check_portable_root(&root.0).unwrap_err();
    assert!(format!("{error:#}").contains("官方方式的中文助手目录"));
    // Nothing in the folder was touched.
    assert_eq!(
        std::fs::read(root.0.join("codex-launcher.exe")).unwrap(),
        b"official assistant"
    );
    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .contains("official"));
}

#[test]
fn portable_install_may_reuse_a_portable_or_new_folder() {
    let root = TempRoot::new("portable");
    assert!(check_portable_root(&root.0.join("new")).is_ok());
    assert!(check_portable_root(&root.0).is_ok());
    std::fs::write(
        root.0.join("updater.json"),
        r#"{"install_mode":"user","runtime":"portable","current_version":"1.0.0"}"#,
    )
    .unwrap();
    assert!(check_portable_root(&root.0).is_ok());
}
