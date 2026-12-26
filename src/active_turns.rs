//! Whether ChatGPT is in the middle of an answer right now.
//!
//! An answer being written shows up in no process and no window. The part of
//! ChatGPT that carries out tasks does record in the session file when an
//! answer starts and how it ends (`task_started`, `task_complete`,
//! `turn_aborted`), and it keeps the file open. Other tools, T3 Code for
//! one, may write to the same folder; so a session only counts while ChatGPT
//! itself has its file open.
//!
//! Only these markers are looked at. Nothing is kept, shown or sent.
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// The last answer in a session file has started and not ended.
fn unfinished(session: impl Read) -> std::io::Result<bool> {
    let mut reader = BufReader::with_capacity(256 * 1024, session);
    let mut raw = Vec::new();
    let mut open = false;
    loop {
        raw.clear();
        if reader.read_until(b'\n', &mut raw)? == 0 {
            return Ok(open);
        }
        // Most of a session is content; only event lines are parsed. A line
        // still being written does not parse and is read next time.
        let head = &raw[..raw.len().min(256)];
        if !head.windows(11).any(|part| part == b"\"event_msg\"") {
            continue;
        }
        let Ok(line) = serde_json::from_slice::<Line>(&raw) else {
            continue;
        };
        if line.kind != "event_msg" {
            continue;
        }
        match line.payload.kind.as_deref() {
            Some("task_started" | "turn_started") => open = true,
            Some("task_complete" | "turn_complete" | "turn_aborted") => open = false,
            _ => {}
        }
    }
}

/// The folder Codex keeps its configuration and sessions in.
pub(crate) fn codex_home() -> Option<PathBuf> {
    match std::env::var_os("CODEX_HOME").filter(|value| !value.is_empty()) {
        Some(home) => Some(PathBuf::from(home)),
        None => Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".codex")),
    }
}

/// The session files in `home`; `None` when they cannot be looked through.
/// No `sessions` in it yet means that there was no session yet.
fn sessions_in(home: &Path) -> Option<Vec<PathBuf>> {
    let dir = home.join("sessions");
    let mut files = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(_) => session_files(&dir, 3, &mut files),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && home.is_dir() => {}
        Err(_) => return None,
    }
    Some(files)
}

/// Session files below `dir`: `<year>/<month>/<day>/rollout-….jsonl`.
fn session_files(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(|entry| entry.ok()) {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if kind.is_dir() && depth > 0 {
            session_files(&entry.path(), depth - 1, found);
        } else if kind.is_file() && name.starts_with("rollout-") && name.ends_with(".jsonl") {
            found.push(entry.path());
        }
    }
}

/// Reads session files again only after they grew.
#[derive(Debug, Default)]
pub struct Sessions(HashMap<PathBuf, (u64, bool)>);

impl Sessions {
    /// Answers in progress in sessions that `is_ours` has open; `None` when
    /// the sessions cannot be looked through. `since`: FILETIME ticks from
    /// which on ChatGPT runs; it wrote nothing before.
    #[cfg(windows)]
    pub fn active(&mut self, since: u64, is_ours: &dyn Fn(u32) -> bool) -> Option<usize> {
        use std::os::windows::fs::MetadataExt;
        let answers = sessions_in(&codex_home()?)?
            .into_iter()
            .filter(|path| {
                // From the file itself: the folder listing lags behind while
                // a file is open.
                std::fs::metadata(path).is_ok_and(|meta| {
                    meta.last_write_time() >= since && self.open(path, meta.len())
                })
            })
            // Unknown users count, so that no answer is cut off by mistake.
            .filter(|path| users_of(path).map_or(true, |pids| pids.into_iter().any(is_ours)))
            .count();
        Some(answers)
    }

    fn open(&mut self, path: &Path, len: u64) -> bool {
        if let Some((_, open)) = self.0.get(path).filter(|(known, _)| *known == len) {
            return *open;
        }
        // One that cannot be read counts, and is tried again.
        let Ok(open) = std::fs::File::open(path).and_then(unfinished) else {
            return true;
        };
        self.0.insert(path.to_path_buf(), (len, open));
        open
    }
}

/// Processes that have `path` open, as Windows' Restart Manager tells every
/// installer. Only asks; nothing is closed or restarted through it.
#[cfg(windows)]
fn users_of(path: &Path) -> Option<Vec<u32>> {
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows::Win32::System::RestartManager::{
        RmEndSession, RmGetList, RmRegisterResources, RmStartSession, RM_PROCESS_INFO,
    };
    let file = HSTRING::from(path.as_os_str());
    let mut session = 0u32;
    // CCH_RM_SESSION_KEY and the terminating zero.
    let mut key = [0u16; 33];
    unsafe {
        if RmStartSession(&mut session, 0, PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
            return None;
        }
        let mut users = None;
        let names = [PCWSTR(file.as_ptr())];
        if RmRegisterResources(session, Some(&names), None, None) == ERROR_SUCCESS {
            let mut list = vec![RM_PROCESS_INFO::default(); 8];
            // The list can grow between two calls.
            for _ in 0..4 {
                let (mut needed, mut count, mut reboot) = (0u32, list.len() as u32, 0u32);
                let answer = RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    Some(list.as_mut_ptr()),
                    &mut reboot,
                );
                if answer == ERROR_MORE_DATA {
                    list.resize(needed as usize + 8, RM_PROCESS_INFO::default());
                    continue;
                }
                if answer == ERROR_SUCCESS {
                    let found = &list[..count as usize];
                    users = Some(found.iter().map(|p| p.Process.dwProcessId).collect());
                }
                break;
            }
        }
        let _ = RmEndSession(session);
        users
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-12-25T10:00:00Z","type":"event_msg","payload":{{"type":"{kind}","turn_id":"t"}}}}"#
        )
    }

    fn open(lines: &[String]) -> bool {
        unfinished(lines.join("\n").as_bytes()).unwrap()
    }

    #[test]
    fn an_answer_is_in_progress_between_its_start_and_its_end() {
        let meta = r#"{"timestamp":"t","type":"session_meta","payload":{"id":"1"}}"#.to_string();
        let text = r#"{"timestamp":"t","type":"response_item","payload":{"type":"message","content":[{"text":"\"event_msg\" task_started"}]}}"#.to_string();
        assert!(!open(&[]));
        assert!(!open(&[meta.clone(), text.clone()]));
        assert!(open(&[meta.clone(), event("task_started"), text.clone()]));
        assert!(open(&[
            event("task_started"),
            event("token_count"),
            text.clone()
        ]));
        for end in ["task_complete", "turn_complete", "turn_aborted"] {
            assert!(!open(&[event("task_started"), text.clone(), event(end)]));
        }
        assert!(open(&[
            event("turn_started"),
            event("turn_aborted"),
            event("turn_started")
        ]));
        // The end is still being written.
        let half = event("task_complete")[..70].to_string();
        assert!(open(&[event("task_started"), half]));
    }

    #[test]
    fn no_sessions_is_told_from_sessions_that_cannot_be_read() {
        let home = std::env::temp_dir().join(format!("codex-home-{}", std::process::id()));
        assert_eq!(sessions_in(&home), None);
        std::fs::create_dir(&home).unwrap();
        assert_eq!(sessions_in(&home), Some(Vec::new()));

        let day = home.join("sessions").join("2026").join("12").join("25");
        std::fs::create_dir_all(&day).unwrap();
        let session = day.join("rollout-1.jsonl");
        std::fs::write(&session, event("task_started")).unwrap();
        std::fs::write(day.join("notes.txt"), "").unwrap();
        assert_eq!(sessions_in(&home), Some(vec![session.clone()]));

        let mut sessions = Sessions::default();
        assert!(sessions.open(&session, 1));
        // Known by its length, until that changes.
        std::fs::write(&session, event("task_complete")).unwrap();
        assert!(sessions.open(&session, 1));
        assert!(!sessions.open(&session, 2));
        std::fs::remove_dir_all(&home).unwrap();
        // Gone or locked: nobody can say that it has ended.
        assert!(sessions.open(&session, 3));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_is_attributed_to_the_process_that_has_it_open() {
        let path = std::env::temp_dir().join(format!("codex-users-{}.jsonl", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let own = std::process::id();
        assert!(users_of(&path).expect("Windows answers").contains(&own));
        drop(file);
        assert!(!users_of(&path).expect("Windows answers").contains(&own));
        std::fs::remove_file(&path).unwrap();
    }
}
