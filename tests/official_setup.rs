//! Official runtime setup, exercised in throwaway folders only. Every test
//! uses `OfficialSetupOptions::files_only`, so no shortcut, registry entry or
//! real assistant folder is written.
//!
//! On Windows, `cargo test --test official_setup -- --include-ignored` also
//! runs the check against the package registered for the current user.
use codex_windows_cn::config::{AppRuntime, Config, InstallMode, UpdatePolicy, CONFIG_FILENAME};
use codex_windows_cn::installer::{
    check_official_location, check_official_root, ensure_official_root_writable,
    official_assistant_root, resolve_official_root, setup_official, setup_official_with,
    suggest_official_root, InstallMsg, OfficialEntry, OfficialRootPolicy, OfficialSetupOptions,
    OFFICIAL_ROOT_DIR,
};
use std::path::{Path, PathBuf};

fn quiet(_: InstallMsg) -> anyhow::Result<()> {
    Ok(())
}

#[test]
fn official_setup_persists_the_choice_without_a_portable_tree() {
    let root = TestRoot::new("official-setup-fresh");
    let report = setup_official(
        &OfficialSetupOptions::files_only(root.path().to_path_buf()),
        "26.1215.4371.0",
        &quiet,
    )
    .expect("setup");

    assert_eq!(report.version, "26.1215.4371.0");
    assert!(report.kept.is_empty() && report.failed.is_empty());
    assert_eq!(report.note(), None);
    let cfg = Config::load(&root.path().join(CONFIG_FILENAME)).expect("config");
    assert_eq!(cfg.runtime, AppRuntime::Official);
    assert_eq!(cfg.install_mode, InstallMode::User);
    assert_eq!(cfg.current_version, "26.1215.4371.0");
    assert!(!cfg.use_current_junction);
    assert!(!cfg.register_uninstall);
    assert!(root.path().join("codex-launcher.exe").is_file());
    assert!(!root.path().join("versions").exists());
    assert!(!root.path().join("downloads").exists());
}

#[test]
fn rerunning_official_setup_keeps_update_preferences() {
    let root = TestRoot::new("official-setup-rerun");
    let options = OfficialSetupOptions::files_only(root.path().to_path_buf());
    setup_official(&options, "26.1215.4371.0", &quiet).expect("first setup");
    let path = root.path().join(CONFIG_FILENAME);
    let mut cfg = Config::load(&path).unwrap();
    cfg.update_policy = UpdatePolicy::Weekly;
    cfg.skipped_version = Some("26.1215.9999.0".into());
    cfg.save(&path).unwrap();

    setup_official(&options, "26.1215.5372.0", &quiet).expect("second setup");
    let cfg = Config::load(&path).unwrap();
    assert_eq!(cfg.update_policy, UpdatePolicy::Weekly);
    assert_eq!(cfg.skipped_version.as_deref(), Some("26.1215.9999.0"));
    assert_eq!(cfg.current_version, "26.1215.5372.0");
}

#[test]
fn official_setup_never_takes_over_a_portable_root() {
    let root = TestRoot::new("official-setup-portable");
    let portable = r#"{"install_mode":"user","current_version":"1.0.0"}"#;
    std::fs::write(root.path().join(CONFIG_FILENAME), portable).unwrap();

    let error = setup_official(
        &OfficialSetupOptions::files_only(root.path().to_path_buf()),
        "26.1215.4371.0",
        &quiet,
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("便携版"));
    assert_eq!(
        std::fs::read_to_string(root.path().join(CONFIG_FILENAME)).unwrap(),
        portable
    );
    assert!(!root.path().join("codex-launcher.exe").exists());
}

#[test]
fn official_setup_refuses_folders_with_versions_or_other_files() {
    let with_versions = TestRoot::new("official-setup-versions");
    std::fs::create_dir_all(with_versions.path().join("versions/1.0.0")).unwrap();
    assert!(check_official_root(with_versions.path()).is_err());

    let with_files = TestRoot::new("official-setup-foreign");
    std::fs::write(with_files.path().join("notes.txt"), b"user data").unwrap();
    assert!(setup_official(
        &OfficialSetupOptions::files_only(with_files.path().to_path_buf()),
        "26.1215.4371.0",
        &quiet,
    )
    .is_err());
    assert_eq!(
        std::fs::read(with_files.path().join("notes.txt")).unwrap(),
        b"user data"
    );
    assert!(!with_files.path().join(CONFIG_FILENAME).exists());

    let unreadable = TestRoot::new("official-setup-unreadable");
    std::fs::write(unreadable.path().join(CONFIG_FILENAME), b"{broken").unwrap();
    assert!(check_official_root(unreadable.path()).is_err());
}

#[test]
fn a_package_downloaded_before_setup_does_not_block_it() {
    // The installer downloads and verifies the package into the assistant
    // folder before Windows registers it and setup runs.
    let root = TestRoot::new("official-setup-packages");
    let packages = root
        .path()
        .join(codex_windows_cn::official_package::CACHE_DIR);
    std::fs::create_dir_all(&packages).unwrap();
    std::fs::write(
        packages.join("OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix"),
        b"package",
    )
    .unwrap();
    setup_official(
        &OfficialSetupOptions::files_only(root.path().to_path_buf()),
        "26.1215.5372.0",
        &quiet,
    )
    .expect("setup next to the package folder");
    assert!(packages.is_dir());
}

#[test]
fn a_launcher_named_file_without_an_official_setup_is_never_overwritten() {
    let base = TestRoot::new("official-foreign-exe");
    let policy = chosen_policy(base.path());
    for (index, name) in [
        "codex-launcher.exe",
        "Codex-Launcher.EXE",
        // A later start of the assistant would delete these two.
        "codex-launcher.new.exe",
        "codex-launcher.old.exe",
    ]
    .into_iter()
    .enumerate()
    {
        let root = base.path().join(format!("chosen-{index}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(name), b"user program").unwrap();

        // The wizard's check shows the reason before anything is written.
        let error = resolve_official_root(&root.to_string_lossy(), &policy).unwrap_err();
        assert!(
            format!("{error:#}").contains("同名程序"),
            "{name}: {error:#}"
        );
        let error = setup_official(
            &OfficialSetupOptions::files_only(root.clone()),
            "26.1215.4371.0",
            &quiet,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("同名程序"),
            "{name}: {error:#}"
        );
        assert_eq!(std::fs::read(root.join(name)).unwrap(), b"user program");
        assert!(!root.join(CONFIG_FILENAME).exists(), "{name}");
    }

    // A package the wizard downloaded there does not make the program ours.
    let root = base.path().join("chosen-with-package");
    std::fs::create_dir_all(root.join(codex_windows_cn::official_package::CACHE_DIR)).unwrap();
    std::fs::write(root.join("codex-launcher.exe"), b"user program").unwrap();
    assert!(setup_official(
        &OfficialSetupOptions::files_only(root.clone()),
        "26.1215.4371.0",
        &quiet,
    )
    .is_err());
    assert_eq!(
        std::fs::read(root.join("codex-launcher.exe")).unwrap(),
        b"user program"
    );
}

#[test]
fn names_that_only_start_like_the_launcher_are_other_files() {
    let base = TestRoot::new("official-setup-prefix");
    for (index, name) in [
        "codex-launcher-notes.txt",
        "codex-launcher.exe.bak",
        "codex-launcher (1).exe",
        "codex-launcher.write-check-x.tmp",
        "codex-launcher.exe.pending-delete",
    ]
    .into_iter()
    .enumerate()
    {
        let root = base.path().join(format!("folder-{index}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(name), b"user data").unwrap();
        let error = check_official_root(&root).unwrap_err();
        assert!(
            format!("{error:#}").contains("其他文件"),
            "{name}: {error:#}"
        );
        assert!(setup_official(
            &OfficialSetupOptions::files_only(root.clone()),
            "26.1215.4371.0",
            &quiet,
        )
        .is_err());
        assert_eq!(std::fs::read(root.join(name)).unwrap(), b"user data");
    }

    // What the assistant itself leaves behind: a write probe after a crash and
    // a launcher queued for restart delete by an elevated uninstall.
    let root = base.path().join("leftovers");
    std::fs::create_dir_all(&root).unwrap();
    for name in [
        "codex-launcher.write-check-12-345.tmp",
        "codex-launcher.exe.42-7.pending-delete",
    ] {
        std::fs::write(root.join(name), b"leftover").unwrap();
    }
    assert!(check_official_root(&root).expect("leftovers").is_none());
    setup_official(
        &OfficialSetupOptions::files_only(root.clone()),
        "26.1215.4371.0",
        &quiet,
    )
    .expect("setup beside its own leftovers");
    assert!(root.join("codex-launcher.exe").is_file());
}

#[test]
fn an_existing_official_setup_replaces_its_own_launcher() {
    let root = TestRoot::new("official-setup-own-launcher");
    let options = OfficialSetupOptions::files_only(root.path().to_path_buf());
    setup_official(&options, "26.1215.4371.0", &quiet).expect("first setup");
    let launcher = root.path().join("codex-launcher.exe");
    let installed = std::fs::read(&launcher).unwrap();
    std::fs::write(&launcher, b"older assistant").unwrap();
    // Left by a self-update; removed by the assistant on its next start.
    std::fs::write(root.path().join("codex-launcher.old.exe"), b"previous").unwrap();

    assert!(check_official_root(root.path()).unwrap().is_some());
    setup_official(&options, "26.1215.5372.0", &quiet).expect("setup again");
    assert_eq!(std::fs::read(&launcher).unwrap(), installed);
}

#[cfg(windows)]
#[test]
fn links_in_the_assistant_folder_are_refused_and_their_targets_kept() {
    let base = TestRoot::new("official-setup-links");
    let outside = base.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let official_config =
        r#"{"install_mode":"user","runtime":"official","current_version":"26.1215.4371.0"}"#;

    // A junction in place of the package folder (no special rights needed):
    // made as `outside\versions\current`, then moved into the assistant folder.
    let root = base.path().join("packages-junction");
    std::fs::create_dir_all(&root).unwrap();
    let kept = outside.join("versions").join("target");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("theirs.msix"), b"it package").unwrap();
    codex_windows_cn::junction::set_current(&outside, "target").expect("junction");
    std::fs::rename(
        outside.join("versions").join("current"),
        root.join(codex_windows_cn::official_package::CACHE_DIR),
    )
    .unwrap();
    std::fs::write(root.join(CONFIG_FILENAME), official_config).unwrap();
    std::fs::write(root.join("codex-launcher.exe"), b"assistant").unwrap();
    let error = check_official_root(&root).unwrap_err();
    assert!(format!("{error:#}").contains("链接"), "{error:#}");
    assert!(setup_official(
        &OfficialSetupOptions::files_only(root.clone()),
        "26.1215.4371.0",
        &quiet,
    )
    .is_err());
    assert_eq!(
        std::fs::read(root.join("codex-launcher.exe")).unwrap(),
        b"assistant"
    );
    assert_eq!(
        std::fs::read(kept.join("theirs.msix")).unwrap(),
        b"it package"
    );

    // File links need Developer Mode or administrator rights; without them
    // only the junction case above runs.
    let target = outside.join("user.json");
    std::fs::write(&target, official_config).unwrap();
    let program = outside.join("program.exe");
    std::fs::write(&program, b"user program").unwrap();
    for (name, points_to) in [(CONFIG_FILENAME, &target), ("codex-launcher.exe", &program)] {
        let root = base.path().join(format!("file-link-{name}"));
        std::fs::create_dir_all(&root).unwrap();
        if let Err(cause) = std::os::windows::fs::symlink_file(points_to, root.join(name)) {
            println!("skipping file link {name}: {cause}");
            continue;
        }
        if name != CONFIG_FILENAME {
            std::fs::write(root.join(CONFIG_FILENAME), official_config).unwrap();
        }
        let error = check_official_root(&root).unwrap_err();
        assert!(format!("{error:#}").contains("链接"), "{name}: {error:#}");
        assert!(setup_official(
            &OfficialSetupOptions::files_only(root.clone()),
            "26.1215.5372.0",
            &quiet,
        )
        .is_err());
    }
    assert_eq!(std::fs::read_to_string(&target).unwrap(), official_config);
    assert_eq!(std::fs::read(&program).unwrap(), b"user program");
}

#[test]
fn official_setup_requires_a_registered_version() {
    let root = TestRoot::new("official-setup-empty-version");
    assert!(setup_official(
        &OfficialSetupOptions::files_only(root.path().to_path_buf()),
        " ",
        &quiet,
    )
    .is_err());
    assert!(!root.path().join(CONFIG_FILENAME).exists());
}

fn all_entries(root: &Path) -> OfficialSetupOptions {
    OfficialSetupOptions {
        create_shortcut: true,
        create_desktop_shortcut: true,
        create_assistant_desktop_shortcut: true,
        register_uninstall: true,
        ..OfficialSetupOptions::files_only(root.to_path_buf())
    }
}

#[test]
fn official_setup_keeps_entries_another_install_already_uses() {
    // An existing portable assistant (for example E:\Develop\codex) owns the
    // Start menu entry, ChatGPT.lnk and the assistant desktop entry.
    let root = TestRoot::new("official-setup-conflicts");
    let conflicts = [
        OfficialEntry::StartMenu,
        OfficialEntry::Desktop,
        OfficialEntry::AssistantDesktop,
    ];
    let mut written = Vec::new();
    let report = setup_official_with(
        &all_entries(root.path()),
        "26.1215.4371.0",
        &conflicts,
        &quiet,
        &mut |entry| {
            written.push(entry);
            Ok(())
        },
    )
    .expect("setup");

    assert_eq!(written, vec![OfficialEntry::Uninstall]);
    assert_eq!(report.kept, conflicts.to_vec());
    assert!(report.failed.is_empty());
    let note = report.note().expect("note");
    assert!(note.contains("ChatGPT 桌面快捷方式"));
    assert!(note.contains("已保留原样"));
    let cfg = Config::load(&root.path().join(CONFIG_FILENAME)).unwrap();
    assert!(cfg.register_uninstall);
    assert_eq!(cfg.runtime, AppRuntime::Official);
}

#[test]
fn official_setup_records_only_entries_that_were_written() {
    let root = TestRoot::new("official-setup-failures");
    let report = setup_official_with(
        &all_entries(root.path()),
        "26.1215.4371.0",
        &[OfficialEntry::Uninstall],
        &quiet,
        &mut |entry| match entry {
            OfficialEntry::Desktop => anyhow::bail!("desktop is read-only"),
            _ => Ok(()),
        },
    )
    .expect("a failed shortcut does not fail setup");

    assert_eq!(report.kept, vec![OfficialEntry::Uninstall]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, OfficialEntry::Desktop);
    let note = report.note().expect("note");
    assert!(note.contains("ChatGPT 桌面快捷方式未能创建，可稍后在设置页重试"));
    // The uninstall entry belongs to someone else, so it is not recorded.
    let cfg = Config::load(&root.path().join(CONFIG_FILENAME)).unwrap();
    assert!(!cfg.register_uninstall);

    // A failed write is not recorded either.
    let failing = TestRoot::new("official-setup-registry-failure");
    let report = setup_official_with(
        &all_entries(failing.path()),
        "26.1215.4371.0",
        &[],
        &quiet,
        &mut |entry| match entry {
            OfficialEntry::Uninstall => anyhow::bail!("access denied"),
            _ => Ok(()),
        },
    )
    .unwrap();
    assert_eq!(report.failed[0].0, OfficialEntry::Uninstall);
    // Settings cannot rewrite the uninstall entry, so no retry hint there.
    assert_eq!(report.note().as_deref(), Some("Windows 卸载入口未能创建"));
    let cfg = Config::load(&failing.path().join(CONFIG_FILENAME)).unwrap();
    assert!(!cfg.register_uninstall);
}

#[test]
fn official_setup_does_not_touch_entries_that_were_not_requested() {
    let root = TestRoot::new("official-setup-none-requested");
    let report = setup_official_with(
        &OfficialSetupOptions::files_only(root.path().to_path_buf()),
        "26.1215.4371.0",
        &OfficialEntry::ALL,
        &quiet,
        &mut |entry| panic!("{entry:?} was not requested"),
    )
    .unwrap();
    assert!(report.kept.is_empty());
    assert_eq!(report.note(), None);
}

#[test]
fn official_root_is_separate_from_portable_defaults() {
    let official = official_assistant_root().expect("official root");
    assert!(official.ends_with(Path::new("Programs").join(OFFICIAL_ROOT_DIR)));
    for mode in [
        InstallMode::Portable,
        InstallMode::User,
        InstallMode::System,
    ] {
        assert_ne!(codex_windows_cn::installer::default_path(mode), official);
    }
}

/// Rules for a folder the user chose, without the machine's system and
/// temporary folders (the throwaway folders live in `%TEMP%`).
fn chosen_policy(base: &Path) -> OfficialRootPolicy {
    OfficialRootPolicy {
        default_root: base.join("default-official-root"),
        ..OfficialRootPolicy::default()
    }
}

#[test]
fn a_chosen_folder_with_spaces_chinese_and_percent_gets_the_setup() {
    let base = TestRoot::new("official-chosen");
    let policy = chosen_policy(base.path());
    let text = format!("  {}\\工具 箱\\100% CodexCN\\ ", base.path().display());
    let (root, existing) = resolve_official_root(&text, &policy).expect("chosen folder");
    assert!(existing.is_none());
    assert_eq!(root, base.path().join("工具 箱").join("100% CodexCN"));
    assert!(!root.exists(), "checking a folder never creates it");

    ensure_official_root_writable(&root).expect("writable");
    setup_official(
        &OfficialSetupOptions::files_only(root.clone()),
        "26.1215.4371.0",
        &quiet,
    )
    .expect("setup");
    let cfg = Config::load(&root.join(CONFIG_FILENAME)).expect("config");
    assert_eq!(cfg.runtime, AppRuntime::Official);
    assert!(root.join("codex-launcher.exe").is_file());
    assert!(!root.join("versions").exists());
    // Checking it again finds the setup; its settings are kept.
    let (_, existing) = resolve_official_root(&root.to_string_lossy(), &policy).unwrap();
    assert_eq!(existing.map(|cfg| cfg.runtime), Some(AppRuntime::Official));
}

#[test]
fn a_chosen_folder_inside_another_installation_or_beside_other_files_is_refused() {
    let base = TestRoot::new("official-chosen-refused");
    let policy = chosen_policy(base.path());
    std::fs::write(
        base.path().join(CONFIG_FILENAME),
        r#"{"install_mode":"user","current_version":"1.0.0"}"#,
    )
    .unwrap();
    let inside = base.path().join("sub").join(OFFICIAL_ROOT_DIR);
    let error = check_official_location(&inside, &policy).unwrap_err();
    assert!(format!("{error:#}").contains("另一套中文助手"), "{error:#}");
    assert!(!inside.exists());

    let busy = TestRoot::new("official-chosen-busy");
    std::fs::write(busy.path().join("notes.txt"), b"x").unwrap();
    let error = resolve_official_root(&busy.path().to_string_lossy(), &policy).unwrap_err();
    assert!(format!("{error:#}").contains("其他文件"), "{error:#}");
    assert!(busy.path().join("notes.txt").is_file());

    for text in [
        "CodexWindowsCN",
        r"\\server\share\CodexWindowsCN",
        "D:\\",
        "",
    ] {
        assert!(resolve_official_root(text, &policy).is_err(), "{text}");
    }
}

#[test]
fn an_elevated_assistant_only_sets_up_in_the_default_folder() {
    let base = TestRoot::new("official-chosen-elevated");
    let policy = OfficialRootPolicy {
        elevated: true,
        ..chosen_policy(base.path())
    };
    let custom = base.path().join(OFFICIAL_ROOT_DIR);
    let error = resolve_official_root(&custom.to_string_lossy(), &policy).unwrap_err();
    assert!(format!("{error:#}").contains("管理员"), "{error:#}");
    let (root, _) = resolve_official_root(&policy.default_root.to_string_lossy(), &policy)
        .expect("default folder");
    assert_eq!(root, policy.default_root);
}

#[test]
fn a_chosen_folder_behind_a_junction_is_refused() {
    let base = TestRoot::new("official-chosen-junction");
    std::fs::create_dir_all(base.path().join("versions").join("1.0.0")).unwrap();
    codex_windows_cn::junction::set_current(base.path(), "1.0.0").expect("junction");
    let behind = base
        .path()
        .join("versions")
        .join("current")
        .join(OFFICIAL_ROOT_DIR);
    let error = check_official_location(&behind, &chosen_policy(base.path())).unwrap_err();
    assert!(format!("{error:#}").contains("链接"), "{error:#}");
    assert!(!base
        .path()
        .join("versions")
        .join("1.0.0")
        .join(OFFICIAL_ROOT_DIR)
        .exists());
}

#[test]
fn browsing_suggests_an_own_folder_unless_one_is_picked() {
    let base = TestRoot::new("official-suggest");
    assert_eq!(
        suggest_official_root(base.path()),
        base.path().join(OFFICIAL_ROOT_DIR)
    );
    let named = base.path().join("codexwindowscn");
    assert_eq!(suggest_official_root(&named), named);
    let existing = base.path().join("MyCodex");
    setup_official(
        &OfficialSetupOptions::files_only(existing.clone()),
        "26.1215.4371.0",
        &quiet,
    )
    .expect("setup");
    assert_eq!(suggest_official_root(&existing), existing);
}

#[test]
#[ignore = "Reads the official package registered for this Windows user"]
fn registered_package_choice_persists_in_an_isolated_folder() {
    let package = codex_windows_cn::package_runtime::detect()
        .expect("package registry")
        .expect("an official installation for this user");
    let root = TestRoot::new("official-setup-real-package");
    let version = setup_official(
        &OfficialSetupOptions::files_only(root.path().to_path_buf()),
        &package.version,
        &quiet,
    )
    .expect("setup")
    .version;
    let cfg = Config::load_runtime(root.path()).expect("config");
    assert_eq!(cfg.runtime, AppRuntime::Official);
    assert_eq!(cfg.current_version, version);

    let status = codex_windows_cn::proxy::runtime_status(root.path(), Some(cfg.runtime));
    assert_eq!(
        status.official.map(|official| official.version),
        Some(package.version)
    );
    assert!(status.running_versions.is_empty());
    assert!(!root.path().join("versions").exists());
    println!("isolated official setup: {}", root.path().display());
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
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
