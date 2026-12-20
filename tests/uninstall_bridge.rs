use codex_windows_cn::bridge::{
    uninstall_confirmation, uninstall_event_from_msg, uninstall_status_for_root, UninstallEvent,
    UninstallEventKind, UninstallStatusKind,
};
use codex_windows_cn::cleanup::{CleanupReport, SelfDeleteOutcome};
use codex_windows_cn::config::AppRuntime;
use codex_windows_cn::registry::EntryOwner;
use codex_windows_cn::uninstall::{LauncherRemoval, UninstallMsg, UninstallSummary};
use std::path::{Path, PathBuf};

#[test]
fn uninstall_confirmation_explains_deleted_and_preserved_data() {
    let confirmation = uninstall_confirmation(
        Path::new(r"C:\Users\tester\AppData\Local\Codex"),
        AppRuntime::Portable,
        &EntryOwner::This,
    );

    assert_eq!(confirmation.title, "确认卸载 Codex Windows 中文助手");
    assert_eq!(confirmation.root, r"C:\Users\tester\AppData\Local\Codex");
    assert!(confirmation
        .delete_items
        .contains(&"已安装的桌面应用版本".into()));
    assert!(confirmation.delete_items.contains(&"下载缓存".into()));
    assert!(confirmation.delete_items.contains(&"启动器配置".into()));
    assert!(confirmation
        .delete_items
        .contains(&"开始菜单和桌面快捷方式".into()));
    assert!(confirmation
        .preserve_items
        .contains(&"Codex/ChatGPT 登录数据".into()));
    assert!(confirmation
        .preserve_items
        .contains(&"日志和诊断信息".into()));
    // The portable confirmation stays as it was; it does not talk about the
    // other installation method.
    assert!(!confirmation
        .preserve_items
        .iter()
        .chain(&confirmation.delete_items)
        .any(|item| item.contains("官方")));
}

#[test]
fn official_uninstall_keeps_the_windows_package() {
    let confirmation = uninstall_confirmation(
        Path::new(r"C:\Users\tester\AppData\Local\Programs\CodexWindowsCN"),
        AppRuntime::Official,
        &EntryOwner::This,
    );
    assert!(confirmation
        .preserve_items
        .iter()
        .any(|item| item.starts_with("Windows 中的官方应用")));
    assert!(!confirmation
        .delete_items
        .iter()
        .any(|item| item.contains("版本") || item.contains("下载")));
}

#[test]
fn uninstall_confirmation_lists_only_an_entry_that_points_here() {
    let root = Path::new(r"C:\Users\tester\AppData\Local\Temp\assistant-copy");
    for runtime in [AppRuntime::Portable, AppRuntime::Official] {
        let owned = uninstall_confirmation(root, runtime, &EntryOwner::This);
        assert!(owned
            .delete_items
            .iter()
            .any(|item| item.contains("卸载入口")));

        // Another install (for example E:\Develop\codex) wrote the entry.
        let foreign = uninstall_confirmation(
            root,
            runtime,
            &EntryOwner::Other(r"E:\Develop\codex".into()),
        );
        assert!(!foreign
            .delete_items
            .iter()
            .any(|item| item.contains("卸载入口")));
        assert!(foreign
            .preserve_items
            .contains(&"另一套安装的 Windows 卸载入口".into()));

        let missing = uninstall_confirmation(root, runtime, &EntryOwner::Missing);
        assert!(!missing
            .delete_items
            .iter()
            .chain(&missing.preserve_items)
            .any(|item| item.contains("卸载入口")));
    }
}

#[test]
fn official_root_is_ready_without_versions() {
    let root = TestRoot::new("uninstall-official-ready");
    root.write_signature("official");
    let status = uninstall_status_for_root(root.path());
    assert_eq!(
        status.kind,
        UninstallStatusKind::Ready,
        "{}",
        status.message
    );
}

#[test]
fn official_root_with_a_versions_folder_is_refused() {
    let root = TestRoot::new("uninstall-official-versions");
    root.write_signature("official");
    std::fs::create_dir_all(root.path().join("versions/1.0.0")).unwrap();
    let status = uninstall_status_for_root(root.path());
    assert_eq!(status.kind, UninstallStatusKind::Blocked);
}

#[test]
fn portable_root_still_requires_versions() {
    let root = TestRoot::new("uninstall-portable-signature");
    root.write_signature("portable");
    assert_eq!(
        uninstall_status_for_root(root.path()).kind,
        UninstallStatusKind::Blocked
    );
    std::fs::create_dir_all(root.path().join("versions")).unwrap();
    assert_eq!(
        uninstall_status_for_root(root.path()).kind,
        UninstallStatusKind::Ready
    );
}

#[test]
fn unreadable_config_blocks_uninstall() {
    let root = TestRoot::new("uninstall-bad-config");
    std::fs::write(root.path().join("updater.json"), b"{not json").unwrap();
    std::fs::write(root.path().join("codex-launcher.exe"), b"exe").unwrap();
    std::fs::create_dir_all(root.path().join("versions")).unwrap();
    assert_eq!(
        uninstall_status_for_root(root.path()).kind,
        UninstallStatusKind::Blocked
    );
}

#[test]
fn uninstall_status_rejects_a_directory_without_the_install_signature() {
    let root = TestRoot::new("uninstall-missing-signature");

    let status = uninstall_status_for_root(root.path());

    assert_eq!(status.kind, UninstallStatusKind::Blocked);
    assert_eq!(status.title, "无法卸载");
    assert!(status.message.contains("拒绝卸载"));
}

fn summary_for(report: &CleanupReport) -> UninstallSummary {
    let root = Path::new(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN");
    UninstallSummary::from_report(
        report,
        root,
        &root.join("codex-launcher.exe"),
        r"C:\Temp\codex-uninstall.log".into(),
    )
}

/// The temporary copy a hand-off creates; a user name with spaces, Chinese
/// characters and `%` must come through unchanged.
fn handoff_copy() -> PathBuf {
    PathBuf::from(r"C:\Users\张 三 100%\AppData\Local\Temp")
        .join("codex-windows-cn-uninstall-42-7-0.exe")
}

fn handed_off() -> SelfDeleteOutcome {
    SelfDeleteOutcome::HandedOff {
        copy: handoff_copy(),
    }
}

fn report_with(self_delete: SelfDeleteOutcome) -> CleanupReport {
    let mut report = CleanupReport::new();
    report.self_delete = self_delete;
    report
}

#[test]
fn uninstall_worker_messages_are_reported_as_chinese_events() {
    let summary = summary_for(&report_with(SelfDeleteOutcome::PosixUnlinked));
    assert!(summary.is_complete());
    let event = uninstall_event_from_msg(UninstallMsg::Done(summary));

    assert_eq!(
        event,
        UninstallEvent {
            kind: UninstallEventKind::Done,
            title: "卸载完成".into(),
            detail: "卸载日志：C:\\Temp\\codex-uninstall.log".into(),
            progress: Some(1.0),
            log_path: Some(r"C:\Temp\codex-uninstall.log".into()),
            message: None,
        }
    );
}

#[test]
fn launcher_removed_after_exit_is_not_reported_as_already_gone() {
    // Non-elevated uninstall: POSIX delete of the running exe fails and the
    // reboot queue needs admin, so the exe is handed to a temporary copy
    // that can only try once the window is closed. Pending, not deleted.
    let summary = summary_for(&report_with(handed_off()));
    let exe = PathBuf::from(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN")
        .join("codex-launcher.exe");
    assert_eq!(summary.launcher, LauncherRemoval::AfterExit);
    assert_eq!(summary.launcher_path, exe);
    assert_eq!(summary.cleanup_copy, Some(handoff_copy()));
    assert!(!summary.is_complete());
    assert!(summary.leftovers.is_empty());

    let event = uninstall_event_from_msg(UninstallMsg::Done(summary));
    assert_eq!(event.kind, UninstallEventKind::Done);
    assert_eq!(event.title, "已卸载，助手程序尚未删除");
    let message = event.message.expect("message");
    assert!(message.contains("暂未删除"));
    assert!(message.contains(&exe.display().to_string()));
    assert!(message.contains("关闭此窗口后会尝试删除"));
    assert!(message.contains("届时为空才会删除"));
    assert!(message.contains("请手动删除"));
    assert!(!message.contains("自动删除"));
    // The temporary copy stays after it finishes (Windows cannot delete a
    // running exe and nothing runs after it), so it is named as a file to
    // delete by hand, never promised to disappear.
    assert!(message.contains(&handoff_copy().display().to_string()));
    assert!(message.contains("它完成后仍会留在"));
    assert!(message.contains("手动删除这个文件"));
    assert!(!message.contains("由 Windows 删除"));
    assert!(message.contains("卸载日志："));
}

#[test]
fn handed_off_launcher_next_to_kept_files_only_mentions_the_exe() {
    let mut report = report_with(handed_off());
    let root = PathBuf::from(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN");
    report
        .kept
        .push((root, "folder still contains other files".into()));
    let summary = summary_for(&report);
    assert!(summary.folder_kept);
    let message = uninstall_event_from_msg(UninstallMsg::Done(summary))
        .message
        .expect("message");
    assert!(message.contains("关闭此窗口后会尝试删除这个文件。"));
    assert!(!message.contains("届时为空"));
    assert!(message.contains("中还有其他文件，已保留"));
}

#[test]
fn restart_delete_reports_the_renamed_launcher() {
    let root = PathBuf::from(r"C:\Program Files\CodexWindowsCN");
    let queued = root.join("codex-launcher.exe.42-7.pending-delete");
    let summary = summary_for(&report_with(SelfDeleteOutcome::ScheduledForReboot(
        queued.clone(),
    )));
    assert_eq!(summary.launcher, LauncherRemoval::AfterReboot);
    assert_eq!(summary.launcher_path, queued);
    assert!(!summary.is_complete());
    let event = uninstall_event_from_msg(UninstallMsg::Done(summary));
    assert_eq!(event.title, "已卸载，重启后删除助手程序");
    let message = event.message.expect("message");
    assert!(message.contains(&queued.display().to_string()));
    assert!(message.contains("重启后删除"));
}

#[test]
fn launcher_left_under_its_renamed_name_is_listed_there() {
    let root = PathBuf::from(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN");
    let renamed = root.join("codex-launcher.exe.42-7.pending-delete");
    let summary = summary_for(&report_with(SelfDeleteOutcome::LeftBehind {
        path: renamed.clone(),
        reason: "MoveFileExW: 拒绝访问。 (0x80070005)".into(),
    }));
    assert_eq!(summary.launcher, LauncherRemoval::LeftBehind);
    assert_eq!(summary.leftovers, vec![renamed]);
}

#[test]
fn launcher_that_could_not_be_removed_is_an_incomplete_uninstall() {
    // The reported field failure: Self-delete LeftBehind, root not empty.
    let mut report = report_with(SelfDeleteOutcome::LeftBehind {
        path: PathBuf::new(),
        reason: "hand-off failed; reboot-delete skipped or failed: needs administrator rights"
            .into(),
    });
    let root = PathBuf::from(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN");
    report.deleted.push(root.join("updater.json"));
    report.skipped.push((
        root.clone(),
        "root rmdir: 目录不是空的。 (os error 145)".into(),
    ));

    let summary = summary_for(&report);
    assert_eq!(summary.launcher, LauncherRemoval::LeftBehind);
    assert_eq!(summary.leftovers, vec![root.join("codex-launcher.exe")]);
    assert!(summary.folder_kept);

    let event = uninstall_event_from_msg(UninstallMsg::Done(summary));
    assert_eq!(event.kind, UninstallEventKind::Error);
    assert_eq!(event.title, "卸载未完全完成");
    let message = event.message.expect("message");
    assert!(message.contains("请关闭中文助手后手动删除"));
    assert!(message.contains(&root.join("codex-launcher.exe").display().to_string()));
}

#[test]
fn files_that_failed_to_delete_are_listed_even_when_the_launcher_is_gone() {
    let mut report = report_with(SelfDeleteOutcome::PosixUnlinked);
    let locked = PathBuf::from(r"C:\Codex\versions\26.1.0.0\resources\app.asar");
    report.skipped.push((locked.clone(), "os error 32".into()));
    let summary = summary_for(&report);
    assert_eq!(summary.leftovers, vec![locked]);
    let event = uninstall_event_from_msg(UninstallMsg::Done(summary));
    assert_eq!(event.kind, UninstallEventKind::Error);
}

#[test]
fn a_folder_with_foreign_files_is_kept_without_calling_it_a_failure() {
    let mut report = report_with(SelfDeleteOutcome::PosixUnlinked);
    let root = PathBuf::from(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN");
    report
        .kept
        .push((root.clone(), "folder still contains other files".into()));
    let summary = summary_for(&report);
    assert!(summary.is_complete());
    assert!(summary.folder_kept);
    let event = uninstall_event_from_msg(UninstallMsg::Done(summary));
    assert_eq!(event.kind, UninstallEventKind::Done);
    assert_eq!(event.title, "卸载完成");
    assert!(event
        .message
        .expect("note")
        .contains("中还有其他文件，已保留"));
}

#[test]
fn elevated_uninstall_summary_survives_the_result_file() {
    // Elevated uninstalls use the restart queue (no hand-off copy) or leave
    // the launcher behind; both come back through the result file.
    for outcome in [
        SelfDeleteOutcome::LeftBehind {
            path: PathBuf::from(r"C:\Program Files\CodexWindowsCN\codex-launcher.exe"),
            reason: "rename failed".into(),
        },
        SelfDeleteOutcome::ScheduledForReboot(PathBuf::from(
            r"C:\Program Files\CodexWindowsCN\codex-launcher.exe.1-2.pending-delete",
        )),
    ] {
        let summary = summary_for(&report_with(outcome));
        let raw = serde_json::to_string(&summary).unwrap();
        assert_eq!(
            serde_json::from_str::<UninstallSummary>(&raw).unwrap(),
            summary
        );
    }
}

#[test]
fn result_file_from_an_older_helper_still_reads() {
    let raw = r#"{"log_path":"","folder":"C:\\Codex","launcher":"after_exit","folder_kept":false,"leftovers":[]}"#;
    let summary = serde_json::from_str::<UninstallSummary>(raw).unwrap();
    assert_eq!(summary.launcher, LauncherRemoval::AfterExit);
    assert_eq!(summary.cleanup_copy, None);
    // Falls back to the launcher inside the folder in the message.
    let message = uninstall_event_from_msg(UninstallMsg::Done(summary))
        .message
        .expect("message");
    assert!(message.contains("codex-launcher.exe"));
}

#[test]
fn self_delete_never_goes_through_a_shell_or_a_path_loop() {
    let source = include_str!("../src/cleanup.rs");
    for banned in [
        "cmd.exe",
        "raw_arg",
        "Command::new",
        "for /l",
        "ping -n",
        "del /f",
    ] {
        assert!(
            !source.contains(banned),
            "cleanup.rs must not contain {banned:?}"
        );
    }
}

#[test]
fn hand_off_never_searches_the_temp_folder_for_files_to_delete() {
    // Only the copy this uninstall created is removed (by its own
    // delete-on-close handle); other files in %TEMP% are never listed.
    let source = include_str!("../src/cleanup.rs");
    let handoff = &source[source.find("mod handoff").expect("hand-off module")..];
    assert!(
        !handoff.contains("read_dir"),
        "the hand-off must not list folders"
    );
    assert!(
        !handoff.contains("sweep"),
        "the hand-off must not sweep %TEMP%"
    );
}

#[test]
fn uninstall_without_a_hand_off_names_no_cleanup_copy() {
    for outcome in [
        SelfDeleteOutcome::PosixUnlinked,
        SelfDeleteOutcome::ScheduledForReboot(PathBuf::from(r"C:\Codex\x.pending-delete")),
        SelfDeleteOutcome::LeftBehind {
            path: PathBuf::from(r"C:\Codex\codex-launcher.exe"),
            reason: "needs administrator rights".into(),
        },
    ] {
        let summary = summary_for(&report_with(outcome));
        assert_eq!(summary.cleanup_copy, None);
        let raw = serde_json::to_string(&summary).unwrap();
        assert!(!raw.contains("cleanup_copy"));
        if let Some(message) = uninstall_event_from_msg(UninstallMsg::Done(summary)).message {
            assert!(!message.contains("临时副本"));
        }
    }
}

#[test]
fn uninstall_elevation_phase_is_reported_in_chinese() {
    let event = uninstall_event_from_msg(UninstallMsg::Phase {
        phase: "Elevating".into(),
        detail: "请在 Windows 提示中允许管理员权限。".into(),
    });

    assert_eq!(event.kind, UninstallEventKind::Phase);
    assert_eq!(event.title, "正在请求管理员权限");
    assert_eq!(event.detail, "请在 Windows 提示中允许管理员权限。");
}

struct TestRoot {
    path: PathBuf,
}

impl TestRoot {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("codex-windows-cn-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create test root");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_signature(&self, runtime: &str) {
        let config =
            format!(r#"{{"install_mode":"user","runtime":"{runtime}","current_version":"1.0.0"}}"#);
        std::fs::write(self.path.join("updater.json"), config).expect("write config");
        std::fs::write(self.path.join("codex-launcher.exe"), b"exe").expect("write launcher");
    }
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
