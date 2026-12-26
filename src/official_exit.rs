//! Quitting the running official app for an update and opening it again.
//!
//! Runs in the assistant window: in the user's session and without
//! administrator rights, so Windows itself keeps other accounts' and
//! elevated programs out of reach. The rules are in [`crate::app_exit`].
use crate::active_turns::Sessions;
use crate::app_exit::{Act, Exit, Sight, View};
use crate::official_package::{end_official_process, session_processes};
use crate::package_in_use::Context;
use crate::package_runtime::{self, OfficialPackage};
use crate::tool_servers::ToolServers;
use crate::{package_service, proxy};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
    GWL_EXSTYLE, GWL_STYLE, GW_OWNER, WS_DISABLED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

/// Looking through the session files is not needed on every poll.
const TURNS_EVERY: Duration = Duration::from_secs(1);
const START_WAIT: Duration = Duration::from_secs(20);

pub struct OfficialExit {
    product: &'static str,
    main_app: String,
    desktop: Vec<String>,
    exit: Exit,
    tools: ToolServers,
    sessions: Sessions,
    /// Answers in progress when last looked; `None` in it: could not tell.
    turns: Option<(Instant, Option<usize>)>,
    started: Instant,
}

/// The names of the apps opened again, and one line for each that was not.
#[derive(Debug, Default)]
pub struct Reopened {
    pub restored: Vec<String>,
    pub unrestored: Vec<String>,
}

impl OfficialExit {
    /// Also notes which apps run now, to open these again afterwards.
    pub fn new(package: &OfficialPackage) -> Self {
        let mut exit = Self {
            product: package.app_kind.display_name(),
            main_app: main_app(package),
            desktop: package.desktop_programs(),
            exit: Exit::default(),
            tools: ToolServers::default(),
            sessions: Sessions::default(),
            turns: None,
            started: Instant::now(),
        };
        let context = Context {
            product: exit.product,
            main_app: Some(&exit.main_app),
            desktop: &exit.desktop,
        };
        exit.exit
            .observe(&session_processes(), &context, &mut |_| false);
        exit
    }

    pub fn product(&self) -> &'static str {
        self.product
    }

    /// Whether ChatGPT or Skydive ran at any time since [`new`](Self::new).
    pub fn was_running(&self) -> bool {
        !self.exit.apps().is_empty()
    }

    /// The tool servers it had whenever [`look`](Self::look) was called.
    pub fn tools(&self) -> &ToolServers {
        &self.tools
    }

    /// Where it stands and what to do next. Changes nothing itself.
    pub fn look(&mut self, may_interrupt: bool) -> (View, Act) {
        let context = Context {
            product: self.product,
            main_app: Some(&self.main_app),
            desktop: &self.desktop,
        };
        let snapshot = session_processes();
        let tools = &mut self.tools;
        let mut group = self
            .exit
            .observe(&snapshot, &context, &mut |process| tools.recognise(process));
        if !group.ours.is_empty() && !may_interrupt {
            let commands = package_service::commands();
            if !commands.is_empty() {
                let line = format!("正在沙箱中运行 {}", commands.join("、"));
                group.work.push(line);
            }
            let turns = match self.turns {
                Some((at, turns)) if at.elapsed() < TURNS_EVERY => turns,
                _ => {
                    let tree = &group.tree;
                    let turns = self
                        .sessions
                        .active(group.since(), &|pid| tree.contains(&pid));
                    self.turns = Some((Instant::now(), turns));
                    turns
                }
            };
            group.answering(turns);
        }
        let pids: HashSet<u32> = group.pids().into_iter().collect();
        let sight = Sight {
            window: !proxy::main_windows(&pids).is_empty(),
            dialog: !modal_dialogs(&pids).is_empty(),
            may_interrupt,
            now: self.started.elapsed(),
        };
        self.exit.next(&snapshot, &group, sight)
    }

    /// Carry out what [`look`](Self::look) decided. Returns at once.
    pub fn act(&mut self, act: Act) {
        match act {
            Act::Nothing => {}
            Act::AskToClose(pids) => {
                // A window that does not take the request stays open, which
                // is what the next look goes by.
                if let Err(cause) = proxy::request_exit(&pids.into_iter().collect()) {
                    eprintln!("{cause:#}");
                }
            }
            Act::End(processes) => {
                let mut result = Ok(());
                for process in &processes {
                    result = result.and(end_official_process(process));
                }
                self.exit.ended(result);
            }
        }
    }

    /// Open the apps again that ran before and do not run now. Only what
    /// Windows shows running afterwards is called restored.
    pub fn reopen(&self) -> Reopened {
        let mut reopened = Reopened::default();
        if !self.was_running() {
            return reopened;
        }
        let package = match package_runtime::detect() {
            Ok(Some(package)) => package,
            found => {
                let reason = match found {
                    Err(cause) => format!("{cause:#}"),
                    Ok(_) => "Windows 中已找不到官方安装".into(),
                };
                let line = not_reopened(self.product, &reason);
                reopened.unrestored.push(line);
                return reopened;
            }
        };
        let main = main_app(&package);
        for app in self.exit.apps() {
            // The update may have renamed the main entry.
            let is_main = app.eq_ignore_ascii_case(&self.main_app);
            let (id, name) = if is_main {
                (main.as_str(), self.product)
            } else {
                (app.as_str(), "Skydive")
            };
            let runs = |now: &[String]| now.iter().any(|app| app.eq_ignore_ascii_case(id));
            if runs(&running_now(&package)) {
                continue;
            }
            let opened = package.activate_app(id).map(|_| {
                wait_for(|| {
                    let now = running_now(&package);
                    // Skydive's entry may hand over to the running ChatGPT.
                    runs(&now) || (!is_main && !now.is_empty())
                })
            });
            match opened {
                Ok(true) => reopened.restored.push(name.into()),
                Ok(false) => reopened
                    .unrestored
                    .push(not_reopened(name, "没有看到它的进程")),
                Err(cause) => reopened
                    .unrestored
                    .push(not_reopened(name, &format!("{cause:#}"))),
            }
        }
        reopened
    }
}

/// Visible dialogs that block a window of `pids`: "save changes?", a file
/// picker. [`proxy::main_windows`] leaves out every window that has an owner,
/// so a dialog of a hidden window is only seen here. They are looked at and
/// nothing else: only the user can answer them.
fn modal_dialogs(pids: &HashSet<u32>) -> Vec<HWND> {
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        let windows = &mut *(data.0 as *mut Vec<HWND>);
        windows.push(window);
        true.into()
    }
    let mut windows: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM(&mut windows as *mut Vec<HWND> as isize),
        );
    }
    windows.retain(|window| is_modal_dialog(*window, pids));
    windows
}

/// Windows keeps the owner of a modal dialog disabled until it is answered.
/// A tooltip, a menu or a floating tool leaves its owner usable, and next to
/// a dialog it still differs in that it cannot be activated or is a tool
/// window.
fn is_modal_dialog(window: HWND, pids: &HashSet<u32>) -> bool {
    let floating = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    unsafe {
        let Ok(owner) = GetWindow(window, GW_OWNER) else {
            return false;
        };
        let mut pid = 0;
        GetWindowThreadProcessId(owner, Some(&mut pid));
        pids.contains(&pid)
            && IsWindowVisible(window).as_bool()
            && GetWindowLongPtrW(owner, GWL_STYLE) & WS_DISABLED.0 as isize != 0
            && GetWindowLongPtrW(window, GWL_EXSTYLE) & floating.0 as isize == 0
    }
}

fn not_reopened(name: &str, reason: &str) -> String {
    format!("{name} 没有自动重新打开（{reason}）。请从开始菜单启动它")
}

/// Application IDs of the package's desktop apps that run now.
fn running_now(package: &OfficialPackage) -> Vec<String> {
    let (main, desktop) = (main_app(package), package.desktop_programs());
    let context = Context {
        product: package.app_kind.display_name(),
        main_app: Some(&main),
        desktop: &desktop,
    };
    let mut now = Exit::default();
    now.observe(&session_processes(), &context, &mut |_| false);
    now.apps().to_vec()
}

fn main_app(package: &OfficialPackage) -> String {
    package
        .aumid
        .split_once('!')
        .map_or_else(String::new, |(_, app)| app.to_string())
}

fn wait_for(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + START_WAIT;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    true
}

/// Only with windows of this test process; none of them takes the focus
/// unless noted. Nothing here may call [`proxy::request_exit`]: Windows counts
/// the console the tests run in as a window of this process.
#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, FindWindowW, MessageBoxW, PostMessageW, ShowWindow, IDNO,
        MB_YESNOCANCEL, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND,
        WS_EX_DLGMODALFRAME, WS_POPUP,
    };

    const PLAIN: WINDOW_EX_STYLE = WINDOW_EX_STYLE(0);

    /// Hidden at first, and outside of the screen when shown.
    struct TestWindow(HWND);

    impl TestWindow {
        fn new(owner: HWND, style: WINDOW_STYLE, ex_style: WINDOW_EX_STYLE) -> Self {
            let window = unsafe {
                CreateWindowExW(
                    ex_style,
                    w!("Static"),
                    w!("codex-windows-cn test"),
                    WS_POPUP | style,
                    -32000,
                    -32000,
                    200,
                    100,
                    owner,
                    None,
                    None,
                    None,
                )
            };
            Self(window.expect("create a test window"))
        }

        /// A main window in the tray, blocked by a dialog or not.
        fn hidden_main(blocked: bool) -> Self {
            let style = if blocked {
                WS_DISABLED
            } else {
                WINDOW_STYLE(0)
            };
            Self::new(HWND::default(), style, PLAIN)
        }

        fn shown_over(owner: &TestWindow, ex_style: WINDOW_EX_STYLE) -> Self {
            let window = Self::new(owner.0, WINDOW_STYLE(0), ex_style);
            unsafe {
                let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
                assert!(IsWindowVisible(window.0).as_bool());
            }
            window
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    fn this_process() -> HashSet<u32> {
        HashSet::from([std::process::id()])
    }

    #[test]
    fn a_visible_dialog_that_blocks_a_hidden_window_is_found() {
        let main = TestWindow::hidden_main(true);
        let dialog = TestWindow::shown_over(&main, WS_EX_DLGMODALFRAME);
        assert!(modal_dialogs(&this_process()).contains(&dialog.0));
        // Why it needs a look of its own, and why it is never asked to close.
        let main_windows = proxy::main_windows(&this_process());
        assert!(!main_windows.contains(&dialog.0) && !main_windows.contains(&main.0));

        // The dialog of a program that is not to be ended holds up nothing.
        assert!(modal_dialogs(&HashSet::new()).is_empty());
        // Created, but not shown to anybody.
        let unseen = TestWindow::new(main.0, WINDOW_STYLE(0), WS_EX_DLGMODALFRAME);
        assert!(!modal_dialogs(&this_process()).contains(&unseen.0));
    }

    #[test]
    fn what_floats_over_a_window_without_blocking_it_is_no_dialog() {
        let tooltip = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let styles = [PLAIN, WS_EX_TOOLWINDOW, WS_EX_NOACTIVATE, tooltip];
        let usable = TestWindow::hidden_main(false);
        // The same next to a dialog, while that keeps the owner disabled.
        let blocked = TestWindow::hidden_main(true);
        for (owner, styles) in [(&usable, &styles[..]), (&blocked, &styles[1..])] {
            for style in styles {
                let window = TestWindow::shown_over(owner, *style);
                assert!(
                    !modal_dialogs(&this_process()).contains(&window.0),
                    "{style:?}"
                );
            }
        }
    }

    /// The same with a dialog Windows itself makes. This one can take the
    /// focus and plays the default sound, so it only runs when asked for.
    #[test]
    #[ignore = "Shows a message box of its own for a moment"]
    fn a_real_message_box_of_a_hidden_window_is_found() {
        const TITLE: PCWSTR = w!("codex-windows-cn message box test");
        let answer = std::thread::spawn(|| {
            let main = TestWindow::hidden_main(false);
            unsafe { MessageBoxW(main.0, w!("Closes by itself."), TITLE, MB_YESNOCANCEL) }
        });
        let find = || unsafe { FindWindowW(w!("#32770"), TITLE) };
        let found = wait_for(|| {
            find().is_ok_and(|dialog| modal_dialogs(&this_process()).contains(&dialog))
        });
        let closable =
            find().is_ok_and(|dialog| proxy::main_windows(&this_process()).contains(&dialog));
        // Answered before anything can fail, so that it never stays open.
        if let Ok(dialog) = find() {
            let no = WPARAM(IDNO.0 as usize);
            unsafe { PostMessageW(dialog, WM_COMMAND, no, LPARAM(0)) }.unwrap();
        }
        assert_eq!(answer.join().unwrap(), IDNO);
        assert!(found, "not seen as a dialog");
        assert!(!closable, "would have been asked to close");
    }
}
