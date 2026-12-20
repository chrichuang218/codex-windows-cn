//! Where the official-runtime assistant may live.
//!
//! The default `%LOCALAPPDATA%\Programs\CodexWindowsCN` keeps the rules it
//! always had. Any other folder the user types or picks must be a plain
//! folder on a local drive letter, outside system, administrator-only and
//! temporary folders, not a user folder itself, and writable without
//! administrator rights. `%`, spaces and non-ASCII names are ordinary
//! characters; nothing is expanded.
//!
//! Only the standard library is used outside the Windows drive check, so the
//! rules can be exercised on any machine.

use std::path::{Path, PathBuf};

/// Longest custom folder accepted, in UTF-16 units. Leaves room below
/// `MAX_PATH` for `official-packages`, a staging folder and the package and
/// receipt names that go inside it.
pub const MAX_CUSTOM_CHARS: usize = 120;

/// Example shown in messages that ask for another folder.
const EXAMPLE: &str = r"D:\Apps\CodexWindowsCN";

#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// The default folder; it is checked as before, without the extra rules
    /// for folders the user chose.
    pub default_root: PathBuf,
    /// Neither these folders nor anything below them (label, folder).
    pub forbidden_trees: Vec<(String, PathBuf)>,
    /// Exactly these folders; a new subfolder inside them is fine.
    pub forbidden_exact: Vec<(String, PathBuf)>,
    /// The assistant runs elevated. Writing into a folder the user chose
    /// would happen with administrator rights in a place an ordinary process
    /// can prepare, and leave files the normal assistant may not update, so
    /// only the default folder is accepted then.
    pub elevated: bool,
}

/// Read a folder typed or picked by the user: an absolute path on a drive
/// letter, without `.`/`..`, device names or characters Windows would reject
/// or silently change. Surrounding quotes ("Copy as path") and repeated or
/// trailing separators are dropped; `/` is read as `\`.
pub fn parse(text: &str) -> Result<PathBuf, String> {
    let mut text = text.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].trim();
    }
    if text.is_empty() {
        return Err("请填写助手安装位置".into());
    }
    let text = text.replace('/', "\\");
    if text.starts_with("\\\\") {
        return Err("不支持网络路径或设备路径，请选择本机磁盘上的文件夹".into());
    }
    let bytes = text.as_bytes();
    let has_drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if !has_drive {
        // "D:" and "D:folder" depend on the drive's current folder.
        return Err(if text.contains('%') {
            format!(
                "请填写以盘符开头的完整路径，例如 {EXAMPLE}。% 按普通字符处理，不会展开为环境变量"
            )
        } else {
            format!("请填写以盘符开头的完整路径，例如 {EXAMPLE}")
        });
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let mut parts = Vec::new();
    for part in text[3..].split('\\').filter(|part| !part.is_empty()) {
        check_component(part)?;
        parts.push(part);
    }
    if parts.is_empty() {
        return Err("不能直接使用磁盘根目录，请选择或新建一个文件夹".into());
    }
    Ok(PathBuf::from(format!("{drive}:\\{}", parts.join("\\"))))
}

fn check_component(part: &str) -> Result<(), String> {
    if part == "." || part == ".." {
        return Err("路径中不能包含 . 或 ..，请填写完整路径".into());
    }
    if let Some(c) = part
        .chars()
        .find(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (*c as u32) < 0x20)
    {
        let shown = if (c as u32) < 0x20 {
            "控制字符".to_string()
        } else {
            c.to_string()
        };
        return Err(format!(
            "文件夹名称“{part}”包含 Windows 不允许的字符 {shown}"
        ));
    }
    if part.ends_with('.') || part.ends_with(' ') {
        return Err(format!("文件夹名称“{part}”不能以空格或句点结尾"));
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0")
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
    {
        return Err(format!(
            "“{part}”是 Windows 保留的设备名称，不能用作文件夹名称"
        ));
    }
    Ok(())
}

/// Case-insensitive comparison key: `\` separators, no verbatim prefix and
/// no trailing separator.
fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.trim_end_matches('\\').to_lowercase()
}

/// A path as shown in messages: a local drive path loses the `\\?\` prefix
/// Windows uses internally (`\\?\C:\Program Files` reads `C:\Program Files`).
/// Only for display; every check compares the paths themselves.
pub fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if starts_with_drive(rest) => rest.to_string(),
        _ => text.into_owned(),
    }
}

fn starts_with_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\')
}

/// The same folder, compared the way Windows names compare.
pub fn same(a: &Path, b: &Path) -> bool {
    let a = key(a);
    !a.is_empty() && a == key(b)
}

/// `path` is `base` or somewhere below it.
pub fn is_within(path: &Path, base: &Path) -> bool {
    let (path, base) = (key(path), key(base));
    !base.is_empty() && (path == base || path.starts_with(&format!("{base}\\")))
}

pub fn is_default(root: &Path, policy: &Policy) -> bool {
    same(root, &policy.default_root)
}

/// `%NAME%` where `NAME` is a defined environment variable. Windows
/// shortcuts expand such text, so the folder would not be the one shown.
pub fn env_reference(text: &str, defined: impl Fn(&str) -> bool) -> Option<String> {
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            break;
        };
        let name = &after[..end];
        if !name.is_empty() && !name.contains('\\') && defined(name) {
            return Some(name.to_string());
        }
        rest = &after[end..];
    }
    None
}

/// A link, junction, mount point or other reparse point.
pub fn is_link(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The deepest existing part of `root` with short names and case resolved,
/// followed by the part that does not exist yet. A short name such as
/// `C:\PROGRA~1` must not get past the folder rules.
fn resolve_existing(root: &Path) -> Result<PathBuf, String> {
    let mut tail = Vec::new();
    let mut current = root;
    while !exists(current) {
        let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
            return Ok(root.to_path_buf());
        };
        tail.push(name.to_os_string());
        current = parent;
    }
    let Ok(canonical) = std::fs::canonicalize(current) else {
        return Ok(root.to_path_buf());
    };
    let text = canonical.to_string_lossy();
    if text.starts_with(r"\\?\UNC\") {
        return Err(format!(
            "{} 实际位于网络位置，助手只能安装到本机磁盘",
            shown(root)
        ));
    }
    let mut resolved = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    for name in tail.iter().rev() {
        resolved.push(name);
    }
    Ok(resolved)
}

/// Folder names Windows keeps for itself anywhere on a drive.
fn reserved_folder(path: &Path) -> Option<String> {
    key(path)
        .split('\\')
        .find(|part| {
            matches!(
                *part,
                "windowsapps" | "$recycle.bin" | "system volume information"
            )
        })
        .map(str::to_string)
}

/// Where the assistant may be placed, judged from the path and the folders
/// that already exist. The contents of `root` itself and other installations
/// around it are checked by the caller.
///
/// A folder the user chose must be on a local drive, short enough, free of
/// names Windows shortcuts would expand, outside system, administrator-only
/// and temporary folders, not a user folder itself, not a Windows reserved
/// folder and not behind a link; an elevated assistant accepts none.
pub fn check_location(root: &Path, policy: &Policy) -> Result<(), String> {
    let link_error = |path: &Path| {
        format!(
            "{} 是链接或重定向的文件夹，助手不会安装到这里，请选择普通文件夹",
            shown(path)
        )
    };
    // The default folder keeps its earlier rules; only a link in its place
    // is refused, as for the package folder inside it.
    if is_default(root, policy) {
        return if is_link(root) {
            Err(link_error(root))
        } else {
            Ok(())
        };
    }
    if policy.elevated {
        return Err("助手正以管理员身份运行，只能使用默认位置。要放到其他位置，请关闭助手后直接双击打开（不要选“以管理员身份运行”）再设置".into());
    }
    let text = root.to_string_lossy();
    let length = text.encode_utf16().count();
    if length > MAX_CUSTOM_CHARS {
        return Err(format!(
            "路径太长（{length} 个字符），请选择不超过 {MAX_CUSTOM_CHARS} 个字符的位置"
        ));
    }
    if let Some(name) = env_reference(&text, |name| std::env::var_os(name).is_some()) {
        return Err(format!(
            "路径中的“%{name}%”会被 Windows 快捷方式当作环境变量展开，请修改这个文件夹名称"
        ));
    }
    check_drive(root)?;

    let resolved = resolve_existing(root)?;
    for candidate in [root, resolved.as_path()] {
        for (label, base) in &policy.forbidden_trees {
            if is_within(candidate, base) {
                return Err(format!(
                    "不能放在“{label}”中（{}），请换一个当前用户可写的普通文件夹，例如 {EXAMPLE}",
                    shown(base)
                ));
            }
        }
        for (label, base) in &policy.forbidden_exact {
            if same(candidate, base) {
                return Err(format!(
                    "不能直接使用“{label}”文件夹（{}），请在其中新建一个子文件夹，或换一个位置",
                    shown(base)
                ));
            }
        }
        if let Some(name) = reserved_folder(candidate) {
            return Err(format!("不能放在 Windows 保留的文件夹（{name}）中"));
        }
    }

    // A link anywhere on the way could send every later write somewhere else.
    for path in root.ancestors().filter(|path| path.parent().is_some()) {
        if is_link(path) {
            return Err(link_error(path));
        }
    }
    Ok(())
}

/// Local fixed or removable drives only; a mapped network drive or an
/// optical drive is refused before anything is written.
#[cfg(windows)]
fn check_drive(root: &Path) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;

    let Some(letter) = root.to_string_lossy().chars().next() else {
        return Ok(());
    };
    let drive: Vec<u16> = format!("{letter}:\\")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // DRIVE_UNKNOWN 0, DRIVE_NO_ROOT_DIR 1, DRIVE_REMOTE 4, DRIVE_CDROM 5.
    match unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) } {
        0 | 1 => Err(format!("找不到磁盘 {letter}:，请确认盘符")),
        4 => Err(format!("{letter}: 是网络驱动器，助手只能安装到本机磁盘")),
        5 => Err(format!("{letter}: 是光盘驱动器，无法写入")),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn check_drive(_root: &Path) -> Result<(), String> {
    Ok(())
}

const WRITE_CHECK_PREFIX: &str = "codex-launcher.write-check-";
const WRITE_CHECK_SUFFIX: &str = ".tmp";

/// The name of a probe file written by [`ensure_writable`] (any letter case).
pub fn is_write_check_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .strip_prefix(WRITE_CHECK_PREFIX)
        .and_then(|rest| rest.strip_suffix(WRITE_CHECK_SUFFIX))
        .is_some_and(|rest| {
            let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            rest.split_once('-')
                .is_some_and(|(left, right)| digits(left) && digits(right))
        })
}

/// Create `root` if needed and prove the current user can write a file in
/// it, without asking for administrator rights. Returns the folders created
/// here, outermost first; they are removed again on failure.
pub fn ensure_writable(root: &Path) -> Result<Vec<PathBuf>, String> {
    let not_plain = || format!("{} 不是普通文件夹，助手不会安装到这里", shown(root));
    if exists(root) && (is_link(root) || !root.is_dir()) {
        return Err(not_plain());
    }
    let mut created: Vec<PathBuf> = root
        .ancestors()
        .take_while(|path| !path.as_os_str().is_empty() && !exists(path))
        .map(Path::to_path_buf)
        .collect();
    created.reverse();

    if let Err(cause) = std::fs::create_dir_all(root) {
        remove_empty_created(&created);
        return Err(write_error(root, &cause));
    }
    if is_link(root) || !root.is_dir() {
        remove_empty_created(&created);
        return Err(not_plain());
    }
    // A probe left by a crash is recognised by its exact name
    // ([`is_write_check_name`]), so the folder can still be used.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let probe = root.join(format!(
        "{WRITE_CHECK_PREFIX}{}-{nanos}{WRITE_CHECK_SUFFIX}",
        std::process::id()
    ));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|mut file| std::io::Write::write_all(&mut file, b"ok"));
    let _ = std::fs::remove_file(&probe);
    if let Err(cause) = written {
        remove_empty_created(&created);
        return Err(write_error(root, &cause));
    }
    Ok(created)
}

fn write_error(root: &Path, cause: &std::io::Error) -> String {
    if cause.kind() == std::io::ErrorKind::PermissionDenied {
        format!(
            "没有权限在 {} 中写入。助手不会为自定义位置申请管理员权限，请换一个当前用户可写的位置，例如 {EXAMPLE}",
            shown(root)
        )
    } else {
        format!("无法在 {} 中创建文件：{cause}", shown(root))
    }
}

/// Remove folders created by [`ensure_writable`] that are empty again,
/// innermost first. A folder with anything in it stays.
pub fn remove_empty_created(created: &[PathBuf]) -> Vec<PathBuf> {
    created
        .iter()
        .rev()
        .filter(|dir| !is_link(dir) && std::fs::remove_dir(dir).is_ok())
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_drive_paths_with_spaces_chinese_and_percent() {
        for (input, expected) in [
            (r"D:\Apps\CodexWindowsCN", r"D:\Apps\CodexWindowsCN"),
            (r"  e:/工具 箱/100% 助手\  ", r"E:\工具 箱\100% 助手"),
            (r#""D:\My Apps\Codex CN""#, r"D:\My Apps\Codex CN"),
            (r"D:\\Apps\\\CodexWindowsCN\\", r"D:\Apps\CodexWindowsCN"),
            (r"D:\%NOT_A_VAR%\a%b", r"D:\%NOT_A_VAR%\a%b"),
            (r"D:\.hidden\name.with.dots", r"D:\.hidden\name.with.dots"),
        ] {
            assert_eq!(parse(input).unwrap(), PathBuf::from(expected), "{input}");
        }
    }

    #[test]
    fn rejects_paths_windows_would_change_or_refuse() {
        for (input, hint) in [
            ("", "请填写"),
            ("   ", "请填写"),
            (r"Apps\CodexWindowsCN", "盘符"),
            (r"%LOCALAPPDATA%\Programs\CodexWindowsCN", "不会展开"),
            ("D:", "盘符"),
            (r"D:folder", "盘符"),
            (r"\\server\share\Codex", "网络"),
            (r"\\?\D:\Codex", "网络"),
            (r"D:\", "根目录"),
            (r"D:\\\", "根目录"),
            (r"D:\Apps\..\Codex", ".."),
            (r"D:\Apps\.\Codex", ".."),
            (r"D:\Apps\Co:dex", "不允许的字符"),
            (r"D:\Apps\Co?dex", "不允许的字符"),
            ("D:\\Apps\\Co\u{1}dex", "控制字符"),
            (r"D:\Apps\Codex.", "句点结尾"),
            (r"D:\Apps\Codex \x", "空格"),
            (r"D:\Apps\CON", "保留"),
            (r"D:\Apps\nul.txt", "保留"),
            (r"D:\Apps\com3", "保留"),
            (r"D:\Apps\LPT9.log", "保留"),
        ] {
            let error = parse(input).unwrap_err();
            assert!(error.contains(hint), "{input}: {error}");
        }
        // Not device names.
        for ok in [
            r"D:\Apps\CONSOLE",
            r"D:\Apps\COM10",
            r"D:\Apps\COM0",
            r"D:\Apps\nullable",
        ] {
            assert!(parse(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn compares_folders_case_insensitively_without_prefixes() {
        assert!(same(
            Path::new(r"C:\Users\A\Programs\"),
            Path::new(r"\\?\c:\users\a\PROGRAMS")
        ));
        assert!(!same(Path::new(""), Path::new("")));
        assert!(is_within(
            Path::new(r"C:\Program Files\X"),
            Path::new(r"c:\program files")
        ));
        assert!(is_within(
            Path::new(r"C:\Program Files"),
            Path::new(r"C:\Program Files\")
        ));
        assert!(!is_within(
            Path::new(r"C:\Program Files Extra\X"),
            Path::new(r"C:\Program Files")
        ));
        assert!(!is_within(Path::new(r"C:\X"), Path::new("")));
    }

    #[test]
    fn finds_only_defined_environment_references() {
        let defined = |name: &str| name.eq_ignore_ascii_case("TEMP");
        assert_eq!(env_reference(r"D:\%temp%\x", defined), Some("temp".into()));
        assert_eq!(env_reference(r"D:\100% 工具\x", defined), None);
        assert_eq!(env_reference(r"D:\%OTHER%\x", defined), None);
        assert_eq!(env_reference(r"D:\a%\%TEMP%", defined), Some("TEMP".into()));
        assert_eq!(env_reference(r"D:\%%\x", defined), None);
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "codex-windows-cn-location-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn refuses_system_and_user_folders_but_not_their_neighbours() {
        let scratch = Scratch::new("policy");
        let system = scratch.0.join("Windows");
        let documents = scratch.0.join("Documents");
        std::fs::create_dir_all(&system).unwrap();
        std::fs::create_dir_all(&documents).unwrap();
        let policy = Policy {
            default_root: scratch.0.join("Default"),
            forbidden_trees: vec![("Windows 系统文件夹".into(), system.clone())],
            forbidden_exact: vec![("文档".into(), documents.clone())],
            elevated: false,
        };
        let error = check_location(&system.join("Codex"), &policy).unwrap_err();
        assert!(error.contains("Windows 系统文件夹"), "{error}");
        let error = check_location(&documents, &policy).unwrap_err();
        assert!(error.contains("文档"), "{error}");
        check_location(&documents.join("CodexWindowsCN"), &policy).unwrap();
        check_location(&scratch.0.join("工具 箱").join("100% CN"), &policy).unwrap();
        let error = check_location(&scratch.0.join("WindowsApps").join("x"), &policy).unwrap_err();
        assert!(error.contains("保留"), "{error}");
    }

    #[test]
    fn an_elevated_assistant_only_takes_the_default_folder() {
        let scratch = Scratch::new("elevated");
        let policy = Policy {
            default_root: scratch.0.join("Default"),
            elevated: true,
            ..Policy::default()
        };
        check_location(&scratch.0.join("Default"), &policy).unwrap();
        let error = check_location(&scratch.0.join("Custom"), &policy).unwrap_err();
        assert!(error.contains("管理员"), "{error}");
    }

    #[test]
    fn custom_folders_have_a_length_limit_and_no_expanding_names() {
        let scratch = Scratch::new("length");
        let policy = Policy {
            default_root: scratch.0.join("Default"),
            ..Policy::default()
        };
        let long = scratch.0.join("a".repeat(MAX_CUSTOM_CHARS));
        assert!(check_location(&long, &policy)
            .unwrap_err()
            .contains("路径太长"));
        let name = std::env::vars_os()
            .filter_map(|(name, _)| name.into_string().ok())
            .filter(|name| !name.is_empty() && !name.contains(['%', '=', '\\', '/']))
            .min_by_key(|name| name.len())
            .expect("an environment variable");
        let expanding = scratch.0.join(format!("%{name}%"));
        let error = check_location(&expanding, &policy).unwrap_err();
        assert!(error.contains("环境变量"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_behind_a_link_is_refused() {
        let scratch = Scratch::new("link");
        let real = scratch.0.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = scratch.0.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let policy = Policy {
            default_root: link.join("Default"),
            ..Policy::default()
        };
        let error = check_location(&link.join("Custom"), &policy).unwrap_err();
        assert!(error.contains("链接"), "{error}");
        // The default folder only checks itself, as before.
        check_location(&link.join("Default"), &policy).unwrap();
        let policy = Policy {
            default_root: link.clone(),
            ..Policy::default()
        };
        assert!(check_location(&link, &policy).unwrap_err().contains("链接"));
    }

    #[test]
    fn writable_check_creates_and_reports_only_new_folders() {
        let scratch = Scratch::new("writable");
        let root = scratch.0.join("新 文件夹").join("100% CN");
        let created = ensure_writable(&root).unwrap();
        assert_eq!(created, vec![scratch.0.join("新 文件夹"), root.clone()]);
        assert!(root.is_dir());
        assert_eq!(
            std::fs::read_dir(&root).unwrap().count(),
            0,
            "probe left behind"
        );
        // Existing folders are not reported as created.
        assert!(ensure_writable(&root).unwrap().is_empty());

        std::fs::write(root.join("keep.txt"), b"x").unwrap();
        assert!(remove_empty_created(&created).is_empty());
        std::fs::remove_file(root.join("keep.txt")).unwrap();
        assert_eq!(
            remove_empty_created(&created),
            vec![root.clone(), scratch.0.join("新 文件夹")]
        );
        assert!(!scratch.0.join("新 文件夹").exists());
    }

    #[test]
    fn messages_show_local_paths_without_the_internal_prefix() {
        assert_eq!(
            shown(Path::new(r"\\?\C:\Program Files")),
            r"C:\Program Files"
        );
        assert_eq!(shown(Path::new(r"\\?\d:\")), r"d:\");
        assert_eq!(
            shown(Path::new(r"D:\工具 箱\100% CN")),
            r"D:\工具 箱\100% CN"
        );
        // Network and device paths keep their prefix.
        assert_eq!(
            shown(Path::new(r"\\?\UNC\server\share")),
            r"\\?\UNC\server\share"
        );
        assert_eq!(shown(Path::new(r"\\?\Volume{x}\")), r"\\?\Volume{x}\");

        let policy = Policy {
            default_root: PathBuf::from(r"C:\Users\A\AppData\Local\Programs\CodexWindowsCN"),
            forbidden_trees: vec![(
                "Program Files".into(),
                PathBuf::from(r"\\?\C:\Program Files"),
            )],
            forbidden_exact: vec![("桌面".into(), PathBuf::from(r"\\?\C:\Users\A\Desktop"))],
            elevated: false,
        };
        let tree = check_location(Path::new(r"C:\Program Files\X"), &policy).unwrap_err();
        assert!(tree.contains(r"（C:\Program Files）"), "{tree}");
        let exact = check_location(Path::new(r"C:\Users\A\Desktop"), &policy).unwrap_err();
        assert!(exact.contains(r"（C:\Users\A\Desktop）"), "{exact}");
        assert!(!tree.contains(r"\\?\") && !exact.contains(r"\\?\"));
    }

    #[test]
    fn only_exact_probe_names_count_as_write_checks() {
        let probe = format!(
            "{WRITE_CHECK_PREFIX}{}-{}{WRITE_CHECK_SUFFIX}",
            4321, 1234567890u128
        );
        assert!(is_write_check_name(&probe));
        assert!(is_write_check_name("Codex-Launcher.Write-Check-1-2.TMP"));
        for name in [
            "codex-launcher.write-check-.tmp",
            "codex-launcher.write-check-1.tmp",
            "codex-launcher.write-check-1-x.tmp",
            "codex-launcher.write-check-1-2.tmp.exe",
            "codex-launcher.exe",
            "codex-launcher-notes.txt",
        ] {
            assert!(!is_write_check_name(name), "{name}");
        }
    }

    #[test]
    fn writable_check_fails_without_leaving_folders() {
        let scratch = Scratch::new("blocked");
        let file = scratch.0.join("file");
        std::fs::write(&file, b"x").unwrap();
        // A file where a folder is needed: nothing can be created below it.
        let error = ensure_writable(&file.join("CodexWindowsCN")).unwrap_err();
        assert!(
            error.contains("无法在") || error.contains("没有权限"),
            "{error}"
        );
        assert!(file.is_file());
        let error = ensure_writable(&file).unwrap_err();
        assert!(error.contains("不是普通文件夹"), "{error}");
    }
}
