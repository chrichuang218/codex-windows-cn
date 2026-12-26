//! Check on a real machine what stands in the way of updating the official
//! package and whether it can be released and comes back, using the
//! assistant's own code. Never installs, updates or downloads anything.
//!
//! ```powershell
//! # Read-only: programs with the package's identity, browser connections and
//! # the package's service.
//! cargo run --example official_update_blockers
//! # Ask the browser connections to end and time their return. The browser
//! # stays open; a task that controls the browser right now is interrupted.
//! cargo run --example official_update_blockers -- --browser
//! # Stop the service and start it again. Needs an elevated prompt.
//! cargo run --example official_update_blockers -- --service
//! # Quit ChatGPT the way an update does and open it again. Waits while it
//! # works on something or asks something. Ctrl+C stops before the next step.
//! cargo run --example official_update_blockers -- --quit
//! ```
#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use codex_windows_cn::app_exit::{Act, View};
    use codex_windows_cn::official_exit::OfficialExit;
    use codex_windows_cn::official_package::session_processes;
    use codex_windows_cn::package_in_use::{self, browser_hosts, ServicePause};
    use codex_windows_cn::{browser_connection, package_runtime, package_service};
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    // The request runs in a process of its own, as in the assistant.
    if let [flag, pid, created] = args.as_slice() {
        if flag == browser_connection::ASK_EXIT_FLAG {
            return browser_connection::ask_to_exit(pid.parse()?, created.parse()?);
        }
    }
    let (browser, service, quit) = match args.as_slice() {
        [] => (false, false, false),
        [only] if only == "--browser" => (true, false, false),
        [only] if only == "--service" => (false, true, false),
        [only] if only == "--quit" => (false, false, true),
        _ => anyhow::bail!("usage: official_update_blockers [--browser | --service | --quit]"),
    };

    let Some(installed) = package_runtime::detect()? else {
        println!("Windows 中没有官方安装");
        return Ok(());
    };
    println!("Windows 当前注册版本：{}", installed.version);
    let desktop = installed.desktop_programs();
    let context = package_in_use::Context {
        product: installed.app_kind.display_name(),
        main_app: installed.aumid.split_once('!').map(|(_, app)| app),
        desktop: &desktop,
    };
    let snapshot = session_processes();
    println!("\n带官方安装身份的进程：");
    for app in package_in_use::running_apps(&snapshot, &context) {
        println!("  · {}", package_in_use::describe(&app, &context));
    }
    // What an update would do first; looking changes nothing.
    let mut app = OfficialExit::new(&installed);
    let (view, act) = app.look(false);
    println!("更新时会自动退出的程序：");
    if let Act::AskToClose(_) | Act::End(_) = act {
        println!("  （现在就可以开始退出）");
    }
    let sorted = codex_windows_cn::app_exit::Family::default().sort(&snapshot, &context);
    for process in &sorted.ours {
        println!("  · 进程 {} {}", process.pid, process.path);
    }
    println!("不会结束、只会等待的程序：");
    for process in &sorted.others {
        println!("  · 进程 {} {}", process.pid, process.path);
    }
    println!("由 ChatGPT 的 codex.exe 启动的工具（MCP 服务器），没有任务时不妨碍退出：");
    for (process, evidence) in app.tools().seen() {
        println!("  · {}", describe_tool(process, evidence));
    }
    println!("现在的状态：{view:?}");
    println!("浏览器连接程序：");
    for host in browser_hosts(&snapshot) {
        println!(
            "  · 进程 {}，由 {} 启动",
            host.pid,
            host.browser.as_deref().unwrap_or("未知程序")
        );
    }
    match package_service::look() {
        Some(seen) => println!(
            "服务 {}：{}，进程 {}，{}，正在运行的命令：{}",
            package_service::NAME,
            if seen.running {
                "运行中"
            } else {
                "未运行"
            },
            seen.pid,
            if seen.official {
                "已确认属于官方安装"
            } else {
                "未能确认属于官方安装，更新时不会停止它"
            },
            if seen.commands.is_empty() {
                "无".to_string()
            } else {
                seen.commands.join("、")
            }
        ),
        None => println!("服务 {}：没有安装或无法读取", package_service::NAME),
    }

    if browser {
        println!("\n请求浏览器连接程序退出：");
        let before = browser_hosts(&snapshot);
        let asked = Instant::now();
        let mut released = browser_connection::Released::default();
        released.ask_all();
        let mut gone = None;
        while asked.elapsed() < Duration::from_secs(8) {
            if browser_hosts(&session_processes()).is_empty() {
                gone = Some(asked.elapsed());
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        match gone {
            Some(after) => println!("  {:.1} 秒后全部退出", after.as_secs_f64()),
            None => println!("  8 秒内没有全部退出；更新时会改为提示手动停用扩展"),
        }
        // The window the switch has to fit in: from "gone" to "back".
        while gone.is_some() && asked.elapsed() < Duration::from_secs(30) {
            if !browser_hosts(&session_processes()).is_empty() {
                println!("  {:.1} 秒后重新出现", asked.elapsed().as_secs_f64());
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let (back, missing) = released.wait_for_return();
        println!(
            "  更新前 {} 个，已重新连接：{back:?}，没有重新连接：{missing:?}",
            before.len()
        );
    }
    if quit {
        println!("\n退出 {}：", app.product());
        // A fresh one: the look above already counted as asking.
        let mut app = OfficialExit::new(&installed);
        let started = Instant::now();
        let mut shown = None;
        let gone = loop {
            let (view, act) = app.look(false);
            if shown.as_ref() != Some(&view) || act != Act::Nothing {
                let at = started.elapsed().as_secs_f64();
                println!("  {at:.1} 秒：{view:?}，{}", describe(&act));
            }
            app.act(act);
            if view == View::Gone {
                break true;
            }
            if started.elapsed() > Duration::from_secs(300) {
                break false;
            }
            shown = Some(view);
            std::thread::sleep(Duration::from_millis(200));
        };
        println!(
            "  {}",
            if gone {
                "已全部退出"
            } else {
                "5 分钟内没有退出，停止尝试"
            }
        );
        // They are never ended from here: they end with ChatGPT.
        let left = || -> Vec<String> {
            let now = session_processes();
            app.tools()
                .seen()
                .filter(|(tool, _)| {
                    now.iter()
                        .any(|p| (p.pid, p.created) == (tool.pid, tool.created))
                })
                .map(|(tool, evidence)| describe_tool(tool, evidence))
                .collect()
        };
        let waited = Instant::now();
        while gone && !left().is_empty() && waited.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        println!(
            "原来的工具 {} 个，{:.1} 秒后仍在运行：{:?}",
            app.tools().seen().count(),
            waited.elapsed().as_secs_f64(),
            left()
        );
        println!("重新打开：{:?}", app.reopen());
    }
    if service {
        println!("\n停止服务：");
        let started = Instant::now();
        let paused = package_service::pause();
        println!(
            "  {paused:?}，用时 {:.1} 秒",
            started.elapsed().as_secs_f64()
        );
        if matches!(
            paused,
            ServicePause::Paused | ServicePause::Failed { asked: true, .. }
        ) {
            let started = Instant::now();
            let resumed = package_service::resume();
            println!(
                "  重新启动：{resumed:?}，用时 {:.1} 秒，现在：{:?}",
                started.elapsed().as_secs_f64(),
                package_service::look()
            );
        }
    }
    Ok(())
}

/// Without its command line, which may hold secrets.
#[cfg(windows)]
fn describe_tool(
    process: &codex_windows_cn::package_in_use::ProcessInfo,
    evidence: codex_windows_cn::tool_servers::Evidence,
) -> String {
    use codex_windows_cn::tool_servers::Evidence;
    format!(
        "进程 {} {}，父进程 {}，依据：{}{}",
        process.pid,
        process.image,
        process.parent,
        match evidence {
            Evidence::Configured => "启动命令与 config.toml 中的 MCP 服务器一致",
            Evidence::Subcommand => "以子命令 mcp 启动",
        },
        if process.app.is_some() {
            "，带官方身份"
        } else {
            ""
        }
    )
}

#[cfg(windows)]
fn describe(act: &codex_windows_cn::app_exit::Act) -> String {
    use codex_windows_cn::app_exit::Act;
    match act {
        Act::Nothing => "不做任何事".into(),
        Act::AskToClose(pids) => format!("请求关闭 {} 个进程的窗口", pids.len()),
        Act::End(processes) => {
            let pids: Vec<u32> = processes.iter().map(|process| process.pid).collect();
            format!("结束进程 {pids:?}")
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("official_update_blockers reads Windows processes and only runs on Windows.");
}
