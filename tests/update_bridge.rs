use codex_windows_cn::bridge::{
    apply_update_action, install_event_from_msg, official_update_status_from_decision,
    update_event_from_msg, update_status_from_decision, UpdateAction, UpdateEvent, UpdateEventKind,
    UpdateStatusKind,
};
use codex_windows_cn::config::{Config, InstallMode, UpdatePolicy};
use codex_windows_cn::installer::InstallMsg;
use codex_windows_cn::store::Fetcher;
use codex_windows_cn::updater::{decision_from_lookup, UpdateDecision};

#[test]
fn update_available_decision_becomes_chinese_status_with_user_actions() {
    let status = update_status_from_decision(UpdateDecision::Available {
        current: "1.0.0".into(),
        latest: "1.2.0".into(),
        product_name: "ChatGPT".into(),
    });

    assert_eq!(status.kind, UpdateStatusKind::Available);
    assert_eq!(status.title, "发现 ChatGPT 新版本");
    assert_eq!(status.message, "当前版本 1.0.0，可更新到 1.2.0");
    assert_eq!(status.current_version.as_deref(), Some("1.0.0"));
    assert_eq!(status.latest_version.as_deref(), Some("1.2.0"));
    assert_eq!(status.product_name.as_deref(), Some("ChatGPT"));
    assert_eq!(
        status.actions,
        vec![
            UpdateAction::UpdateNow,
            UpdateAction::NotNow,
            UpdateAction::SkipThisVersion,
            UpdateAction::SnoozeOneDay,
            UpdateAction::SnoozeSevenDays,
            UpdateAction::Never,
        ]
    );
}

#[test]
fn portable_update_skip_reasons_do_not_expose_config_keys() {
    for reason in [
        "update_policy = never",
        "within cooldown",
        "suppressed for ~1d",
        "version 123 skipped by user",
    ] {
        let status = update_status_from_decision(UpdateDecision::Skipped {
            reason: reason.into(),
        });
        assert!(!status.message.is_ascii());
        assert!(!status.message.contains("启动器"));
    }
}

#[test]
fn update_error_decision_becomes_non_blocking_chinese_status() {
    let status = update_status_from_decision(UpdateDecision::Error("network failed".into()));

    assert_eq!(status.kind, UpdateStatusKind::Error);
    assert_eq!(status.title, "检查更新失败");
    assert_eq!(status.message, "network failed");
    assert!(status.actions.is_empty());
}

/// A failed lookup on Microsoft's servers, through the same steps as the
/// real check: lookup result, decision, then the portable or official status.
fn failed_lookup(chain: &str) -> UpdateDecision {
    decision_from_lookup(&test_config(), Err(anyhow::anyhow!(chain.to_string())))
}

#[test]
fn microsoft_check_failures_name_the_cause_without_urls_or_the_raw_chain() {
    let cases = [
        // Unreachable proxy (official overview, 0.1.25 retest).
        (
            "DisplayCatalog lookup failed: error sending request for url (https://displaycatalog.mp.microsoft.com/v7.0/products/9PLM9XGG6VKS?market=US&languages=en-US): client error (Connect): tunnel error: failed to create underlying connection: tcp connect error: 由于目标计算机积极拒绝，无法连接。 (os error 10061)",
            "无法连接代理服务器（错误 10061）",
        ),
        // First check timing out (portable overview, retest).
        (
            "FE3 GetCookie failed: error sending request for url (https://fe3.delivery.mp.microsoft.com/ClientWebService/client.asmx): client error (Connect): operation timed out",
            "连接微软服务器超时",
        ),
    ];
    for (chain, reason) in cases {
        let expected = format!("暂时无法从微软服务器获取版本信息，不影响启动：{reason}");
        let decision = failed_lookup(chain);
        let portable = update_status_from_decision(decision.clone());
        let official = official_update_status_from_decision(decision);
        for status in [&portable, &official] {
            assert_eq!(status.kind, UpdateStatusKind::Error);
            assert_eq!(status.title, "检查更新失败");
            assert_eq!(status.message, expected);
            assert!(status.actions.is_empty());
            for raw in [
                "http",
                "microsoft.com",
                "failed",
                "error sending",
                "client error",
            ] {
                assert!(!status.message.contains(raw), "{}", status.message);
            }
        }
    }
}

#[test]
fn official_status_shows_other_errors_as_worded_without_describing_them_again() {
    // Already Chinese, not from Microsoft's servers: kept word for word.
    let local = "无法确认官方安装的版本：读取注册信息失败";
    let status = official_update_status_from_decision(UpdateDecision::Error(local.into()));
    assert_eq!(status.message, local);

    let unavailable = official_update_status_from_decision(UpdateDecision::Unavailable {
        current: "26.1215.4371.0".into(),
        latest: "26.1215.5372.0".into(),
        observed: "26.1215.4371.0".into(),
        product_name: "Codex".into(),
    });
    assert_eq!(
        unavailable.message,
        "此前发现版本 26.1215.5372.0，本次仅获取到 26.1215.4371.0，请稍后重新检查。"
    );
}

#[test]
fn update_worker_messages_are_reported_as_chinese_events() {
    let event = update_event_from_msg(InstallMsg::Done {
        version: "1.2.0".into(),
    });

    assert_eq!(
        event,
        UpdateEvent {
            kind: UpdateEventKind::Done,
            title: "更新完成".into(),
            detail: "已更新便携版到 1.2.0".into(),
            progress: Some(1.0),
            version: Some("1.2.0".into()),
            message: None,
        }
    );
}

#[test]
fn download_failures_show_chinese_reasons_and_preserve_details_for_install_and_update() {
    let cases = [
        (
            "读取安装包失败（已下载 7 字节）: request or response body error: error reading a body from connection: end of file before message length reached",
            "下载过程中网络连接中断，请检查网络后重试。",
        ),
        (
            "FE3 GetCookie failed: error decoding response body: error reading a body from connection: end of file before message length reached",
            "下载过程中网络连接中断，请检查网络后重试。",
        ),
        (
            "error sending request for url (https://example.invalid): client error (SendRequest): connection closed before message completed",
            "下载过程中网络连接中断，请检查网络后重试。",
        ),
        (
            "FE3 GetCookie failed: error sending request for url (https://example.invalid): operation timed out",
            "下载超时，请检查网络后重试。",
        ),
        (
            "error sending request for url (https://example.invalid): client error (Connect): dns error",
            "无法连接下载服务器，请检查网络后重试。",
        ),
        (
            "error sending request for url (https://example.invalid): invalid peer certificate: UnknownIssuer",
            "下载连接的证书验证失败，请检查网络环境后重试。",
        ),
        (
            "FE3 SyncUpdates failed: HTTP status server error (503 Service Unavailable)",
            "下载服务器返回错误，请稍后重试。",
        ),
        (
            "winget download failed (exit Some(-1978335114))\n--- stdout ---\nAuthentication required",
            "winget 下载失败，请查看错误详情后重试。",
        ),
    ];
    for (raw, summary) in cases {
        let install = install_event_from_msg(InstallMsg::Error(raw.into()));
        let update = update_event_from_msg(InstallMsg::Error(raw.into()));
        assert_eq!(install.message.as_deref(), Some(summary), "install: {raw}");
        assert_eq!(update.message.as_deref(), Some(summary), "update: {raw}");
        assert_eq!(install.detail, raw);
        assert_eq!(update.detail, raw);
    }
}

#[test]
fn non_network_failures_keep_their_original_reason() {
    for raw in [
        "安装已取消",
        "写入安装包失败：磁盘空间不足",
        "creating install root: Access is denied.",
        r"removing old D:\Codex\versions\2.0: Access is denied. (os error 5)",
        r"rename D:\Codex\versions\2.0.partial -> D:\Codex\versions\2.0: File not found. (os error 2)",
        "DisplayCatalog lookup failed: error decoding response body: expected value at line 1 column 1",
    ] {
        let install = install_event_from_msg(InstallMsg::Error(raw.into()));
        let update = update_event_from_msg(InstallMsg::Error(raw.into()));
        assert_eq!(install.message.as_deref(), Some(raw));
        assert_eq!(update.message.as_deref(), Some(raw));
    }
}

#[test]
fn blocked_version_rename_shows_recovery_steps_and_keeps_copyable_details() {
    for raw in [
        r"rename D:\Program Files\Codex\versions\2.0.partial -> D:\Program Files\Codex\versions\2.0: 拒绝访问。 (os error 5)",
        r"系统更新失败：rename C:\Codex\versions\2.0.partial -> C:\Codex\versions\2.0: The process cannot access the file. (os error 32)",
    ] {
        let install = install_event_from_msg(InstallMsg::Error(raw.into()));
        let update = update_event_from_msg(InstallMsg::Error(raw.into()));
        let expected = "安装包已解压，但 Windows 无法重命名版本目录。请关闭正在使用该目录的程序后重试。若仍失败，请检查安装目录的修改权限。";
        assert_eq!(install.message.as_deref(), Some(expected));
        assert_eq!(update.message.as_deref(), Some(expected));
        assert_eq!(install.detail, raw);
        assert_eq!(update.detail, raw);
    }
}

#[test]
fn update_defer_action_preserves_existing_config_semantics() {
    let mut cfg = test_config();

    apply_update_action(&mut cfg, UpdateAction::SkipThisVersion, "1.2.0");

    assert_eq!(cfg.skipped_version.as_deref(), Some("1.2.0"));
    assert_eq!(cfg.known_latest.as_deref(), Some("1.2.0"));
    assert_eq!(cfg.update_policy, UpdatePolicy::Daily);
}

fn test_config() -> Config {
    Config {
        install_mode: InstallMode::User,
        runtime: codex_windows_cn::config::AppRuntime::Portable,
        current_version: "1.0.0".into(),
        update_policy: UpdatePolicy::Daily,
        last_check_unix: None,
        last_launcher_check_unix: None,
        suppress_until_unix: None,
        known_latest: None,
        skipped_version: None,
        keep_versions: 2,
        keep_all_versions: false,
        fetcher: Fetcher::Direct,
        use_current_junction: true,
        register_uninstall: true,
        known_latest_launcher: None,
        skipped_launcher_version: None,
        launcher_suppress_until_unix: None,
    }
}
