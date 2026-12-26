//! Switching Windows to the new version of the official package while parts
//! of the old one run.
//!
//! Windows refuses to update a package in use (`0x80073D02`,
//! ERROR_PACKAGES_IN_USE). [`update_in_place`] keeps that moment short and
//! gives everything back:
//!
//! 1. The new version is unpacked next to the old one. Nothing is affected.
//! 2. Programs of the package that nobody can attribute to ChatGPT are waited
//!    for; whoever started them ends them.
//! 3. ChatGPT and Skydive are quit by the assistant window, in the user's own
//!    session and by the rules in [`crate::app_exit`]. Here is only watched
//!    whether they are gone.
//! 4. The switch is claimed. Up to here the user can cancel, from here on it
//!    finishes: exactly one of the two happens, however close they are.
//! 5. What can stop without losing anything and comes back stops for the
//!    switch: the package's own service when it runs no command, and the
//!    program a browser extension talks to. The browser itself stays open and
//!    starts that program again about five seconds later, so the switch has
//!    to fit in between.
//! 6. Whatever the result, the service is started again and its state is read
//!    back. Nothing is reported as restored without that.
//!
//! Nothing here ends a process. Only processes that run with this package's
//! identity count, the ones `tasklist /apps` lists under the package: an exe
//! that merely sits in the package folder, a portable copy, or an unrelated
//! program with the same file name never does.
//!
//! Std only, so the rules can be tested without Windows.
use crate::app_exit::{runs_desktop_program, Family, Sorted};
use std::time::Duration;

pub const PACKAGES_IN_USE: u32 = 0x8007_3D02;
/// ERROR_CANCELLED: the user stopped the update before the switch.
pub const CANCELLED: u32 = 0x8007_04C7;
/// Package family of the official app; process identities are compared with it.
pub const FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";
const NAME_PREFIX: &str = "openai.codex_";
const PUBLISHER_SUFFIX: &str = "_2p2nqsd0c76g0";
/// Programs Chrome-style browsers start for a native messaging host.
const SHELL_WRAPPERS: [&str; 2] = ["cmd.exe", "conhost.exe"];

/// One running process as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent: u32,
    /// Image file name, e.g. `extension-host.exe`.
    pub image: String,
    /// Full path of the image; empty when it could not be read.
    pub path: String,
    /// Creation time in FILETIME ticks; 0 when it could not be read.
    pub created: u64,
    /// Application user model ID, only for processes with package identity.
    pub app: Option<String>,
}

/// What a blocking app is, for telling the user about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// ChatGPT (or Codex) itself.
    Main,
    Skydive,
    /// The native messaging host a browser extension starts.
    BrowserHost,
    /// Any other application of the package.
    Helper,
    /// A program from elsewhere that ChatGPT started and that runs with its
    /// identity, such as a tool server that did not end with it.
    Outside,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    pub app: String,
    pub kind: Kind,
    /// Distinct image names of its running processes.
    pub images: Vec<String>,
    /// Distinct programs outside the package that started them.
    pub launchers: Vec<String>,
}

/// What the description needs to know about the installed package.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// "ChatGPT" or "Codex".
    pub product: &'a str,
    /// Application ID of the main entry, from the registered manifest.
    pub main_app: Option<&'a str>,
    /// Full paths of the package's desktop programs: ChatGPT and Skydive.
    pub desktop: &'a [String],
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

fn is_app_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '.'
}

/// Whether a package full name or family is the official package's.
pub fn is_this_package(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(NAME_PREFIX) && lower.ends_with(PUBLISHER_SUFFIX)
}

/// Whether an executable path lies in the official package's own folder,
/// which only Windows writes to: `…\WindowsApps\<package full name>\…`.
pub fn is_package_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('\\').collect();
    !parts.contains(&"..")
        && parts
            .windows(3)
            .any(|part| part[0].eq_ignore_ascii_case("WindowsApps") && is_this_package(part[1]))
}

/// Application IDs of this package that Windows named in its error text,
/// in order and without duplicates. Accepts both the full package name and
/// the family (`OpenAI.Codex_2p2nqsd0c76g0!App`), in any language's sentence.
pub fn named_apps(text: &str) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    for (at, _) in text.match_indices('!') {
        let before = &text[..at];
        let start = before
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_name_char(*c))
            .last()
            .map_or(at, |(index, _)| index);
        let after = &text[at + 1..];
        let end = after
            .char_indices()
            .find(|(_, c)| !is_app_char(*c))
            .map_or(after.len(), |(index, _)| index);
        let app = after[..end].trim_end_matches('.');
        if !is_this_package(&text[start..at])
            || !app.starts_with(|c: char| c.is_ascii_alphabetic())
            || apps.iter().any(|known| known.eq_ignore_ascii_case(app))
        {
            continue;
        }
        apps.push(app.to_string());
    }
    apps
}

/// The application of this package a process runs as.
pub(crate) fn app_of(process: &ProcessInfo) -> Option<&str> {
    let (family, app) = process.app.as_deref()?.split_once('!')?;
    family.eq_ignore_ascii_case(FAMILY).then_some(app)
}

pub(crate) fn is_browser_host(app: &str) -> bool {
    app.to_ascii_lowercase().contains("nativehost")
}

pub(crate) fn kind(app: &str, context: &Context) -> Kind {
    if context
        .main_app
        .is_some_and(|main| main.eq_ignore_ascii_case(app))
    {
        Kind::Main
    } else if app.eq_ignore_ascii_case("Skydive") {
        Kind::Skydive
    } else if is_browser_host(app) {
        Kind::BrowserHost
    } else {
        Kind::Helper
    }
}

/// The parent of `child`. A parent created after its child is a reused
/// process ID, not the program that started it.
pub(crate) fn parent_of<'a>(
    snapshot: &'a [ProcessInfo],
    child: &ProcessInfo,
) -> Option<&'a ProcessInfo> {
    let parent = snapshot
        .iter()
        .find(|p| p.pid == child.parent && p.pid != child.pid)?;
    (parent.created != 0 && child.created != 0 && parent.created <= child.created).then_some(parent)
}

fn is_shell_wrapper(process: &ProcessInfo) -> bool {
    app_of(process).is_none()
        && SHELL_WRAPPERS
            .iter()
            .any(|name| process.image.eq_ignore_ascii_case(name))
}

/// The program outside the package that started `process`, looking through
/// the command shell a browser uses for native hosts.
pub(crate) fn launcher(snapshot: &[ProcessInfo], process: &ProcessInfo) -> Option<String> {
    let mut child = process;
    for _ in 0..8 {
        let parent = parent_of(snapshot, child)?;
        if app_of(parent).is_some() {
            return None;
        }
        if !is_shell_wrapper(parent) {
            return Some(parent.image.clone());
        }
        child = parent;
    }
    None
}

/// One browser connection: the program an extension talks to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserHost {
    pub pid: u32,
    pub created: u64,
    /// The browser that started it, when it could be found.
    pub browser: Option<String>,
}

/// The browser connections of this package running in `snapshot`.
pub fn browser_hosts(snapshot: &[ProcessInfo]) -> Vec<BrowserHost> {
    snapshot
        .iter()
        .filter(|process| app_of(process).is_some_and(is_browser_host))
        .map(|process| BrowserHost {
            pid: process.pid,
            created: process.created,
            browser: launcher(snapshot, process),
        })
        .collect()
}

/// Processes that may share a console with the browser connection `pid`: the
/// connection itself, others of its kind, and the command shell the browser
/// started it through. `None` unless `pid` still is the browser connection
/// created at `created`; a reused process ID is refused.
pub fn browser_host_console(snapshot: &[ProcessInfo], pid: u32, created: u64) -> Option<Vec<u32>> {
    let host = snapshot.iter().find(|p| p.pid == pid)?;
    if created == 0 || host.created != created || !app_of(host).is_some_and(is_browser_host) {
        return None;
    }
    let mut allowed: Vec<u32> = browser_hosts(snapshot)
        .iter()
        .map(|host| host.pid)
        .collect();
    let mut child = host;
    while let Some(parent) = parent_of(snapshot, child) {
        if !is_shell_wrapper(parent) || allowed.contains(&parent.pid) {
            break;
        }
        allowed.push(parent.pid);
        child = parent;
    }
    Some(allowed)
}

/// Which browsers from `closed` run their connection again, and which still
/// run without it. A browser the user closed meanwhile is in neither list.
pub fn reconnection(closed: &[String], snapshot: &[ProcessInfo]) -> (Vec<String>, Vec<String>) {
    let hosts = browser_hosts(snapshot);
    let mut back = Vec::new();
    let mut missing = Vec::new();
    for browser in closed {
        let connected = hosts.iter().any(|host| {
            host.browser
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(browser))
        });
        if connected {
            push_unique(&mut back, browser);
        } else if snapshot
            .iter()
            .any(|process| process.image.eq_ignore_ascii_case(browser))
        {
            push_unique(&mut missing, browser);
        }
    }
    (back, missing)
}

/// Programs the process `pid` started that still run. The console window
/// host Windows adds to console programs is not one of them.
pub fn commands_of(snapshot: &[ProcessInfo], pid: u32) -> Vec<String> {
    let started = snapshot
        .iter()
        .find(|process| process.pid == pid)
        .map_or(0, |process| process.created);
    let mut commands = Vec::new();
    for process in snapshot {
        // An older process belongs to an earlier owner of the same ID; an
        // unknown time counts, so that nothing running is overlooked.
        let older = process.created != 0 && process.created < started;
        if process.parent == pid
            && process.pid != pid
            && !older
            && !process.image.eq_ignore_ascii_case("conhost.exe")
        {
            push_unique(&mut commands, &process.image);
        }
    }
    commands
}

pub(crate) fn push_unique(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|known| known.eq_ignore_ascii_case(value)) {
        list.push(value.to_string());
    }
}

/// Every application of this package running in `snapshot`.
pub fn running_apps(snapshot: &[ProcessInfo], context: &Context) -> Vec<Blocker> {
    apps_among(snapshot, snapshot, context)
}

/// The applications `processes`, a part of `snapshot`, run as.
fn apps_among(
    processes: &[ProcessInfo],
    snapshot: &[ProcessInfo],
    context: &Context,
) -> Vec<Blocker> {
    let mut found: Vec<Blocker> = Vec::new();
    for process in processes {
        let Some(app) = app_of(process) else {
            continue;
        };
        let kind = match kind(app, context) {
            // The package's command-line program with ChatGPT's application
            // ID. Quitting ChatGPT would not end it.
            Kind::Main | Kind::Skydive
                if !context.desktop.is_empty() && !runs_desktop_program(process, context) =>
            {
                if process.path.is_empty() || is_package_path(&process.path) {
                    Kind::Helper
                } else {
                    Kind::Outside
                }
            }
            kind => kind,
        };
        let index = match found
            .iter()
            .position(|blocker| blocker.kind == kind && blocker.app.eq_ignore_ascii_case(app))
        {
            Some(index) => index,
            None => {
                found.push(Blocker {
                    app: app.to_string(),
                    kind,
                    images: Vec::new(),
                    launchers: Vec::new(),
                });
                found.len() - 1
            }
        };
        let blocker = &mut found[index];
        push_unique(&mut blocker.images, &process.image);
        if !matches!(blocker.kind, Kind::Main | Kind::Skydive) {
            if let Some(name) = launcher(snapshot, process) {
                push_unique(&mut blocker.launchers, &name);
            }
        }
    }
    found
}

/// One line per blocking app: what it is and how the user ends it.
pub fn describe(blocker: &Blocker, context: &Context) -> String {
    let images = blocker.images.join("、");
    let started_by = if blocker.launchers.is_empty() {
        String::new()
    } else {
        format!("，由 {} 启动", blocker.launchers.join("、"))
    };
    let product = context.product;
    match blocker.kind {
        Kind::Main => format!("{product}（{images}）：请退出，包括系统托盘里的图标"),
        Kind::Skydive => format!("Skydive（{images}）：请退出 Skydive"),
        Kind::BrowserHost => format!(
            "浏览器扩展的连接程序（{images}{started_by}）：请在该浏览器中暂时停用 {product} 扩展，更新后再启用"
        ),
        Kind::Helper => format!(
            "{product} 附带的程序 {}（{images}{started_by}）：启动它的程序用完后会结束",
            blocker.app
        ),
        Kind::Outside => format!(
            "{product} 启动的其他程序（{images}{started_by}）：仍以 {product} 的身份运行，请等它结束或退出它"
        ),
    }
}

fn list(found: &[Blocker], context: &Context) -> String {
    found
        .iter()
        .map(|blocker| format!("· {}", describe(blocker, context)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where the update stands, for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The administrator helper verifies its own copy of the package.
    Checking,
    /// Windows unpacks the new version next to the old one.
    Preparing,
    /// Something has to end that only the user may end.
    Waiting {
        /// It runs as ChatGPT itself.
        app: bool,
    },
    /// Only ChatGPT and Skydive are left. The assistant window quits them:
    /// it runs in the user's session without administrator rights.
    Closing,
    /// Browser connections have to end now. The assistant window asks them:
    /// it runs in the user's session without administrator rights.
    Releasing,
    Installing,
    Restoring,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Step::Checking => "checking",
            Step::Preparing => "preparing",
            Step::Waiting { app: false } => "waiting",
            Step::Waiting { app: true } => "waiting-app",
            Step::Closing => "closing",
            Step::Releasing => "releasing",
            Step::Installing => "installing",
            Step::Restoring => "restoring",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            Step::Checking,
            Step::Preparing,
            Step::Waiting { app: false },
            Step::Waiting { app: true },
            Step::Closing,
            Step::Releasing,
            Step::Installing,
            Step::Restoring,
        ]
        .into_iter()
        .find(|step| step.name() == name)
    }

    /// The switch was not claimed yet, so the user can still turn back.
    pub fn cancellable(self) -> bool {
        matches!(
            self,
            Step::Checking | Step::Preparing | Step::Waiting { .. } | Step::Closing
        )
    }
}

/// How the user ended the update before the switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    /// The assistant window that asked for the install is gone.
    Closed,
    /// It cannot be told whether the user cancelled, so nothing is installed.
    Unclear,
}

/// Result of stopping the package's own service for the switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServicePause {
    /// Not installed or not running: nothing to stop or to start again.
    NotRunning,
    Paused,
    /// Left alone or did not stop. `asked`: Windows was asked to stop it, so
    /// it may still stop later and has to be started again.
    Failed {
        reason: String,
        asked: bool,
    },
}

/// Windows' side of [`update_in_place`].
pub trait DeployEnv {
    /// Unpack the new version next to the old one. `Some` when Windows
    /// refuses for a reason that also rules out the switch.
    fn stage(&mut self) -> Option<(u32, String)>;
    /// The registration reached the target meanwhile, for example through
    /// ChatGPT's own update.
    fn already_current(&mut self) -> bool;
    /// Ask Windows to switch; the HRESULT (0 on success) and Windows' text.
    fn deploy(&mut self) -> (u32, String);
    fn processes(&mut self) -> Vec<ProcessInfo>;
    /// Programs the package's service runs right now; stopping it would cut
    /// them off.
    fn service_commands(&mut self) -> Vec<String>;
    fn pause_service(&mut self) -> ServicePause;
    /// Start the service again; `Ok` only once Windows reports it running.
    fn resume_service(&mut self) -> Result<(), String>;
    /// The user cancelled or is gone. Cancelling has no effect any more
    /// while the switch is claimed.
    fn stop(&mut self) -> Option<Stop>;
    /// Claim the switch. `Err` when the user was faster; after `Ok` a cancel
    /// is refused until [`release_claim`](Self::release_claim).
    fn claim_switch(&mut self) -> Result<(), Stop>;
    /// Nothing was installed and it goes on waiting: cancelling works again.
    fn release_claim(&mut self);
    fn report(&mut self, step: Step, message: &str);
    fn sleep(&mut self, duration: Duration);
    /// Time since the update started.
    fn elapsed(&self) -> Duration;
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Calls to Windows' installer in all.
    pub attempts: u32,
    /// Of these, how many may end browser connections by asking them.
    pub releases: u32,
    /// Total time spent waiting for the user.
    pub wait: Duration,
    pub poll: Duration,
    /// How long a browser connection may take to end after it was asked.
    pub release: Duration,
    pub release_poll: Duration,
    /// Browsers start a connection again about five seconds after it ended.
    /// Only a longer absence means the user paused the extension.
    pub reconnect: Duration,
}

pub const LIMITS: Limits = Limits {
    attempts: 6,
    releases: 3,
    wait: Duration::from_secs(30 * 60),
    poll: Duration::from_millis(500),
    release: Duration::from_secs(8),
    release_poll: Duration::from_millis(100),
    reconnect: Duration::from_secs(8),
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Windows' last answer; 0 means it reported success.
    pub code: u32,
    pub text: String,
    /// Why the switch did not happen, when that is not Windows' last answer.
    pub in_use: Option<String>,
    /// The user stopped it; nothing was installed.
    pub cancelled: bool,
    /// Stopped for the switch and confirmed to be running again.
    pub restored: Vec<String>,
    /// Stopped for the switch and not running again, with what to do.
    pub unrestored: Vec<String>,
}

impl Outcome {
    fn windows(code: u32, text: String) -> Self {
        Self {
            code,
            text,
            ..Self::default()
        }
    }

    fn not_installed(code: u32, message: String) -> Self {
        Self {
            code,
            in_use: Some(message),
            ..Self::default()
        }
    }
}

const SERVICE: &str = "沙箱服务";
const KEPT: &str = "已校验的安装包仍保留，可以再次更新。";

/// Update the package for this user and give back what was stopped for it.
/// See the module description for the order and the rules.
pub fn update_in_place(env: &mut dyn DeployEnv, context: &Context, limits: Limits) -> Outcome {
    let mut switch = Switch {
        env,
        context,
        limits,
        family: Family::default(),
        claimed: false,
        service: Service::Untouched,
        waiting_since: None,
        shown: None,
    };
    let mut outcome = switch.run();
    if switch.service == Service::Untouched {
        return outcome;
    }
    switch.show(Step::Restoring, "正在恢复更新前运行的服务");
    match switch.env.resume_service() {
        Ok(()) => outcome.restored.push(SERVICE.into()),
        Err(reason) => outcome.unrestored.push(format!(
            "{SERVICE}还没有恢复运行（{reason}）。请重启电脑，或在 Windows“服务”中启动它"
        )),
    }
    outcome
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Service {
    Untouched,
    /// Stopped for the switch; has to be started again.
    Paused,
    /// Started again during a wait.
    Resumed,
    /// Starting it again during a wait failed; tried once more at the end.
    Stuck,
}

struct Switch<'e, 'c> {
    env: &'e mut (dyn DeployEnv + 'e),
    context: &'c Context<'c>,
    limits: Limits,
    family: Family,
    claimed: bool,
    service: Service,
    waiting_since: Option<Duration>,
    shown: Option<(Step, String)>,
}

impl Switch<'_, '_> {
    /// Publish a step once, not on every poll.
    fn show(&mut self, step: Step, message: &str) {
        if self
            .shown
            .as_ref()
            .is_some_and(|(known, text)| *known == step && text == message)
        {
            return;
        }
        self.env.report(step, message);
        self.shown = Some((step, message.to_string()));
    }

    fn run(&mut self) -> Outcome {
        if let Some(stop) = self.env.stop() {
            return stopped(stop);
        }
        self.show(
            Step::Preparing,
            &format!("正在准备新版，{} 仍可继续使用", self.context.product),
        );
        if let Some((code, text)) = self.env.stage() {
            return Outcome::windows(code, text);
        }
        let mut attempts = 0;
        // The connections do not end when asked, or come back too early every
        // time: the user has to pause the extension.
        let mut by_hand = false;
        let mut clear_since: Option<Duration> = None;
        loop {
            if let Some(stop) = self.env.stop() {
                return stopped(stop);
            }
            let snapshot = self.env.processes();
            let Sorted { ours, others } = self.family.sort(&snapshot, self.context);
            let mut needs_user = apps_among(&others, &snapshot, self.context);
            if by_hand {
                needs_user.extend(
                    running_apps(&snapshot, self.context)
                        .into_iter()
                        .filter(|blocker| blocker.kind == Kind::BrowserHost),
                );
            }
            // ChatGPT is closed last, when nothing else is left to wait for.
            // Until then its service may run commands for it; the window
            // counts them as ChatGPT's work.
            let commands = if ours.is_empty() {
                self.env.service_commands()
            } else {
                Vec::new()
            };
            let waits = if !needs_user.is_empty() || !commands.is_empty() {
                let app = needs_user.iter().any(|blocker| blocker.kind == Kind::Main);
                let lines = waiting_for(&needs_user, &commands, self.context);
                Some((Step::Waiting { app }, lines))
            } else if !ours.is_empty() {
                Some((Step::Closing, format!("正在退出 {}", self.context.product)))
            } else {
                None
            };
            if let Some((step, lines)) = waits {
                clear_since = None;
                if let Some(ended) = self.wait(step, &lines) {
                    return ended;
                }
                continue;
            }
            if by_hand {
                let now = self.env.elapsed();
                let since = *clear_since.get_or_insert(now);
                if now.saturating_sub(since) < self.limits.reconnect {
                    self.release_claim();
                    self.show(
                        Step::Waiting { app: false },
                        "浏览器扩展已断开，正在确认它不会马上重新连接。",
                    );
                    self.env.sleep(self.limits.poll);
                    continue;
                }
            }

            // Checked before anything is stopped: ChatGPT may have finished an
            // update of its own when the user quit it.
            if self.env.already_current() {
                return Outcome::windows(0, String::new());
            }

            if !self.claimed {
                if let Err(stop) = self.env.claim_switch() {
                    return stopped(stop);
                }
                self.claimed = true;
            }
            self.show(Step::Installing, SWITCHING);
            let mut service_problem = None;
            match self.env.pause_service() {
                ServicePause::NotRunning => {}
                ServicePause::Paused => self.service = Service::Paused,
                ServicePause::Failed { reason, asked } => {
                    if asked {
                        self.service = Service::Paused;
                    }
                    service_problem = Some(reason);
                }
            }
            if !browser_hosts(&self.env.processes()).is_empty() && !self.release_browser_hosts() {
                by_hand = true;
                continue;
            }

            attempts += 1;
            self.show(Step::Installing, SWITCHING);
            let (code, text) = self.env.deploy();
            if code != PACKAGES_IN_USE {
                return Outcome::windows(code, text);
            }
            let found = running_apps(&self.env.processes(), self.context);
            if attempts >= self.limits.attempts {
                return Outcome {
                    text: text.clone(),
                    ..Outcome::not_installed(
                        code,
                        still_in_use(&found, &named_apps(&text), service_problem, self.context),
                    )
                };
            }
            by_hand = by_hand || attempts >= self.limits.releases;
            clear_since = None;
            self.env.sleep(self.limits.poll);
        }
    }

    /// Ask for the browser connections to end and watch until they have.
    fn release_browser_hosts(&mut self) -> bool {
        // Always published, also when the same text was shown last: the
        // window acts on each request.
        self.env.report(Step::Releasing, SWITCHING);
        self.shown = None;
        let asked = self.env.elapsed();
        loop {
            self.env.sleep(self.limits.release_poll);
            if browser_hosts(&self.env.processes()).is_empty() {
                return true;
            }
            if self.env.elapsed().saturating_sub(asked) >= self.limits.release {
                return false;
            }
        }
    }

    /// Before the window offers to cancel again.
    fn release_claim(&mut self) {
        if self.claimed {
            self.env.release_claim();
            self.claimed = false;
        }
    }

    /// One poll of waiting for something to end; `Some` when the time is up.
    /// The service does not stay stopped meanwhile.
    fn wait(&mut self, step: Step, lines: &str) -> Option<Outcome> {
        self.release_claim();
        if self.service == Service::Paused {
            self.service = match self.env.resume_service() {
                Ok(()) => Service::Resumed,
                Err(_) => Service::Stuck,
            };
        }
        let now = self.env.elapsed();
        let since = *self.waiting_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.limits.wait {
            let minutes = self.limits.wait.as_secs() / 60;
            return Some(Outcome::not_installed(
                PACKAGES_IN_USE,
                format!("等待了 {minutes} 分钟仍不能切换，没有更新：\n{lines}\n{KEPT}"),
            ));
        }
        self.show(step, lines);
        self.env.sleep(self.limits.poll);
        None
    }
}

/// What the user has to end or wait for, one line each.
fn waiting_for(found: &[Blocker], commands: &[String], context: &Context) -> String {
    let mut lines = list(found, context);
    if !commands.is_empty() {
        if !lines.is_empty() {
            lines.push('\n');
        }
        lines.push_str(&format!(
            "· {SERVICE}正在运行 {}：请等它完成，或在对应的任务中停止",
            commands.join("、")
        ));
    }
    lines
}

const SWITCHING: &str = "正在切换到新版，通常几秒完成";

fn stopped(stop: Stop) -> Outcome {
    let head = match stop {
        Stop::Cancelled => "已取消，没有更新",
        Stop::Closed => "助手窗口已关闭，没有更新",
        Stop::Unclear => "无法确认是否已取消，为安全起见没有更新",
    };
    Outcome {
        cancelled: stop != Stop::Unclear,
        ..Outcome::not_installed(CANCELLED, format!("{head}。{KEPT}"))
    }
}

fn still_in_use(
    found: &[Blocker],
    named: &[String],
    service_problem: Option<String>,
    context: &Context,
) -> String {
    let mut message =
        String::from("Windows 仍提示旧版正在使用（0x80073D02），多次尝试后没有更新。");
    if !found.is_empty() {
        message.push_str(&format!("仍在运行：\n{}\n", list(found, context)));
    } else if !named.is_empty() {
        message.push_str(&format!(
            "Windows 点名的是 {}，但助手没有找到它们的进程。",
            named.join("、")
        ));
    } else {
        message.push_str("Windows 没有说明是哪个程序。");
    }
    if let Some(reason) = service_problem {
        message.push_str(&format!("{SERVICE}没有停止：{reason}。"));
    }
    message.push_str(KEPT);
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "OpenAI.Codex_2p2nqsd0c76g0!CodexChromeNativeHost";
    const MAIN: &str = "OpenAI.Codex_2p2nqsd0c76g0!App";
    const CONTEXT: Context = Context {
        product: "ChatGPT",
        main_app: Some("App"),
        desktop: &[],
    };
    const PACKAGE: &str =
        r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1215.9514.0_x64__2p2nqsd0c76g0\app";

    /// Programs with an application ID come from the package folder.
    fn process(pid: u32, parent: u32, image: &str, created: u64, app: Option<&str>) -> ProcessInfo {
        let dir = if app.is_some() { PACKAGE } else { r"C:\Apps" };
        ProcessInfo {
            pid,
            parent,
            image: image.into(),
            path: format!(r"{dir}\{image}"),
            created,
            app: app.map(str::to_string),
        }
    }

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// The machine from the bug report: Ego started the extension host through
    /// cmd.exe; T3 Code started node_repl.exe from the package folder without
    /// package identity; a portable ChatGPT and an unrelated program with the
    /// host's file name also run.
    fn reported_machine() -> Vec<ProcessInfo> {
        vec![
            process(100, 4, "ego.exe", 10, None),
            process(200, 100, "cmd.exe", 20, None),
            process(27200, 200, "extension-host.exe", 30, Some(HOST)),
            process(300, 4, "T3 Code.exe", 10, None),
            process(310, 300, "node_repl.exe", 40, None),
            process(400, 4, "ChatGPT.exe", 10, None),
            process(
                500,
                4,
                "extension-host.exe",
                10,
                Some("Other.App_8wekyb3d8bbwe!Host"),
            ),
        ]
    }

    #[test]
    fn windows_names_apps_by_full_name_or_family_in_any_language() {
        let english = "error 0x80073D02: Unable to install because the following apps need to be closed OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0!CodexChromeNativeHost.";
        assert_eq!(named_apps(english), ["CodexChromeNativeHost"]);
        let chinese = "无法安装，因为需要关闭以下应用: OpenAI.Codex_2p2nqsd0c76g0!App OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0!CodexChromeNativeHost。";
        assert_eq!(named_apps(chinese), ["App", "CodexChromeNativeHost"]);
        let repeated = format!("{HOST}, {HOST}; openai.codex_2P2NQSD0C76G0!codexchromenativehost");
        assert_eq!(named_apps(&repeated), ["CodexChromeNativeHost"]);
        for other in [
            "Microsoft.WindowsTerminal_1.18.3181.0_x64__8wekyb3d8bbwe!App",
            "OpenAI.Codex_26.1215.5372.0_x64__8wekyb3d8bbwe!App",
            "Fake.OpenAI.Codex_2p2nqsd0c76g0!App",
            "OpenAI.Codex_2p2nqsd0c76g0!",
            "OpenAI.Codex_2p2nqsd0c76g0!9App",
            "nothing here!",
            "",
        ] {
            assert!(named_apps(other).is_empty(), "{other}");
        }
    }

    #[test]
    fn only_processes_with_the_package_identity_count() {
        let found = running_apps(&reported_machine(), &CONTEXT);
        assert_eq!(
            found,
            [Blocker {
                app: "CodexChromeNativeHost".into(),
                kind: Kind::BrowserHost,
                images: vec!["extension-host.exe".into()],
                launchers: vec!["ego.exe".into()],
            }]
        );
        let line = describe(&found[0], &CONTEXT);
        assert!(line.contains("extension-host.exe"), "{line}");
        assert!(line.contains("由 ego.exe 启动"), "{line}");
        for absent in ["T3", "node_repl", "cmd.exe"] {
            assert!(!line.contains(absent), "{line}");
        }
    }

    #[test]
    fn a_tool_that_outlives_chatgpt_is_not_called_a_part_of_it() {
        let desktop = [format!(r"{PACKAGE}\ChatGPT.exe")];
        let context = Context {
            desktop: &desktop,
            ..CONTEXT
        };
        let mut tool = process(70, 102, "gflow.exe", 80, Some(MAIN));
        tool.path = r"C:\Users\me\bin\gflow.exe".into();
        let codex = process(22, 20, "codex.exe", 61, Some(MAIN));
        let found = running_apps(&[tool, codex], &context);
        let kinds: Vec<Kind> = found.iter().map(|blocker| blocker.kind).collect();
        assert_eq!(kinds, [Kind::Outside, Kind::Helper]);
        let line = describe(&found[0], &context);
        assert!(
            line.contains("ChatGPT 启动的其他程序（gflow.exe）"),
            "{line}"
        );
        assert!(line.contains("请等它结束或退出它"), "{line}");
    }

    #[test]
    fn apps_are_told_apart_and_launchers_need_a_real_parent() {
        let sky = "OpenAI.Codex_2p2nqsd0c76g0!Skydive";
        let tool = "OpenAI.Codex_2p2nqsd0c76g0!Tool";
        let snapshot = vec![
            process(1, 0, "explorer.exe", 1, None),
            process(2, 1, "ChatGPT.exe", 5, Some(MAIN)),
            process(3, 2, "ChatGPT.exe", 6, Some(MAIN)),
            process(4, 1, "ChatGPT.exe", 7, Some(sky)),
            // Started by ChatGPT itself: no outside launcher.
            process(5, 2, "tool.exe", 8, Some(tool)),
            // Parent ID reused by a newer process: not its launcher.
            process(6, 9, "tool.exe", 8, Some(tool)),
            process(9, 1, "newer.exe", 50, None),
        ];
        let found = running_apps(&snapshot, &CONTEXT);
        let kinds: Vec<_> = found.iter().map(|b| (b.app.as_str(), b.kind)).collect();
        assert_eq!(
            kinds,
            [
                ("App", Kind::Main),
                ("Skydive", Kind::Skydive),
                ("Tool", Kind::Helper)
            ]
        );
        assert_eq!(found[0].images, ["ChatGPT.exe"]);
        assert!(found[2].launchers.is_empty());
        assert!(describe(&found[0], &CONTEXT).contains("请退出"));
        assert!(describe(&found[1], &CONTEXT).contains("请退出 Skydive"));
    }

    #[test]
    fn only_the_exact_browser_connection_and_its_shell_may_share_the_console() {
        let machine = reported_machine();
        assert_eq!(
            browser_hosts(&machine),
            [BrowserHost {
                pid: 27200,
                created: 30,
                browser: Some("ego.exe".into())
            }]
        );
        // Neither the browser nor anything above it is included.
        assert_eq!(
            browser_host_console(&machine, 27200, 30),
            Some(vec![27200, 200])
        );
        for (pid, created, why) in [
            (27200, 31, "the process ID was reused"),
            (27200, 0, "unknown creation time"),
            (100, 10, "the browser"),
            (310, 40, "T3 Code's program"),
            (500, 10, "another package"),
            (999, 1, "gone"),
        ] {
            assert_eq!(browser_host_console(&machine, pid, created), None, "{why}");
        }
        let main = vec![process(2, 1, "ChatGPT.exe", 5, Some(MAIN))];
        assert_eq!(browser_host_console(&main, 2, 5), None);
    }

    #[test]
    fn a_connection_counts_as_back_only_when_it_runs_again() {
        let closed = vec!["ego.exe".to_string()];
        let back = reported_machine();
        assert_eq!(reconnection(&closed, &back), (closed.clone(), vec![]));
        let without: Vec<_> = back.into_iter().filter(|p| p.pid != 27200).collect();
        assert_eq!(reconnection(&closed, &without), (vec![], closed.clone()));
        // The user closed the browser meanwhile: neither back nor missing.
        let no_browser: Vec<_> = without.into_iter().filter(|p| p.pid != 100).collect();
        assert_eq!(reconnection(&closed, &no_browser), (vec![], vec![]));
    }

    #[test]
    fn the_service_is_busy_only_with_programs_it_started_itself() {
        let snapshot = vec![
            process(700, 4, "sandbox-service.exe", 20, None),
            process(701, 700, "conhost.exe", 21, None),
        ];
        assert!(commands_of(&snapshot, 700).is_empty());
        let mut working = snapshot;
        working.push(process(702, 700, "git.exe", 30, None));
        working.push(process(703, 700, "git.exe", 31, None));
        working.push(process(704, 700, "unknown.exe", 0, None));
        // Started by an earlier process with the same ID.
        working.push(process(705, 700, "old.exe", 10, None));
        assert_eq!(commands_of(&working, 700), ["git.exe", "unknown.exe"]);
    }

    #[test]
    fn only_windows_own_package_folder_counts_as_the_package() {
        let package = "OpenAI.Codex_26.1215.9514.0_x64__2p2nqsd0c76g0";
        let service = format!(r"C:\Program Files\WindowsApps\{package}\app\resources\service.exe");
        assert!(is_package_path(&service));
        for other in [
            r"C:\Program Files\WindowsApps\OpenAI.Codex_1.0.0.0_x64__8wekyb3d8bbwe\service.exe",
            r"C:\Windows\System32\svchost.exe",
            r"D:\Tools\OpenAI.Codex_26.1215.9514.0_x64__2p2nqsd0c76g0\service.exe",
            "",
        ] {
            assert!(!is_package_path(other), "{other}");
        }
        let escaped = format!(r"C:\Program Files\WindowsApps\{package}\..\Other\service.exe");
        assert!(!is_package_path(&escaped));
    }

    #[test]
    fn steps_survive_the_way_to_the_window() {
        for step in [
            Step::Checking,
            Step::Preparing,
            Step::Waiting { app: false },
            Step::Waiting { app: true },
            Step::Closing,
            Step::Releasing,
            Step::Installing,
            Step::Restoring,
        ] {
            assert_eq!(Step::from_name(step.name()), Some(step));
        }
        assert_eq!(Step::from_name("done"), None);
        assert!(Step::Waiting { app: true }.cancellable());
        assert!(Step::Closing.cancellable());
        assert!(!Step::Installing.cancellable());
    }

    const IN_USE_TEXT: &str = "Unable to install because the following apps need to be closed OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0!CodexChromeNativeHost.";

    /// A simulated computer with a clock. Windows refuses the switch while
    /// ChatGPT, the browser connection or the service runs.
    struct World {
        clock: Duration,
        /// ChatGPT runs until then: the window needs that long to quit it.
        main_until: Duration,
        /// The package's command-line program, started by T3 Code with
        /// ChatGPT's application ID, runs until then.
        tool_until: Duration,
        /// The browser connection runs from then on; `None`: no extension.
        host_from: Option<Duration>,
        /// It ends when asked.
        host_obeys: bool,
        /// The user pauses the extension.
        extension_off: Option<Duration>,
        /// From the call until Windows looks for programs in use.
        switch_time: Duration,
        service_running: bool,
        service_busy_until: Duration,
        service_starts: bool,
        /// Stopping the service fails; whether Windows was asked to.
        service_refuses: Option<bool>,
        stage: Option<(u32, String)>,
        /// Windows' answer when nothing it can see is in the way.
        answer: (u32, String),
        /// ChatGPT's own update finishes then.
        updated_at: Option<Duration>,
        stop_at: Option<(Duration, Stop)>,
        /// The user cancels between the last look and the claim.
        cancels_at_claim: bool,
        claimed: bool,
        log: Vec<(Duration, &'static str)>,
        reports: Vec<(Step, String)>,
    }

    impl World {
        fn idle() -> Self {
            Self {
                clock: Duration::ZERO,
                main_until: Duration::ZERO,
                tool_until: Duration::ZERO,
                host_from: None,
                host_obeys: true,
                extension_off: None,
                switch_time: secs(2),
                service_running: false,
                service_busy_until: Duration::ZERO,
                service_starts: true,
                service_refuses: None,
                stage: None,
                answer: (0, String::new()),
                updated_at: None,
                stop_at: None,
                cancels_at_claim: false,
                claimed: false,
                log: Vec::new(),
                reports: Vec::new(),
            }
        }

        /// The browser connection and the service run, ChatGPT does not.
        fn reported() -> Self {
            Self {
                host_from: Some(Duration::ZERO),
                service_running: true,
                ..Self::idle()
            }
        }

        fn main_runs(&self) -> bool {
            self.clock < self.main_until
        }

        fn host_runs(&self) -> bool {
            self.host_from.is_some_and(|from| from <= self.clock)
                && !self.extension_off.is_some_and(|off| off <= self.clock)
        }

        fn update(&mut self) -> Outcome {
            self.update_within(LIMITS)
        }

        fn update_within(&mut self, limits: Limits) -> Outcome {
            let desktop = [format!(r"{PACKAGE}\ChatGPT.exe")];
            let context = Context {
                desktop: &desktop,
                ..CONTEXT
            };
            update_in_place(self, &context, limits)
        }

        fn did(&self) -> Vec<&'static str> {
            self.log.iter().map(|(_, what)| *what).collect()
        }

        fn count(&self, what: &str) -> usize {
            self.log.iter().filter(|(_, done)| *done == what).count()
        }

        fn first(&self, what: &str) -> Duration {
            self.log
                .iter()
                .find(|(_, done)| *done == what)
                .map(|(at, _)| *at)
                .expect("it happened")
        }

        fn steps(&self) -> Vec<Step> {
            self.reports.iter().map(|(step, _)| *step).collect()
        }
    }

    impl DeployEnv for World {
        fn stage(&mut self) -> Option<(u32, String)> {
            self.log.push((self.clock, "stage"));
            self.stage.clone()
        }
        fn already_current(&mut self) -> bool {
            self.updated_at.is_some_and(|at| at <= self.clock)
        }
        fn deploy(&mut self) -> (u32, String) {
            self.log.push((self.clock, "deploy"));
            self.clock += self.switch_time;
            if self.main_runs() || self.host_runs() || self.service_running {
                (PACKAGES_IN_USE, IN_USE_TEXT.into())
            } else {
                self.answer.clone()
            }
        }
        fn processes(&mut self) -> Vec<ProcessInfo> {
            let mut running = reported_machine();
            if !self.host_runs() {
                running.retain(|process| process.pid != 27200);
            }
            if self.main_runs() {
                running.push(process(600, 4, "ChatGPT.exe", 50, Some(MAIN)));
            }
            if self.clock < self.tool_until {
                running.push(process(610, 300, "codex.exe", 60, Some(MAIN)));
            }
            running
        }
        fn service_commands(&mut self) -> Vec<String> {
            if self.service_running && self.clock < self.service_busy_until {
                vec!["git.exe".into()]
            } else {
                Vec::new()
            }
        }
        fn pause_service(&mut self) -> ServicePause {
            if !self.service_running {
                return ServicePause::NotRunning;
            }
            if let Some(asked) = self.service_refuses {
                return ServicePause::Failed {
                    reason: "没有响应停止请求".into(),
                    asked,
                };
            }
            self.log.push((self.clock, "pause"));
            self.service_running = false;
            ServicePause::Paused
        }
        fn resume_service(&mut self) -> Result<(), String> {
            self.log.push((self.clock, "resume"));
            if !self.service_starts {
                return Err("拒绝访问".into());
            }
            self.service_running = true;
            Ok(())
        }
        fn stop(&mut self) -> Option<Stop> {
            self.stop_at
                .filter(|(at, stop)| {
                    *at <= self.clock && !(self.claimed && *stop == Stop::Cancelled)
                })
                .map(|(_, stop)| stop)
        }
        fn claim_switch(&mut self) -> Result<(), Stop> {
            assert!(!self.claimed);
            if self.cancels_at_claim {
                return Err(Stop::Cancelled);
            }
            self.log.push((self.clock, "claim"));
            self.claimed = true;
            Ok(())
        }
        fn release_claim(&mut self) {
            assert!(self.claimed);
            self.log.push((self.clock, "release"));
            self.claimed = false;
        }
        fn report(&mut self, step: Step, message: &str) {
            // The window offers "取消" exactly while it still works.
            assert!(step == Step::Restoring || step.cancellable() != self.claimed);
            if step == Step::Releasing && self.host_runs() {
                self.log.push((self.clock, "ask"));
                if self.host_obeys {
                    // The browser starts it again after five seconds.
                    self.host_from = Some(self.clock + secs(5));
                }
            }
            self.reports.push((step, message.to_string()));
        }
        fn sleep(&mut self, duration: Duration) {
            self.clock += duration;
        }
        fn elapsed(&self) -> Duration {
            self.clock
        }
    }

    #[test]
    fn nothing_running_means_nothing_is_stopped_or_restored() {
        let mut world = World::idle();
        let outcome = world.update();
        assert_eq!(outcome, Outcome::default());
        assert_eq!(world.did(), ["stage", "claim", "deploy"]);
        assert_eq!(world.steps(), [Step::Preparing, Step::Installing]);
    }

    #[test]
    fn the_service_and_the_browser_connection_are_released_and_given_back() {
        let mut world = World::reported();
        let outcome = world.update();
        assert_eq!(outcome.code, 0, "{outcome:?}");
        assert_eq!(
            world.did(),
            ["stage", "claim", "pause", "ask", "deploy", "resume"]
        );
        assert_eq!(outcome.restored, ["沙箱服务"]);
        assert!(outcome.unrestored.is_empty());
        assert!(world.service_running);
        assert_eq!(
            world.steps(),
            [
                Step::Preparing,
                Step::Installing,
                Step::Releasing,
                Step::Installing,
                Step::Restoring
            ]
        );
    }

    #[test]
    fn chatgpt_is_closed_by_the_window_and_nothing_stops_before() {
        let mut world = World {
            main_until: secs(10),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome.code, 0, "{outcome:?}");
        for later in ["claim", "pause", "ask"] {
            assert!(world.first(later) >= secs(10), "{later}");
        }
        // One request to the window; the user has nothing to do.
        assert_eq!(world.steps()[..2], [Step::Preparing, Step::Closing]);
        assert!(!world
            .steps()
            .iter()
            .any(|step| matches!(step, Step::Waiting { .. })));
    }

    #[test]
    fn a_program_of_unknown_owner_is_waited_for_before_chatgpt_is_closed() {
        let mut world = World {
            main_until: secs(60),
            tool_until: secs(30),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome.code, 0, "{outcome:?}");
        let at = |wanted: Step| world.steps().iter().position(|step| *step == wanted);
        assert_eq!(at(Step::Waiting { app: false }), Some(1));
        assert_eq!(at(Step::Closing), Some(2));
        // Named with the program that started it, never "quit ChatGPT".
        let asked = &world.reports[1].1;
        assert!(asked.contains("codex.exe，由 T3 Code.exe 启动"), "{asked}");
        assert!(!asked.contains("请退出"), "{asked}");
    }

    #[test]
    fn cancelling_or_closing_the_window_stops_before_anything_is_stopped() {
        for (at, stop, head) in [
            (secs(3), Stop::Cancelled, "已取消，没有更新"),
            (secs(3), Stop::Closed, "助手窗口已关闭"),
            (secs(3), Stop::Unclear, "无法确认是否已取消"),
        ] {
            let mut world = World {
                main_until: secs(60),
                stop_at: Some((at, stop)),
                ..World::reported()
            };
            let outcome = world.update();
            assert_eq!(outcome.code, CANCELLED);
            assert_eq!(outcome.cancelled, stop != Stop::Unclear);
            let message = outcome.in_use.unwrap();
            assert!(message.starts_with(head), "{message}");
            assert!(message.contains("仍保留"), "{message}");
            assert_eq!(world.did(), ["stage"]);
        }
        // Cancelled while the administrator prompt was open.
        let mut world = World {
            stop_at: Some((Duration::ZERO, Stop::Cancelled)),
            ..World::reported()
        };
        assert!(world.update().cancelled);
        assert!(world.did().is_empty());
    }

    #[test]
    fn a_cancel_at_the_last_moment_either_wins_or_changes_nothing() {
        // Before the claim: nothing is stopped or installed.
        let mut world = World {
            cancels_at_claim: true,
            ..World::reported()
        };
        let outcome = world.update();
        assert!(outcome.cancelled);
        assert_eq!(world.did(), ["stage"]);
        assert!(!world.steps().contains(&Step::Installing));

        // After it: the update finishes and is not called cancelled.
        let mut world = World::reported();
        world.stop_at = Some((Duration::from_millis(50), Stop::Cancelled));
        let outcome = world.update();
        assert_eq!((outcome.code, outcome.cancelled), (0, false));
        assert_eq!(world.count("deploy"), 1);
        assert_eq!(outcome.restored, ["沙箱服务"]);
    }

    #[test]
    fn cancelling_works_again_while_a_failed_switch_waits_for_the_user() {
        let mut world = World {
            switch_time: secs(6),
            stop_at: Some((secs(60), Stop::Cancelled)),
            ..World::reported()
        };
        let outcome = world.update();
        assert!(outcome.cancelled, "{outcome:?}");
        assert_eq!((world.count("claim"), world.count("release")), (1, 1));
        assert_eq!(outcome.restored, ["沙箱服务"]);
        assert!(world.service_running);
    }

    #[test]
    fn a_connection_that_returns_too_early_is_asked_again_then_left_to_the_user() {
        // Windows looks later than the browser reconnects.
        let mut world = World {
            switch_time: secs(6),
            extension_off: Some(secs(120)),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome.code, 0, "{outcome:?}");
        assert_eq!(world.count("ask"), LIMITS.releases as usize);
        assert_eq!(world.count("deploy"), LIMITS.releases as usize + 1);
        // The service ran again while the user was asked, and at the end.
        assert_eq!((world.count("pause"), world.count("resume")), (2, 2));
        assert!(world.first("resume") < secs(120));
        assert_eq!(outcome.restored, ["沙箱服务"]);
        let asked = world
            .reports
            .iter()
            .find(|(step, _)| *step == Step::Waiting { app: false })
            .expect("the user is asked");
        assert!(asked.1.contains("暂时停用 ChatGPT 扩展"), "{}", asked.1);
        // Paused for longer than a reconnect takes before the last try.
        let last = world.log.iter().rfind(|(_, what)| *what == "deploy");
        assert!(last.unwrap().0 >= secs(120) + LIMITS.reconnect);
    }

    #[test]
    fn a_connection_that_does_not_end_when_asked_is_never_forced() {
        let mut world = World {
            host_obeys: false,
            extension_off: Some(secs(60)),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome.code, 0, "{outcome:?}");
        assert_eq!((world.count("ask"), world.count("deploy")), (1, 1));
        assert!(world.first("deploy") >= secs(60) + LIMITS.reconnect);
        assert!(world.first("resume") < secs(60));
    }

    #[test]
    fn a_service_running_commands_is_not_interrupted() {
        let mut world = World {
            service_busy_until: secs(20),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome.code, 0, "{outcome:?}");
        assert!(world.first("pause") >= secs(20));
        assert!(world.first("ask") >= secs(20));
        assert!(world
            .reports
            .iter()
            .any(|(step, text)| *step == Step::Waiting { app: false } && text.contains("git.exe")));
    }

    #[test]
    fn a_failed_switch_still_gives_the_service_back() {
        let mut world = World {
            answer: (0x80073CFF, "policy".into()),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(
            (outcome.code, outcome.text.as_str()),
            (0x80073CFF, "policy")
        );
        assert_eq!(outcome.in_use, None);
        assert_eq!(world.did().last(), Some(&"resume"));
        assert!(world.service_running);
        assert_eq!(outcome.restored, ["沙箱服务"]);
    }

    #[test]
    fn a_service_that_does_not_start_again_is_never_reported_as_restored() {
        let mut world = World {
            service_starts: false,
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome.code, 0);
        assert!(outcome.restored.is_empty());
        assert_eq!(outcome.unrestored.len(), 1);
        assert!(outcome.unrestored[0].contains("拒绝访问"));
        assert!(outcome.unrestored[0].contains("重启电脑"));
    }

    #[test]
    fn a_service_that_may_still_stop_is_started_again() {
        for (asked, resumed) in [(true, 1), (false, 0)] {
            let mut world = World {
                host_from: None,
                service_refuses: Some(asked),
                ..World::reported()
            };
            let outcome = world.update();
            assert_eq!(outcome.code, PACKAGES_IN_USE);
            assert_eq!(world.count("resume"), resumed);
            let message = outcome.in_use.unwrap();
            assert!(message.contains("没有响应停止请求"), "{message}");
        }
    }

    #[test]
    fn an_update_finished_elsewhere_needs_no_switch() {
        // ChatGPT applied its own update while it quit.
        let mut world = World {
            main_until: secs(10),
            updated_at: Some(secs(9)),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(outcome, Outcome::default());
        assert_eq!(world.did(), ["stage"]);
    }

    #[test]
    fn a_refusal_while_unpacking_changes_nothing() {
        let mut world = World {
            stage: Some((0x80070070, "disk full".into())),
            ..World::reported()
        };
        let outcome = world.update();
        assert_eq!(
            (outcome.code, outcome.text.as_str()),
            (0x80070070, "disk full")
        );
        assert_eq!(world.did(), ["stage"]);
    }

    #[test]
    fn the_wait_and_the_attempts_are_bounded() {
        let limits = Limits {
            wait: secs(120),
            ..LIMITS
        };
        let mut world = World {
            main_until: secs(100_000),
            ..World::reported()
        };
        let outcome = world.update_within(limits);
        assert_eq!(outcome.code, PACKAGES_IN_USE);
        assert!(!outcome.cancelled);
        let message = outcome.in_use.unwrap();
        assert!(message.contains("等待了 2 分钟"), "{message}");
        assert_eq!(world.did(), ["stage"]);

        // Windows keeps refusing although nothing it names can be found.
        let mut world = World {
            answer: (PACKAGES_IN_USE, IN_USE_TEXT.into()),
            ..World::idle()
        };
        let outcome = world.update();
        assert_eq!(world.count("deploy"), LIMITS.attempts as usize);
        let message = outcome.in_use.unwrap();
        assert!(message.contains("CodexChromeNativeHost"), "{message}");
        assert!(message.contains("没有找到"), "{message}");
        assert_eq!(outcome.text, IN_USE_TEXT);
    }
}
