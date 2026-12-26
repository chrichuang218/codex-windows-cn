//! Telling the tools ChatGPT keeps running from the commands of a task.
//!
//! The part of ChatGPT that carries out tasks (`codex.exe`) starts the user's
//! MCP servers and keeps them for as long as it runs, also when it has
//! nothing to do. In the process list they look like commands of a task.
//!
//! What gives them away is how they were started, never their name: with
//! exactly the program and arguments the Codex configuration lists for an MCP
//! server, or with `mcp` as the subcommand. Everything else stays a command.
//!
//! This only says what a program is. Whether a task uses it right now is up
//! to the session files, see [`crate::active_turns`].
//!
//! Command lines may hold secrets. They are compared here and neither kept,
//! shown nor sent.
use crate::app_exit::{one_of, SHELLS};
use crate::package_in_use::ProcessInfo;
use serde::Deserialize;
use std::collections::HashMap;

/// What a program is recognised as a tool server by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// Started exactly as the Codex configuration says.
    Configured,
    /// `mcp` is its subcommand.
    Subcommand,
}

/// `[mcp_servers.<name>]`, as far as it matters here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Server {
    command: String,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
struct Config {
    #[serde(default)]
    mcp_servers: HashMap<String, toml::Value>,
}

/// The servers `config.toml` starts as programs. Those reached by URL have no
/// command and are left out; an unreadable configuration names none.
fn configured(config: &str) -> Vec<Server> {
    let config = config.trim_start_matches('\u{feff}');
    toml::from_str::<Config>(config)
        .map(|config| {
            config
                .mcp_servers
                .into_values()
                .filter_map(|server| server.try_into().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// File name without folder and program extension.
fn stem(program: &str) -> &str {
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program);
    match name.rsplit_once('.') {
        Some((stem, extension)) if one_of(&["exe", "cmd", "bat", "com"], extension) => stem,
        _ => name,
    }
}

/// A command line as the started program sees it, by the rules of
/// `CommandLineToArgvW`. The first entry is the program.
fn split(line: &str) -> Vec<String> {
    let line = line.trim_start();
    let (program, rest) = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => line.split_once([' ', '\t']).unwrap_or((line, "")),
    };
    let mut args = vec![program.to_string()];
    let mut chars = rest.chars().peekable();
    loop {
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        if chars.peek().is_none() {
            return args;
        }
        let mut arg = String::new();
        let mut quoted = false;
        while let Some(c) = chars.next_if(|c| quoted || !matches!(c, ' ' | '\t')) {
            match c {
                '\\' => {
                    let mut slashes = 1;
                    while chars.next_if_eq(&'\\').is_some() {
                        slashes += 1;
                    }
                    // Only in front of a quote a backslash is an escape.
                    let escapes = chars.peek() == Some(&'"');
                    let kept = if escapes { slashes / 2 } else { slashes };
                    arg.extend((0..kept).map(|_| '\\'));
                    if escapes && slashes % 2 == 1 {
                        arg.extend(chars.next());
                    }
                }
                '"' if quoted && chars.next_if_eq(&'"').is_some() => arg.push('"'),
                '"' => quoted = !quoted,
                c => arg.push(c),
            }
        }
        args.push(arg);
    }
}

/// The batch file `cmd.exe` was started for, with its arguments. Programs
/// such as `npx` are batch files, which Windows runs as
/// `cmd.exe … /c ""C:\…\npx.cmd" "-y" "package""`.
fn batch(line: &str) -> Option<Vec<String>> {
    const RUN: &str = " /c \"\"";
    let at = line.to_ascii_lowercase().find(RUN)?;
    // The outer quotes belong to `cmd.exe`.
    let inner = line[at + RUN.len() - 1..].trim_end().strip_suffix('"')?;
    Some(split(inner))
}

/// `tool mcp`, `tool --verbose mcp serve`, `python -m mcp`: only options in
/// front of it, and nothing after it that merely manages servers (`mcp list`).
fn serves(args: &[String]) -> bool {
    let is_option = |arg: &str| arg.starts_with('-');
    let mut after_option = false;
    for (at, arg) in args.iter().enumerate() {
        if arg == "mcp" {
            return args.get(at + 1).map_or(true, |next| {
                is_option(next) || one_of(&["serve", "server", "start", "run", "stdio"], next)
            });
        }
        // A word right after an option may be its value.
        if !is_option(arg) && !after_option {
            return false;
        }
        after_option = is_option(arg);
    }
    false
}

/// Why the program `image`, started with `line`, is a tool server.
fn evidence(image: &str, line: &str, servers: &[Server]) -> Option<Evidence> {
    let listed = |program: &str, args: &[String]| {
        servers.iter().any(|server| {
            stem(&server.command).eq_ignore_ascii_case(stem(program)) && server.args == args
        })
    };
    let args = split(line);
    if listed(image, &args[1..]) {
        return Some(Evidence::Configured);
    }
    // What a shell runs is a command like any other, except where Windows
    // needs the shell to start a batch file.
    let args = if one_of(&SHELLS, image) {
        batch(line)?
    } else {
        args
    };
    // The task runner wrote this name; the file behind it may be called
    // differently, as with Windows' aliases for Python.
    if listed(&args[0], &args[1..]) {
        return Some(Evidence::Configured);
    }
    serves(&args[1..]).then_some(Evidence::Subcommand)
}

/// What is known about the programs asked about so far. Each is looked at
/// once: a process does not change how it was started.
#[derive(Debug, Default)]
pub struct ToolServers(Vec<(ProcessInfo, Option<Evidence>)>);

impl ToolServers {
    /// `false` also when Windows does not tell how `process` was started.
    #[cfg(windows)]
    pub fn recognise(&mut self, process: &ProcessInfo) -> bool {
        let known = self
            .0
            .iter()
            .find(|(known, _)| (known.pid, known.created) == (process.pid, process.created));
        if let Some((_, evidence)) = known {
            return evidence.is_some();
        }
        let Some(line) = crate::official_package::command_line(process) else {
            return false;
        };
        let config = crate::active_turns::codex_home()
            .and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok())
            .unwrap_or_default();
        let evidence = evidence(&process.image, &line, &configured(&config));
        self.0.push((process.clone(), evidence));
        evidence.is_some()
    }

    /// Every tool server seen, whether it still runs or not.
    pub fn seen(&self) -> impl Iterator<Item = (&ProcessInfo, Evidence)> {
        self.0
            .iter()
            .filter_map(|(process, evidence)| Some((process, (*evidence)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
model = "gpt-5"

[mcp_servers.browser]
command = "npx"
args = ["-y", "@playwright/mcp@latest"]

[mcp_servers.files]
command = 'C:\Program Files\nodejs\node.exe'
args = ['D:\My Tools\server.js', "--root", 'D:\']
startup_timeout_sec = 20

[mcp_servers.files.env]
TOKEN = "secret"

[mcp_servers.wrapped]
command = "cmd"
args = ["/c", "npx", "-y", "some-server"]

[mcp_servers.plain]
command = "my-server"

[mcp_servers.remote]
url = "https://example.com/mcp"
"#;

    fn found(image: &str, line: &str) -> Option<Evidence> {
        evidence(image, line, &configured(CONFIG))
    }

    #[test]
    fn a_command_line_is_split_like_the_program_sees_it() {
        let cases: [(&str, &[&str]); 8] = [
            ("tool.exe", &["tool.exe"]),
            (r#""C:\A B\tool.exe" mcp"#, &[r"C:\A B\tool.exe", "mcp"]),
            ("tool \t a  b ", &["tool", "a", "b"]),
            (r#"tool "a b" c"#, &["tool", "a b", "c"]),
            (r#"tool "" x"#, &["tool", "", "x"]),
            (
                r#"tool D:\a\ "D:\b c\\" d"#,
                &["tool", r"D:\a\", r"D:\b c\", "d"],
            ),
            (
                r#"tool \"a\" "b""c" "\\\"d""#,
                &["tool", "\"a\"", "b\"c", r#"\"d"#],
            ),
            ("", &[""]),
        ];
        for (line, expected) in cases {
            assert_eq!(split(line), expected, "{line}");
        }
    }

    #[test]
    fn a_configured_server_is_known_by_program_and_arguments_together() {
        let configured = Some(Evidence::Configured);
        for (image, line) in [
            // As Windows starts a batch file.
            (
                "cmd.exe",
                r#"cmd.exe /e:ON /v:OFF /d /c ""C:\Program Files\nodejs\npx.cmd" "-y" "@playwright/mcp@latest"""#,
            ),
            (
                "node.exe",
                r#""C:\Program Files\nodejs\node.exe" "D:\My Tools\server.js" --root D:\"#,
            ),
            (
                "cmd.exe",
                r#""C:\Windows\System32\cmd.exe" /c npx -y some-server"#,
            ),
            ("my-server.exe", r#""C:\Tools\my-server.exe""#),
            // Started through an alias.
            ("my-server-2.1.exe", r#""C:\Tools\my-server.exe""#),
        ] {
            assert_eq!(found(image, line), configured, "{line}");
        }
        for (image, line) in [
            // The same program with something else to do.
            ("node.exe", r#""C:\Program Files\nodejs\node.exe" build.js"#),
            ("node.exe", r#"node.exe "D:\My Tools\server.js""#),
            ("my-server.exe", "my-server.exe --export"),
            ("cmd.exe", "cmd.exe /c npx -y other-package"),
            (
                "cmd.exe",
                r#"cmd.exe /d /c ""C:\nodejs\npx.cmd" "-y" "other-package"""#,
            ),
            ("cmd.exe", "cmd.exe"),
            // Another program with the arguments of a server.
            ("git.exe", r"git.exe -y @playwright/mcp@latest"),
        ] {
            assert_eq!(found(image, line), None, "{line}");
        }
    }

    #[test]
    fn mcp_counts_only_as_the_subcommand_that_serves() {
        let subcommand = Some(Evidence::Subcommand);
        for (image, line) in [
            // The two from the bug report.
            ("gflow.exe", r#""C:\Users\me\bin\gflow.exe" mcp"#),
            ("cua-driver.exe", "cua-driver.exe mcp"),
            ("tool.exe", "tool.exe --verbose mcp serve --port 1"),
            ("tool.exe", r#"tool.exe --config "D:\a b.json" mcp"#),
            ("python.exe", "python.exe -m mcp"),
            (
                "cmd.exe",
                r#"cmd.exe /e:ON /v:OFF /d /c ""C:\npm\gflow.cmd" mcp""#,
            ),
        ] {
            assert_eq!(found(image, line), subcommand, "{line}");
        }
        for (image, line) in [
            // The name alone says nothing.
            ("gflow.exe", "gflow.exe"),
            ("gflow.exe", "gflow.exe render --out film.mp4"),
            ("mcp.exe", "mcp.exe build"),
            ("gflow.exe", "gflow.exe mcp list"),
            ("codex.exe", "codex.exe mcp add files"),
            ("git.exe", "git.exe commit -m mcp"),
            ("npm.exe", "npm.exe install mcp"),
            ("tool.exe", "tool.exe run-mcp"),
            // A shell runs commands, whatever they are.
            ("cmd.exe", "cmd.exe /c gflow mcp"),
            ("cmd.exe", r#"cmd.exe /d /c "gflow mcp""#),
            ("powershell.exe", "powershell.exe -Command gflow mcp"),
            ("pwsh.exe", r#"pwsh.exe -NoProfile -Command "gflow mcp""#),
        ] {
            assert_eq!(found(image, line), None, "{line}");
        }
    }

    #[test]
    fn a_configuration_that_cannot_be_read_names_no_server() {
        assert_eq!(configured(CONFIG).len(), 4);
        assert_eq!(configured(&format!("\u{feff}{CONFIG}")).len(), 4);
        for config in ["", "model = \"gpt-5\"", "[mcp_servers", "mcp_servers = 1"] {
            assert!(configured(config).is_empty(), "{config}");
        }
        // One broken entry does not hide the others.
        let mixed = "[mcp_servers.a]\ncommand = 1\n[mcp_servers.b]\ncommand = \"b\"\n";
        assert_eq!(configured(mixed).len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_tells_how_a_process_was_started() {
        use crate::official_package::{command_line, session_processes};
        let own = session_processes()
            .into_iter()
            .find(|process| process.pid == std::process::id())
            .expect("this process");
        let line = command_line(&own).expect("Windows answers");
        let args: Vec<String> = std::env::args().collect();
        assert_eq!(split(&line), args);

        // The process ID was reused, or could not be told from a reused one.
        for created in [own.created + 1, 0] {
            let other = ProcessInfo {
                created,
                ..own.clone()
            };
            assert_eq!(command_line(&other), None);
        }
    }

    /// `findstr` waits for input like a server does and ends with it. Same
    /// program both times; only how it was started tells them apart.
    #[cfg(windows)]
    #[test]
    fn a_running_server_is_recognised_by_how_it_was_started() {
        use std::process::{Command, Stdio};
        let mut servers = ToolServers::default();
        for (args, expected) in [(&["mcp"][..], true), (&["/r", "mcp"][..], false)] {
            let mut child = Command::new("findstr.exe")
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let process = crate::official_package::session_processes()
                .into_iter()
                .find(|process| process.pid == child.id())
                .expect("it waits for input");
            assert_eq!(servers.recognise(&process), expected, "{args:?}");
            drop(child.stdin.take());
            child.wait().unwrap();
            // Asked again after it ended: what it was is still known.
            assert_eq!(servers.recognise(&process), expected, "{args:?}");
        }
        let seen: Vec<Evidence> = servers.seen().map(|(_, evidence)| evidence).collect();
        assert_eq!(seen, [Evidence::Subcommand]);
    }
}
