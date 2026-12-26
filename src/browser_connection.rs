//! Browser connections of the official package during an update.
//!
//! A browser extension talks to ChatGPT through a small program from the
//! package that the browser starts. While it runs, Windows does not update
//! the package. It is asked to end the way Windows asks console programs to:
//! with Ctrl+C on its own console. The program may decline; it is never ended
//! by force, and the browser, its extensions and its settings stay as they
//! are. The browser starts the program again by itself a few seconds later.
//!
//! All of this runs in the user's session without administrator rights. The
//! elevated helper only watches whether the programs are gone.
use crate::official_package::{session_processes, WatchedProcess};
use crate::package_in_use::{browser_host_console, browser_hosts, reconnection, BrowserHost};
use anyhow::{bail, ensure, Context, Result};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::Console::{
    AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, GetConsoleProcessList,
    SetConsoleCtrlHandler, CTRL_C_EVENT,
};

/// Command line of the short-lived process that asks one connection to end:
/// `<flag> <process ID> <creation time>`.
pub const ASK_EXIT_FLAG: &str = "--ask-browser-host-exit";
const EXIT_WAIT: Duration = Duration::from_secs(3);
/// Browsers start the program again about five seconds after it ended.
const RETURN_WAIT: Duration = Duration::from_secs(20);

unsafe extern "system" fn ignore_ctrl_c(_: u32) -> BOOL {
    true.into()
}

/// Ask the browser connection `pid`, created at `created`, to end. Runs in a
/// process of its own: Ctrl+C reaches every program on the console it is
/// sent to, the sender included.
pub fn ask_to_exit(pid: u32, created: u64) -> Result<()> {
    // Held open, so that the process ID cannot be reused from here on.
    let host = WatchedProcess::open(pid).context("找不到浏览器扩展的连接程序")?;
    let allowed = browser_host_console(&session_processes(), pid, created)
        .context("这个进程不是官方安装的浏览器连接程序")?;
    unsafe {
        let _ = FreeConsole();
        AttachConsole(pid).context("连接程序没有可用的控制台")?;
        SetConsoleCtrlHandler(Some(ignore_ctrl_c), true).context("无法准备退出请求")?;
        let mut attached = [0u32; 64];
        let count = GetConsoleProcessList(&mut attached) as usize;
        let own = std::process::id();
        let only_the_connection = (1..=attached.len()).contains(&count)
            && attached[..count]
                .iter()
                .all(|other| *other == own || allowed.contains(other));
        if !only_the_connection {
            let _ = FreeConsole();
            bail!("连接程序的控制台里还有其他程序，没有发送退出请求");
        }
        GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0).context("无法发送退出请求")?;
    }
    let deadline = Instant::now() + EXIT_WAIT;
    while !host.exited() {
        ensure!(Instant::now() < deadline, "连接程序没有响应退出请求");
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Start [`ask_to_exit`] for `host` in a process of its own.
pub fn spawn_request(host: &BrowserHost) -> std::io::Result<Child> {
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    Command::new(std::env::current_exe()?)
        .arg(ASK_EXIT_FLAG)
        .arg(host.pid.to_string())
        .arg(host.created.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
}

/// The connections one update asked to end.
#[derive(Default)]
pub struct Released(Vec<(Option<String>, Child)>);

impl Released {
    /// Ask every connection running now. Returns at once; the caller watches
    /// the processes.
    pub fn ask_all(&mut self) {
        for host in browser_hosts(&session_processes()) {
            match spawn_request(&host) {
                Ok(child) => self.0.push((host.browser, child)),
                Err(cause) => eprintln!("无法请求浏览器连接程序退出：{cause}"),
            }
        }
    }

    /// Browsers whose connection did end on request.
    fn closed(&mut self) -> Vec<String> {
        let mut closed: Vec<String> = Vec::new();
        for (browser, child) in &mut self.0 {
            let ended = matches!(child.try_wait(), Ok(Some(status)) if status.success());
            if let (true, Some(browser)) = (ended, browser.as_ref()) {
                if !closed.contains(browser) {
                    closed.push(browser.clone());
                }
            }
        }
        closed
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Wait until the browsers run their connections again: the ones that
    /// do, and the ones that still run without it.
    pub fn wait_for_return(&mut self) -> (Vec<String>, Vec<String>) {
        let closed = self.closed();
        let deadline = Instant::now() + RETURN_WAIT;
        loop {
            let (back, missing) = reconnection(&closed, &session_processes());
            if missing.is_empty() || Instant::now() >= deadline {
                return (back, missing);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
