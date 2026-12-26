//! Quitting ChatGPT and Skydive for an update the user started.
//!
//! The user does not have to quit anything by hand, and nothing is lost
//! without being asked about:
//!
//! 1. While the app works on something, the update waits: an answer still
//!    being written, a command a task runs, another program that started it.
//!    The tools it keeps running for its next task (MCP servers) are no work
//!    as long as nothing is being answered.
//! 2. Its windows are asked to close, as their own close button does. A window
//!    that stays open is asking the user something (unsaved work, "quit
//!    anyway?"), so the update waits for the answer. So it does for a dialog
//!    that blocks one of its windows, even if that window itself is hidden.
//!    Nothing is asked to close before such a dialog is answered.
//! 3. Closing the windows often leaves the app in the system tray, or it was
//!    only there from the start. Once it is idle it gets a few seconds to end
//!    by itself; only then its main process is ended, and later whatever of it
//!    is still there.
//!
//! In 1 and 2 the user can also decide to end it right away.
//!
//! Only processes that certainly are this app are ever asked or ended: they
//! run with the official package's identity, from its own folder, as the
//! desktop program itself or started by it without another program in
//! between. A portable copy, a browser, T3 Code and anything these start are
//! not, whatever their file names are.
//!
//! Std only, so the rules can be tested without Windows.
use crate::package_in_use::{
    app_of, commands_of, is_browser_host, is_package_path, kind, launcher, parent_of, push_unique,
    Context, Kind, ProcessInfo,
};
use std::collections::HashSet;
use std::time::Duration;

/// How long a window may take to close before it counts as staying open.
const ANSWER: Duration = Duration::from_secs(5);
/// How long the app may take to end by itself while it has no window and no
/// work, whether its window was just closed or it was in the tray all along.
/// Not a limit for tasks or questions: each of them stops the countdown, and
/// it starts over once they are done. Observed on a real machine: an idle
/// ChatGPT had not ended 30 seconds after its window closed either.
const FINISH: Duration = Duration::from_secs(5);
/// For the rest of the app after its main process ended.
const SETTLE: Duration = Duration::from_secs(10);

/// Where Windows starts apps from: Start menu, taskbar, links, activation.
const WINDOWS_LAUNCHERS: [&str; 5] = [
    "explorer.exe",
    "svchost.exe",
    "sihost.exe",
    "RuntimeBroker.exe",
    "StartMenuExperienceHost.exe",
];
/// Shells of the app's own terminal. One that runs nothing is idle.
pub(crate) const SHELLS: [&str; 6] = [
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "bash.exe",
    "nu.exe",
    "wsl.exe",
];
/// Carries out ChatGPT's tasks. It may run from a copy outside of the package
/// folder; then it is watched for work, but never ended.
const TASK_RUNNER: &str = "codex.exe";
const CONSOLE_HOSTS: [&str; 2] = ["conhost.exe", "OpenConsole.exe"];
/// What a tool server needs to run itself (`npx` starts `node`) it starts
/// right away. Codex by itself waits 10 seconds for a server to be ready.
/// In FILETIME ticks of 100 nanoseconds.
const SERVER_START: u64 = 30 * 10_000_000;

/// A process ID is only unique together with the creation time.
type Key = (u32, u64);

fn key(process: &ProcessInfo) -> Key {
    (process.pid, process.created)
}

pub(crate) fn one_of(names: &[&str], image: &str) -> bool {
    names.iter().any(|name| name.eq_ignore_ascii_case(image))
}

fn same_path(one: &str, other: &str) -> bool {
    !one.is_empty()
        && one
            .replace('/', "\\")
            .eq_ignore_ascii_case(&other.replace('/', "\\"))
}

pub(crate) fn runs_desktop_program(process: &ProcessInfo, context: &Context) -> bool {
    context
        .desktop
        .iter()
        .any(|exe| same_path(exe, &process.path))
}

/// ChatGPT or Skydive itself: the right application of the package and
/// exactly its desktop program. The package's command-line program can carry
/// the same application ID when another tool starts it.
fn is_desktop(process: &ProcessInfo, context: &Context) -> bool {
    process.created != 0
        && app_of(process)
            .is_some_and(|app| matches!(kind(app, context), Kind::Main | Kind::Skydive))
        && runs_desktop_program(process, context)
}

/// Tells the processes of the desktop app from everything else that runs
/// with the package's identity. Remembers them, so that a part that outlives
/// the main process for a moment is still known.
#[derive(Debug, Default)]
pub struct Family {
    known: HashSet<Key>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sorted {
    /// ChatGPT, Skydive and what they run from the package folder.
    pub ours: Vec<ProcessInfo>,
    /// Runs with the package's identity too, but nobody can say for whom.
    /// Never ended; browser connections are handled elsewhere and left out.
    pub others: Vec<ProcessInfo>,
}

impl Family {
    /// `process` is the desktop app or was started by it, with only programs
    /// from the package folder in between.
    fn contains(&self, snapshot: &[ProcessInfo], process: &ProcessInfo, context: &Context) -> bool {
        let mut at = process;
        for _ in 0..32 {
            if is_desktop(at, context) || self.known.contains(&key(at)) {
                return true;
            }
            match parent_of(snapshot, at) {
                Some(parent) if is_package_path(&parent.path) => at = parent,
                _ => return false,
            }
        }
        false
    }

    pub fn sort(&mut self, snapshot: &[ProcessInfo], context: &Context) -> Sorted {
        let mut sorted = Sorted::default();
        // Programs from elsewhere the app started that inherited its identity.
        let mut tied = Vec::new();
        for process in snapshot {
            if !app_of(process).is_some_and(|app| !is_browser_host(app)) {
                continue;
            }
            let belongs = process.created != 0 && self.contains(snapshot, process, context);
            match (belongs, is_package_path(&process.path)) {
                (true, true) => sorted.ours.push(process.clone()),
                (true, false) => tied.push(process.clone()),
                (false, _) => sorted.others.push(process.clone()),
            }
        }
        self.known.extend(sorted.ours.iter().map(key));
        // While the app runs they are its work. What is left after it ended
        // is on its own, and not the assistant's to end.
        if sorted.ours.is_empty() {
            sorted.others.append(&mut tied);
        }
        sorted
    }
}

/// The running desktop app at one moment.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub ours: Vec<ProcessInfo>,
    /// `ours`, the package programs below them that have no identity, and
    /// the task runner.
    pub tree: Vec<u32>,
    /// Its tool servers. They end with the task runner, which closes their
    /// input; the assistant never ends them.
    pub tools: Vec<ProcessInfo>,
    /// What the app is doing that ending it would cut off, one line each.
    pub work: Vec<String>,
}

impl Group {
    /// Add what the session files say: how many answers are in progress,
    /// `None` when that could not be read. A tool server only works for an
    /// answer, so without that knowledge none can be called idle.
    pub fn answering(&mut self, answers: Option<usize>) {
        match answers {
            Some(0) => {}
            Some(_) => self.work.insert(0, "正在生成回答或执行任务".into()),
            None if self.tools.is_empty() => {}
            None => {
                let mut names = Vec::new();
                for tool in &self.tools {
                    push_unique(&mut names, &tool.image);
                }
                let names = names.join("、");
                self.work
                    .push(format!("无法读取会话记录，不能确认工具 {names} 是否空闲"));
            }
        }
    }

    pub fn pids(&self) -> Vec<u32> {
        self.ours.iter().map(|process| process.pid).collect()
    }

    /// When its oldest process started, in FILETIME ticks.
    pub fn since(&self) -> u64 {
        self.ours.iter().map(|p| p.created).min().unwrap_or(0)
    }
}

/// The processes of `ours` that no other of them started.
fn roots<'a>(snapshot: &[ProcessInfo], ours: &'a [ProcessInfo]) -> Vec<&'a ProcessInfo> {
    let keys: HashSet<Key> = ours.iter().map(key).collect();
    ours.iter()
        .filter(|process| {
            !parent_of(snapshot, process).is_some_and(|parent| keys.contains(&key(parent)))
        })
        .collect()
}

/// What a tool server started once it was up, at any depth: something it does
/// on its own, or a program it opened. Unknown times count.
fn started_later(snapshot: &[ProcessInfo], server: &ProcessInfo) -> Vec<String> {
    let mut later = Vec::new();
    let mut found = vec![server];
    let mut at = 0;
    while let Some(parent) = found.get(at).copied() {
        at += 1;
        for child in snapshot {
            // An older process belongs to an earlier owner of the same ID.
            let older = child.created != 0 && child.created < parent.created;
            if child.parent != parent.pid
                || older
                || found.iter().any(|known| known.pid == child.pid)
            {
                continue;
            }
            found.push(child);
            let after = child.created.saturating_sub(server.created);
            let with_server = child.created != 0 && after <= SERVER_START;
            if !with_server && !one_of(&CONSOLE_HOSTS, &child.image) {
                push_unique(&mut later, &child.image);
            }
        }
    }
    later
}

/// The tool servers among what the app started, and its work.
fn tools_and_work(
    snapshot: &[ProcessInfo],
    ours: &[ProcessInfo],
    tree: &[u32],
    context: &Context,
    is_server: &mut dyn FnMut(&ProcessInfo) -> bool,
) -> (Vec<ProcessInfo>, Vec<String>) {
    let mut tools = Vec::new();
    let mut commands = Vec::new();
    let mut lines = Vec::new();
    for process in snapshot {
        if is_package_path(&process.path)
            || tree.contains(&process.pid)
            || one_of(&CONSOLE_HOSTS, &process.image)
        {
            continue;
        }
        let Some(parent) = parent_of(snapshot, process).filter(|p| tree.contains(&p.pid)) else {
            continue;
        };
        if !runs_desktop_program(parent, context) {
            // Started by the part that carries out tasks.
            if parent.image.eq_ignore_ascii_case(TASK_RUNNER) && is_server(process) {
                let later = started_later(snapshot, process);
                if !later.is_empty() {
                    let (tool, later) = (&process.image, later.join("、"));
                    push_unique(&mut lines, &format!("工具 {tool} 启动的 {later} 仍在运行"));
                }
                tools.push(process.clone());
            } else {
                push_unique(&mut commands, &process.image);
            }
        } else if one_of(&SHELLS, &process.image) {
            // A terminal in the window: only what runs in it counts.
            for command in commands_of(snapshot, process.pid) {
                if !one_of(&CONSOLE_HOSTS, &command) {
                    push_unique(&mut commands, &command);
                }
            }
        }
        // Anything else the window opened (a browser, an editor) is a program
        // of its own and keeps running.
    }
    if !commands.is_empty() {
        lines.insert(0, format!("正在运行 {}", commands.join("、")));
    }
    for root in roots(snapshot, ours) {
        if let Some(name) = launcher(snapshot, root) {
            if !one_of(&WINDOWS_LAUNCHERS, &name) {
                push_unique(&mut lines, &format!("由 {name} 启动，可能正在为它工作"));
            }
        }
    }
    (tools, lines)
}

/// What only Windows can tell about the app in this moment.
#[derive(Debug, Clone, Copy)]
pub struct Sight {
    /// It shows a window.
    pub window: bool,
    /// A dialog blocks one of its windows until the user answers. The window
    /// behind it may be hidden, so `window` does not tell.
    pub dialog: bool,
    /// The user decided to end it although it is busy or asks something.
    pub may_interrupt: bool,
    pub now: Duration,
}

/// Where quitting stands, for the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    /// Nothing of the app runs any more.
    Gone,
    /// Its windows were just asked to close.
    Asking,
    /// No window left; it may still end by itself.
    Finishing,
    Ending,
    /// It works on something. Continues by itself once that is done.
    Busy(Vec<String>),
    /// A window or dialog stays open and probably asks the user something.
    Window,
    /// Windows does not let the assistant end it.
    Stuck(String),
}

impl View {
    /// Why the update waits for the user, if it does.
    pub fn hold(&self) -> Option<&'static str> {
        match self {
            View::Busy(_) => Some("busy"),
            View::Window => Some("window"),
            View::Stuck(_) => Some("stuck"),
            _ => None,
        }
    }

    pub fn message(&self, product: &str) -> String {
        match self {
            View::Gone => format!("{product} 已退出"),
            View::Asking => format!("正在关闭 {product} 的窗口，更新后会重新打开"),
            View::Finishing => format!("{product} 的窗口已关闭，正在等它完成后台收尾"),
            View::Ending => format!("正在结束留在后台的 {product}"),
            View::Busy(work) => {
                let lines: Vec<String> = work.iter().map(|line| format!("· {line}")).collect();
                format!("{}\n完成后会自动继续。", lines.join("\n"))
            }
            View::Window => {
                format!("它可能在询问是否保存或退出。请在 {product} 的窗口中处理，然后会自动继续。")
            }
            View::Stuck(reason) => {
                format!("助手无法结束它：{reason}。请手动退出 {product}，然后会自动继续。")
            }
        }
    }
}

/// What to do now. Decided here, carried out by the caller, which first makes
/// sure that the user has not cancelled meanwhile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// Ask the windows of these processes to close.
    AskToClose(Vec<u32>),
    /// End exactly these processes, each checked again right before.
    End(Vec<ProcessInfo>),
}

/// One attempt to quit the desktop app.
#[derive(Debug, Default)]
pub struct Exit {
    family: Family,
    apps: Vec<String>,
    asked: Option<Duration>,
    /// Asked once more after the user decided not to wait.
    insisted: Option<Duration>,
    /// Since when it has no window, dialog or work. Its processes ending one
    /// after another do not count as a new start.
    background: Option<Duration>,
    ended: Option<Duration>,
    problem: Option<String>,
}

impl Exit {
    /// Application IDs seen running, to open them again afterwards.
    pub fn apps(&self) -> &[String] {
        &self.apps
    }

    /// `is_server`: whether a program was certainly started as a tool server,
    /// see [`crate::tool_servers`]. Only asked about what this app's own task
    /// runner started.
    pub fn observe(
        &mut self,
        snapshot: &[ProcessInfo],
        context: &Context,
        is_server: &mut dyn FnMut(&ProcessInfo) -> bool,
    ) -> Group {
        let known = self.family.known.clone();
        let ours = self.family.sort(snapshot, context).ours;
        let roots = roots(snapshot, &ours);
        if roots.iter().any(|root| !known.contains(&key(root))) {
            // The user opened it again: a new app, asked like the first one.
            self.asked = None;
            self.insisted = None;
            self.background = None;
            self.ended = None;
            self.problem = None;
        }
        for root in roots {
            if let Some(app) = app_of(root).filter(|_| is_desktop(root, context)) {
                push_unique(&mut self.apps, app);
            }
        }
        let mut tree: Vec<u32> = snapshot
            .iter()
            .filter(|process| {
                is_package_path(&process.path) && self.family.contains(snapshot, process, context)
            })
            .map(|process| process.pid)
            .collect();
        let runners: Vec<u32> = snapshot
            .iter()
            .filter(|process| {
                process.image.eq_ignore_ascii_case(TASK_RUNNER)
                    && !tree.contains(&process.pid)
                    && parent_of(snapshot, process).is_some_and(|parent| {
                        tree.contains(&parent.pid) && runs_desktop_program(parent, context)
                    })
            })
            .map(|process| process.pid)
            .collect();
        tree.extend(runners);
        let (tools, work) = tools_and_work(snapshot, &ours, &tree, context, is_server);
        Group {
            ours,
            tree,
            tools,
            work,
        }
    }

    pub fn next(&mut self, snapshot: &[ProcessInfo], group: &Group, sight: Sight) -> (View, Act) {
        if group.ours.is_empty() {
            return (View::Gone, Act::Nothing);
        }
        let now = sight.now;
        let within = |since: Duration, limit: Duration| now.saturating_sub(since) < limit;
        if let Some(ended) = self.ended {
            let act = if within(ended, SETTLE) {
                Act::Nothing
            } else {
                self.ended = Some(now);
                Act::End(group.ours.clone())
            };
            return (self.ending(), act);
        }
        let busy = !sight.may_interrupt && !group.work.is_empty();
        let unanswered = !sight.may_interrupt && sight.dialog;
        if sight.window || unanswered {
            self.background = None;
            match (self.asked, self.insisted) {
                (None, _) if busy => return (View::Busy(group.work.clone()), Act::Nothing),
                // Closing the window behind the dialog could take the dialog
                // along, and with it what the user was asked about.
                _ if unanswered => return (View::Window, Act::Nothing),
                (None, _) => {
                    self.asked = Some(now);
                    return (View::Asking, Act::AskToClose(group.pids()));
                }
                (Some(asked), _) if within(asked, ANSWER) => return (View::Asking, Act::Nothing),
                (Some(_), _) if !sight.may_interrupt => return (View::Window, Act::Nothing),
                (Some(_), None) => {
                    self.insisted = Some(now);
                    return (View::Asking, Act::AskToClose(group.pids()));
                }
                (Some(_), Some(at)) if within(at, ANSWER) => return (View::Asking, Act::Nothing),
                _ => {}
            }
        } else {
            if busy {
                self.background = None;
                return (View::Busy(group.work.clone()), Act::Nothing);
            }
            let since = *self.background.get_or_insert(now);
            if within(since, FINISH) {
                return (View::Finishing, Act::Nothing);
            }
        }
        // The main process first: the others end with it and can still write
        // down what they have.
        self.ended = Some(now);
        let main = roots(snapshot, &group.ours).into_iter().cloned().collect();
        (self.ending(), Act::End(main))
    }

    /// How [`Act::End`] went.
    pub fn ended(&mut self, result: Result<(), String>) {
        self.problem = result.err();
    }

    fn ending(&self) -> View {
        match &self.problem {
            Some(reason) => View::Stuck(reason.clone()),
            None => View::Ending,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str =
        r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1218.6710.0_x64__2p2nqsd0c76g0";
    const MAIN: &str = "OpenAI.Codex_2p2nqsd0c76g0!App";
    const SKYDIVE: &str = "OpenAI.Codex_2p2nqsd0c76g0!Skydive";
    const HOST: &str = "OpenAI.Codex_2p2nqsd0c76g0!CodexChromeNativeHost";

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn with_context<T>(run: impl FnOnce(&Context) -> T) -> T {
        let desktop = [
            format!(r"{DIR}\app\ChatGPT.exe"),
            format!(r"{DIR}\app\resources\skydive\Skydive.exe"),
        ];
        run(&Context {
            product: "ChatGPT",
            main_app: Some("App"),
            desktop: &desktop,
        })
    }

    fn process(pid: u32, parent: u32, created: u64, path: &str, app: Option<&str>) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent,
            image: path.rsplit('\\').next().unwrap().into(),
            path: path.into(),
            created,
            app: app.map(str::to_string),
        }
    }

    fn packaged(pid: u32, parent: u32, created: u64, file: &str, app: Option<&str>) -> ProcessInfo {
        process(pid, parent, created, &format!(r"{DIR}\{file}"), app)
    }

    /// ChatGPT with two of its own processes and its task runner, next to
    /// everything that looks similar and must never be touched.
    fn machine() -> Vec<ProcessInfo> {
        vec![
            process(10, 4, 1, r"C:\Windows\System32\svchost.exe", None),
            packaged(100, 10, 50, r"app\ChatGPT.exe", Some(MAIN)),
            packaged(101, 100, 51, r"app\ChatGPT.exe", Some(MAIN)),
            packaged(102, 100, 52, r"app\resources\codex.exe", Some(MAIN)),
            process(20, 4, 5, r"C:\Apps\T3 Code\T3 Code.exe", None),
            // T3 Code runs programs from the package folder: one without the
            // identity, one with ChatGPT's own application ID.
            packaged(21, 20, 60, r"app\resources\node_repl.exe", None),
            packaged(22, 20, 61, r"app\resources\codex.exe", Some(MAIN)),
            process(23, 22, 62, r"C:\Program Files\Git\cmd\git.exe", None),
            process(30, 4, 5, r"C:\Apps\Ego\ego.exe", None),
            packaged(31, 30, 63, r"app\resources\extension-host.exe", Some(HOST)),
            process(40, 4, 5, r"D:\Codex\versions\26.1215.0.0\ChatGPT.exe", None),
            process(
                41,
                4,
                5,
                r"D:\Tools\ChatGPT.exe",
                Some("Other.App_8wekyb3d8bbwe!App"),
            ),
        ]
    }

    fn pids(processes: &[ProcessInfo]) -> Vec<u32> {
        processes.iter().map(|process| process.pid).collect()
    }

    #[test]
    fn only_the_official_desktop_app_and_its_own_parts_can_be_ended() {
        with_context(|context| {
            let sorted = Family::default().sort(&machine(), context);
            assert_eq!(pids(&sorted.ours), [100, 101, 102]);
            // With the identity but started by T3 Code: left to its owner.
            assert_eq!(pids(&sorted.others), [22]);

            // Same program and application, but the creation time is unknown:
            // the process could not be told from a later one with its ID.
            let mut unsure = machine();
            unsure[1].created = 0;
            unsure.truncate(2);
            let sorted = Family::default().sort(&unsure, context);
            assert_eq!((sorted.ours.len(), pids(&sorted.others)), (0, vec![100]));

            // Another program in between: whatever ran it may need it.
            let mut nested = machine();
            nested.push(process(50, 102, 70, r"C:\Windows\System32\cmd.exe", None));
            nested.push(packaged(51, 50, 71, r"app\resources\codex.exe", Some(MAIN)));
            let sorted = Family::default().sort(&nested, context);
            assert_eq!(pids(&sorted.ours), [100, 101, 102]);
            assert_eq!(pids(&sorted.others), [22, 51]);
        });
    }

    #[test]
    fn parts_that_outlive_the_main_process_stay_known_but_reused_ids_do_not() {
        with_context(|context| {
            let mut family = Family::default();
            family.sort(&machine(), context);
            let mut later = machine();
            later.retain(|process| process.pid != 100);
            assert_eq!(pids(&family.sort(&later, context).ours), [101, 102]);
            // A newcomer that never saw the main process cannot tell.
            let fresh = Family::default().sort(&later, context);
            assert_eq!(pids(&fresh.others), [102, 22]);

            // The ID now belongs to T3 Code's program.
            later.retain(|process| process.pid != 102);
            later.push(packaged(
                102,
                20,
                90,
                r"app\resources\codex.exe",
                Some(MAIN),
            ));
            let sorted = family.sort(&later, context);
            assert_eq!(pids(&sorted.ours), [101]);
            assert_eq!(pids(&sorted.others), [22, 102]);
        });
    }

    #[test]
    fn a_program_from_elsewhere_with_the_identity_is_work_and_never_ended() {
        with_context(|context| {
            let mut machine = machine();
            machine.push(process(60, 100, 80, r"C:\Apps\Editor\Code.exe", Some(MAIN)));
            let mut family = Family::default();
            let sorted = family.sort(&machine, context);
            assert!(!pids(&sorted.ours).contains(&60));
            assert!(!pids(&sorted.others).contains(&60));
            machine.retain(|process| !(100..103).contains(&process.pid));
            assert_eq!(pids(&family.sort(&machine, context).others), [22, 60]);
        });
    }

    #[test]
    fn running_commands_and_a_foreign_launcher_are_work() {
        with_context(|context| {
            let work = |more: Vec<ProcessInfo>| {
                let mut machine = machine();
                machine.extend(more);
                Exit::default()
                    .observe(&machine, context, &mut |_| false)
                    .work
            };
            let cmd = r"C:\Windows\System32\cmd.exe";
            assert!(work(vec![]).is_empty());
            // A command of a task.
            assert_eq!(
                work(vec![process(50, 102, 70, r"C:\Git\git.exe", None)]),
                ["正在运行 git.exe"]
            );
            // A terminal in the window: idle, then running something.
            let host = process(52, 50, 71, r"C:\Windows\System32\conhost.exe", None);
            let shell = process(50, 100, 70, cmd, None);
            assert!(work(vec![shell.clone(), host.clone()]).is_empty());
            let node = process(53, 50, 72, r"C:\node\node.exe", None);
            assert_eq!(work(vec![shell, host, node]), ["正在运行 node.exe"]);
            // A link opened in the browser is not ChatGPT's work.
            assert!(work(vec![process(50, 100, 70, r"C:\Chrome\chrome.exe", None)]).is_empty());

            // The task runner from a copy outside of the package folder:
            // its commands count, itself it is neither work nor ended.
            let copy = process(54, 100, 73, r"C:\Users\me\bin\codex.exe", None);
            assert!(work(vec![copy.clone()]).is_empty());
            let git = process(55, 54, 74, r"C:\Git\git.exe", None);
            assert_eq!(work(vec![copy.clone(), git]), ["正在运行 git.exe"]);
            let mut copied = machine();
            copied.push(copy);
            let group = Exit::default().observe(&copied, context, &mut |_| false);
            assert!(group.tree.contains(&54) && !group.pids().contains(&54));
            assert!(!group.tree.contains(&22), "T3 Code's own task runner");

            let mut started = machine();
            started[1].parent = 20;
            assert_eq!(
                Exit::default()
                    .observe(&started, context, &mut |_| false)
                    .work,
                ["由 T3 Code.exe 启动，可能正在为它工作"]
            );
        });
    }

    const GFLOW: &str = r"C:\Users\me\bin\gflow.exe";
    const DRIVER: &str = r"C:\Users\me\bin\cua-driver.exe";

    /// The machine from the bug report: ChatGPT's task runner keeps two tool
    /// servers, T3 Code's runs the same two programs.
    fn with_tools() -> Vec<ProcessInfo> {
        let mut machine = machine();
        machine.extend([
            process(70, 102, 80, GFLOW, None),
            process(71, 102, 81, DRIVER, None),
            process(24, 22, 80, GFLOW, None),
            process(25, 22, 81, DRIVER, None),
        ]);
        machine
    }

    #[test]
    fn idle_tool_servers_are_no_work_and_never_ended() {
        with_context(|context| {
            let look = |snapshot: &[ProcessInfo], servers: &[u32]| {
                let mut asked = Vec::new();
                let group = Exit::default().observe(snapshot, context, &mut |process| {
                    asked.push(process.pid);
                    servers.contains(&process.pid)
                });
                (group, asked)
            };
            let (group, asked) = look(&with_tools(), &[70, 71]);
            // T3 Code's are not even looked at.
            assert_eq!(asked, [70, 71]);
            assert_eq!(pids(&group.tools), [70, 71]);
            assert!(group.work.is_empty(), "{:?}", group.work);
            assert_eq!(group.pids(), [100, 101, 102]);

            // The same names, but nothing says that they are servers.
            let (group, _) = look(&with_tools(), &[]);
            assert_eq!(group.work, ["正在运行 gflow.exe、cua-driver.exe"]);
            let (group, _) = look(&with_tools(), &[70]);
            assert_eq!(group.work, ["正在运行 cua-driver.exe"]);

            // A command next to them is still work.
            let mut busy = with_tools();
            busy.push(process(50, 102, 90, r"C:\Git\git.exe", None));
            let (group, _) = look(&busy, &[70, 71]);
            assert_eq!(group.work, ["正在运行 git.exe"]);

            // Only the task runner starts servers. What a program between it
            // and the window or the terminal starts is a command.
            let mut elsewhere = machine();
            elsewhere.push(process(80, 100, 80, r"C:\Windows\cmd.exe", None));
            elsewhere.push(process(81, 80, 81, GFLOW, None));
            let (group, asked) = look(&elsewhere, &[80, 81]);
            assert!(asked.is_empty(), "{asked:?}");
            assert_eq!(group.work, ["正在运行 gflow.exe"]);
        });
    }

    #[test]
    fn what_a_tool_server_starts_later_is_work() {
        with_context(|context| {
            let work = |more: Vec<ProcessInfo>| {
                let mut machine = with_tools();
                machine.extend(more);
                Exit::default()
                    .observe(&machine, context, &mut |p| [70, 71].contains(&p.pid))
                    .work
            };
            // What it consists of: started with it, at any depth.
            let node = process(72, 70, 80 + SERVER_START, r"C:\node\node.exe", None);
            let console = r"C:\Windows\System32\conhost.exe";
            let late = 81 + SERVER_START;
            assert!(work(vec![
                node.clone(),
                process(73, 72, late, console, None),
                // Its ID belonged to another process before.
                process(74, 71, 20, r"C:\old.exe", None),
            ])
            .is_empty());

            let film = r"C:\Tools\ffmpeg.exe";
            let expected = ["工具 gflow.exe 启动的 ffmpeg.exe 仍在运行"];
            assert_eq!(
                work(vec![node.clone(), process(75, 72, late, film, None)]),
                expected
            );
            // Windows does not tell when it was started.
            assert_eq!(work(vec![process(75, 70, 0, film, None)]), expected);
        });
    }

    #[test]
    fn tool_servers_are_only_idle_while_nothing_is_answered() {
        with_context(|context| {
            let look = |snapshot: &[ProcessInfo], answers| {
                let mut group =
                    Exit::default().observe(snapshot, context, &mut |p| [70, 71].contains(&p.pid));
                group.answering(answers);
                group.work
            };
            assert!(look(&with_tools(), Some(0)).is_empty());
            assert_eq!(look(&with_tools(), Some(2)), ["正在生成回答或执行任务"]);
            // Nobody knows whether one of them works right now.
            assert_eq!(
                look(&with_tools(), None),
                ["无法读取会话记录，不能确认工具 gflow.exe、cua-driver.exe 是否空闲"]
            );
            assert!(look(&machine(), None).is_empty());
        });
    }

    /// ChatGPT with a clock, asked and ended by the rules above.
    struct World {
        processes: Vec<ProcessInfo>,
        window: bool,
        /// Blocks its window, which may be hidden. Stays until answered.
        dialog: bool,
        /// Its close button really quits, this long after the window closed.
        quits_after: Option<Duration>,
        /// It answers a close request with a question and keeps the window.
        asks: bool,
        busy_until: Duration,
        /// An answer is written until then; it may use the tool servers.
        answers_until: Duration,
        /// Windows refuses to end it.
        protected: bool,
        interrupt_at: Option<Duration>,
        clock: Duration,
        exit: Exit,
        views: Vec<View>,
        log: Vec<(Duration, String)>,
    }

    impl World {
        fn new() -> Self {
            Self {
                processes: machine(),
                window: true,
                dialog: false,
                quits_after: None,
                asks: false,
                busy_until: Duration::ZERO,
                answers_until: Duration::ZERO,
                protected: false,
                interrupt_at: None,
                clock: Duration::ZERO,
                exit: Exit::default(),
                views: Vec::new(),
                log: Vec::new(),
            }
        }

        fn poll(&mut self) -> View {
            with_context(|context| {
                let mut snapshot = self.processes.clone();
                if self.clock < self.busy_until {
                    snapshot.push(process(50, 102, 70, r"C:\Git\git.exe", None));
                }
                let mut group = self
                    .exit
                    .observe(&snapshot, context, &mut |p| [70, 71].contains(&p.pid));
                group.answering(Some(usize::from(self.clock < self.answers_until)));
                let sight = Sight {
                    window: self.window,
                    dialog: self.dialog,
                    may_interrupt: self.interrupt_at.is_some_and(|at| at <= self.clock),
                    now: self.clock,
                };
                let (view, act) = self.exit.next(&snapshot, &group, sight);
                match act {
                    Act::Nothing => {}
                    Act::AskToClose(asked) => {
                        self.log.push((self.clock, format!("ask {asked:?}")));
                        if !self.asks {
                            self.window = false;
                            self.quits_after = self.quits_after.map(|after| after + self.clock);
                        }
                    }
                    Act::End(chosen) => {
                        let chosen = pids(&chosen);
                        self.log.push((self.clock, format!("end {chosen:?}")));
                        if self.protected {
                            self.exit.ended(Err("拒绝访问".into()));
                        } else {
                            self.processes.retain(|p| !chosen.contains(&p.pid));
                            self.window = false;
                            self.exit.ended(Ok(()));
                        }
                    }
                }
                if self.views.last() != Some(&view) {
                    self.views.push(view.clone());
                }
                view
            })
        }

        /// Until the app is gone or `limit` passed; whether it is gone.
        fn run(&mut self, limit: Duration) -> bool {
            while self.clock < limit {
                if !self.window && self.quits_after.is_some_and(|at| at <= self.clock) {
                    self.processes.retain(|p| !(100..103).contains(&p.pid));
                }
                if self.poll() == View::Gone {
                    return true;
                }
                self.clock += Duration::from_millis(500);
            }
            false
        }

        fn did(&self) -> Vec<&str> {
            self.log.iter().map(|(_, what)| what.as_str()).collect()
        }
    }

    #[test]
    fn an_app_that_quits_by_itself_is_only_asked() {
        let mut world = World {
            quits_after: Some(secs(3)),
            ..World::new()
        };
        assert!(world.run(secs(60)));
        assert_eq!(world.did(), ["ask [100, 101, 102]"]);
        assert_eq!(world.views, [View::Asking, View::Finishing, View::Gone]);
        assert_eq!(world.exit.apps(), ["App"]);
    }

    #[test]
    fn an_app_left_in_the_tray_is_ended_main_process_first() {
        let mut world = World::new();
        assert!(world.run(secs(120)));
        assert_eq!(
            world.did(),
            ["ask [100, 101, 102]", "end [100]", "end [101, 102]"]
        );
        // Five seconds after the window was first seen closed.
        assert_eq!(world.log[1].0, Duration::from_millis(5_500));
        assert!(world.log[2].0 >= world.log[1].0 + SETTLE);
        // Everything else still runs.
        assert_eq!(pids(&world.processes), [10, 20, 21, 22, 23, 30, 31, 40, 41]);
    }

    #[test]
    fn without_a_window_there_is_nothing_to_ask() {
        let mut world = World {
            window: false,
            ..World::new()
        };
        assert!(world.run(secs(60)));
        assert_eq!(world.did(), ["end [100]", "end [101, 102]"]);
        // As long as after closing a window.
        assert_eq!(world.log[0].0, secs(5));
    }

    #[test]
    fn processes_that_end_one_after_another_do_not_extend_the_wait() {
        for (first, second, rest) in [(102, 101, "end [100]"), (100, 101, "end [102]")] {
            let mut world = World {
                window: false,
                ..World::new()
            };
            for (pid, at) in [(first, 2), (second, 4)] {
                assert!(!world.run(secs(at)));
                world.processes.retain(|p| p.pid != pid);
            }
            assert!(world.run(secs(60)));
            assert_eq!(world.log, [(secs(5), rest.to_string())]);
        }
    }

    #[test]
    fn tool_servers_neither_hold_up_the_exit_nor_are_ended() {
        // As reported: a short answer, then only the tool servers are left.
        let mut world = World {
            processes: with_tools(),
            answers_until: secs(20),
            quits_after: Some(secs(3)),
            ..World::new()
        };
        assert!(world.run(secs(60)));
        assert_eq!(
            world.views,
            [
                View::Busy(vec!["正在生成回答或执行任务".into()]),
                View::Asking,
                View::Finishing,
                View::Gone
            ]
        );
        assert_eq!(world.log, [(secs(20), "ask [100, 101, 102]".to_string())]);

        // Left in the tray: the app is ended, the tool servers are not.
        let mut world = World {
            processes: with_tools(),
            window: false,
            ..World::new()
        };
        assert!(world.run(secs(60)));
        assert_eq!(world.did(), ["end [100]", "end [101, 102]"]);
        assert_eq!(
            pids(&world.processes),
            [10, 20, 21, 22, 23, 30, 31, 40, 41, 70, 71, 24, 25]
        );
    }

    #[test]
    fn a_running_task_is_not_interrupted() {
        let mut world = World {
            busy_until: secs(300),
            quits_after: Some(secs(3)),
            ..World::new()
        };
        assert!(world.run(secs(400)));
        // Not even asked before it was done: closing could already end it.
        assert!(world.log[0].0 >= secs(300), "{:?}", world.log);
        assert_eq!(world.views[0], View::Busy(vec!["正在运行 git.exe".into()]));
        assert_eq!(world.views[0].hold(), Some("busy"));
        assert_eq!(world.did(), ["ask [100, 101, 102]"]);
    }

    #[test]
    fn a_task_that_starts_in_the_background_stops_the_countdown() {
        // In the tray from the start, and after its window was closed.
        for window in [false, true] {
            let mut world = World {
                window,
                ..World::new()
            };
            let first_end = |world: &World| {
                let mut log = world.log.iter();
                log.find(|(_, act)| act.starts_with("end")).cloned()
            };
            // Just before the time is up: a command, then an answer.
            assert!(!world.run(secs(5)));
            world.busy_until = secs(60);
            world.answers_until = secs(100);
            assert!(!world.run(secs(100)));
            assert_eq!(first_end(&world), None);
            // Afterwards it gets the whole time again, not what was left.
            assert!(world.run(secs(200)));
            assert_eq!(first_end(&world), Some((secs(105), "end [100]".into())));
        }
    }

    #[test]
    fn a_question_that_appears_after_the_window_closed_stops_the_countdown() {
        let mut world = World::new();
        assert!(!world.run(secs(3)));
        assert_eq!(world.views.last(), Some(&View::Finishing));
        world.window = true;
        assert!(!world.run(secs(600)));
        assert_eq!(world.did(), ["ask [100, 101, 102]"]);
        assert_eq!(world.views.last(), Some(&View::Window));
        // The user answered it, and the app stays in the tray.
        world.window = false;
        assert!(world.run(secs(700)));
        assert_eq!(world.log[1], (secs(605), "end [100]".to_string()));
    }

    #[test]
    fn a_dialog_of_a_hidden_window_is_left_to_the_user() {
        // Open from the start with the app in the tray, and appearing just
        // before the time is up after its window was closed.
        for (window, asked) in [(false, vec![]), (true, vec!["ask [100, 101, 102]"])] {
            let mut world = World {
                window,
                dialog: !window,
                ..World::new()
            };
            assert!(!world.run(secs(5)));
            world.dialog = true;
            assert!(!world.run(secs(600)));
            assert_eq!(world.did(), asked);
            assert_eq!(world.views.last(), Some(&View::Window));
            // Answered: the whole time again, then as usual.
            world.dialog = false;
            assert!(world.run(secs(700)));
            assert_eq!(world.log[asked.len()], (secs(605), "end [100]".to_string()));
        }
    }

    #[test]
    fn a_window_behind_a_dialog_is_not_asked_to_close() {
        let mut world = World {
            dialog: true,
            quits_after: Some(secs(3)),
            busy_until: secs(10),
            ..World::new()
        };
        assert!(!world.run(secs(60)));
        assert_eq!(
            world.views,
            [View::Busy(vec!["正在运行 git.exe".into()]), View::Window]
        );
        assert!(world.log.is_empty(), "{:?}", world.log);
        world.dialog = false;
        assert!(world.run(secs(120)));
        assert_eq!(world.log, [(secs(60), "ask [100, 101, 102]".to_string())]);
    }

    #[test]
    fn only_the_users_word_ends_an_app_with_an_open_dialog() {
        let mut world = World {
            window: false,
            dialog: true,
            interrupt_at: Some(secs(60)),
            ..World::new()
        };
        assert!(world.run(secs(120)));
        assert_eq!(
            world.log,
            [
                (secs(65), "end [100]".to_string()),
                (secs(75), "end [101, 102]".to_string())
            ]
        );
    }

    #[test]
    fn a_window_that_asks_about_unsaved_work_is_left_to_the_user() {
        let mut world = World {
            asks: true,
            ..World::new()
        };
        assert!(!world.run(secs(600)));
        assert_eq!(world.did(), ["ask [100, 101, 102]"]);
        assert_eq!(world.views.last(), Some(&View::Window));
        assert_eq!(World::new().poll().hold(), None);
        // The user answers there and closes it: continues by itself.
        world.window = false;
        world.quits_after = Some(world.clock);
        assert!(world.run(secs(700)));
        assert_eq!(world.did().len(), 1);
    }

    #[test]
    fn only_the_users_word_ends_a_busy_or_asking_app() {
        let mut world = World {
            asks: true,
            busy_until: secs(10_000),
            interrupt_at: Some(secs(60)),
            ..World::new()
        };
        assert!(world.run(secs(120)));
        assert!(world.log.iter().all(|(at, _)| *at >= secs(60)));
        // Asked twice before it is ended.
        assert_eq!(
            world.did(),
            [
                "ask [100, 101, 102]",
                "ask [100, 101, 102]",
                "end [100]",
                "end [101, 102]"
            ]
        );
        assert_eq!(pids(&world.processes), [10, 20, 21, 22, 23, 30, 31, 40, 41]);
    }

    #[test]
    fn an_app_windows_protects_is_reported_and_not_called_gone() {
        let mut world = World {
            protected: true,
            ..World::new()
        };
        assert!(!world.run(secs(120)));
        assert_eq!(world.views.last(), Some(&View::Stuck("拒绝访问".into())));
        let message = world.views.last().unwrap().message("ChatGPT");
        assert!(message.contains("请手动退出 ChatGPT"), "{message}");
        // The user quits it.
        world.processes.retain(|p| !(100..103).contains(&p.pid));
        assert_eq!(world.poll(), View::Gone);
    }

    #[test]
    fn an_app_opened_again_meanwhile_is_asked_like_the_first() {
        let mut world = World::new();
        assert!(!world.run(FINISH + secs(1)));
        assert_eq!(world.did().last(), Some(&"end [100]"));
        world.processes.retain(|p| !(100..103).contains(&p.pid));
        world
            .processes
            .push(packaged(200, 10, 500, r"app\ChatGPT.exe", Some(SKYDIVE)));
        world.window = true;
        world.poll();
        assert_eq!(world.did().last(), Some(&"ask [200]"));
        // Both were running, both are opened again.
        assert_eq!(world.exit.apps(), ["App", "Skydive"]);
    }

    #[test]
    fn what_the_user_reads_names_the_way_on() {
        let busy = View::Busy(vec!["正在生成回答".into(), "正在运行 git.exe".into()]);
        assert_eq!(
            busy.message("ChatGPT"),
            "· 正在生成回答\n· 正在运行 git.exe\n完成后会自动继续。"
        );
        for view in [busy, View::Window, View::Stuck("拒绝访问".into())] {
            assert!(view.hold().is_some());
            assert!(view.message("ChatGPT").contains("自动继续"));
        }
        for view in [View::Asking, View::Finishing, View::Ending, View::Gone] {
            assert_eq!(view.hold(), None);
        }
    }
}
