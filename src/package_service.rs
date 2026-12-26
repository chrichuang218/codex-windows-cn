//! The official package's own Windows service while the package is updated.
//!
//! Windows does not update the package while its sandbox service runs. The
//! elevated helper stops the service the way `services.msc` does, through the
//! service control manager, and starts it again afterwards. It never ends the
//! service's process, never changes how the service is configured, and leaves
//! it alone when it runs commands for someone or when its process cannot be
//! confirmed to be the official package's.
use crate::official_package::{all_processes, WatchedProcess};
use crate::package_in_use::{self, ServicePause};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_NOT_ACTIVE, WIN32_ERROR,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
    StartServiceW, SC_HANDLE, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
    SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED,
};

/// Name Windows registers the package's service under.
pub const NAME: &str = "CodexSandboxService.OpenAI.Codex";
const STOP_TIMEOUT: Duration = Duration::from_secs(20);
/// Its process may still close down after the service reported "stopped".
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Right after an update Windows registers the service again.
const START_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(250);
const MAX_STARTS: u32 = 3;

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn open(access: u32) -> windows::core::Result<Handle> {
    unsafe {
        let manager = Handle(OpenSCManagerW(
            PCWSTR::null(),
            PCWSTR::null(),
            SC_MANAGER_CONNECT,
        )?);
        OpenServiceW(manager.0, &HSTRING::from(NAME), access).map(Handle)
    }
}

fn status(service: &Handle) -> windows::core::Result<SERVICE_STATUS_PROCESS> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0u32;
    unsafe {
        let buffer = std::slice::from_raw_parts_mut(
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast::<u8>(),
            std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
        );
        QueryServiceStatusEx(service.0, SC_STATUS_PROCESS_INFO, Some(buffer), &mut needed)?;
    }
    Ok(status)
}

fn is(error: &windows::core::Error, code: WIN32_ERROR) -> bool {
    error.code() == code.to_hresult()
}

fn describe(error: &windows::core::Error) -> String {
    format!(
        "{}，0x{:08X}",
        error.message().trim().trim_end_matches('。'),
        error.code().0 as u32
    )
}

/// The process runs with the official package's identity, or its executable
/// lies in the package folder only Windows writes to.
fn is_official_process(pid: u32) -> bool {
    use windows::Win32::Storage::Packaging::Appx::GetPackageFullName;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let named = GetPackageFullName(handle, &mut len, PWSTR(name.as_mut_ptr())).is_ok()
            && len > 1
            && package_in_use::is_this_package(&String::from_utf16_lossy(
                &name[..len as usize - 1],
            ));
        let mut path = [0u16; 1024];
        let mut size = path.len() as u32;
        let located = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )
        .is_ok()
            && package_in_use::is_package_path(&String::from_utf16_lossy(&path[..size as usize]));
        let _ = CloseHandle(handle);
        named || located
    }
}

/// What a real machine check shows about the service. Read-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub running: bool,
    pub pid: u32,
    /// Its process belongs to the official package.
    pub official: bool,
    pub commands: Vec<String>,
}

/// The service as Windows reports it now; `None` when it is not installed or
/// cannot be read. Needs no administrator rights.
pub fn look() -> Option<Seen> {
    let status = status(&open(SERVICE_QUERY_STATUS).ok()?).ok()?;
    let pid = status.dwProcessId;
    let running = status.dwCurrentState == SERVICE_RUNNING;
    Some(Seen {
        running,
        pid,
        official: running && is_official_process(pid),
        commands: if running {
            package_in_use::commands_of(&all_processes(), pid)
        } else {
            Vec::new()
        },
    })
}

/// Programs the service runs right now; empty when it is idle or stopped.
pub fn commands() -> Vec<String> {
    look().map_or_else(Vec::new, |seen| seen.commands)
}

/// Stop the service for the switch. Needs administrator rights.
pub fn pause() -> ServicePause {
    let failed = |reason: String, asked: bool| ServicePause::Failed { reason, asked };
    let service = match open(SERVICE_QUERY_STATUS | SERVICE_STOP) {
        Ok(service) => service,
        Err(error) if is(&error, ERROR_SERVICE_DOES_NOT_EXIST) => return ServicePause::NotRunning,
        Err(error) => return failed(format!("无法打开服务（{}）", describe(&error)), false),
    };
    let now = match status(&service) {
        Ok(now) => now,
        Err(error) => return failed(format!("无法读取状态（{}）", describe(&error)), false),
    };
    if now.dwCurrentState == SERVICE_STOPPED {
        return ServicePause::NotRunning;
    }
    if now.dwCurrentState != SERVICE_RUNNING || now.dwControlsAccepted & SERVICE_ACCEPT_STOP == 0 {
        return failed("它现在不接受停止请求".into(), false);
    }
    if !is_official_process(now.dwProcessId) {
        return failed("无法确认它属于官方安装".into(), false);
    }
    let commands = package_in_use::commands_of(&all_processes(), now.dwProcessId);
    if !commands.is_empty() {
        return failed(format!("它正在运行 {}", commands.join("、")), false);
    }
    let process = WatchedProcess::open(now.dwProcessId);
    let mut answer = SERVICE_STATUS::default();
    if let Err(error) = unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut answer) } {
        return if is(&error, ERROR_SERVICE_NOT_ACTIVE) {
            ServicePause::NotRunning
        } else {
            failed(format!("Windows 拒绝停止（{}）", describe(&error)), false)
        };
    }
    if !wait_until(STOP_TIMEOUT, || {
        status(&service).is_ok_and(|now| now.dwCurrentState == SERVICE_STOPPED)
    }) {
        return failed("没有在 20 秒内停止".into(), true);
    }
    if let Some(process) = process {
        wait_until(EXIT_TIMEOUT, || process.exited());
    }
    ServicePause::Paused
}

/// Start the service again. `Ok` only after Windows reported it running
/// twice in a row, so a service that ends right after starting is not taken
/// for a running one. Needs administrator rights.
pub fn resume() -> Result<(), String> {
    let deadline = Instant::now() + START_TIMEOUT;
    let mut starts = 0;
    let mut seen_running = 0;
    let mut problem = String::from("Windows 没有回应");
    loop {
        let read = open(SERVICE_QUERY_STATUS | SERVICE_START)
            .and_then(|service| status(&service).map(|now| (service, now)));
        match read {
            Ok((_, now)) if now.dwCurrentState == SERVICE_RUNNING => {
                seen_running += 1;
                if seen_running >= 2 {
                    return Ok(());
                }
            }
            Ok((service, now)) if now.dwCurrentState == SERVICE_STOPPED => {
                seen_running = 0;
                if starts == MAX_STARTS {
                    return Err(problem);
                }
                starts += 1;
                problem = "启动后又停止了".into();
                if let Err(error) = unsafe { StartServiceW(service.0, None) } {
                    if !is(&error, ERROR_SERVICE_ALREADY_RUNNING) {
                        problem = describe(&error);
                    }
                }
            }
            Ok(_) => {
                seen_running = 0;
                problem = "仍在启动或停止中".into();
            }
            Err(error) => {
                seen_running = 0;
                problem = describe(&error);
            }
        }
        if Instant::now() >= deadline {
            return Err(problem);
        }
        std::thread::sleep(POLL * 2);
    }
}

fn wait_until(timeout: Duration, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
}
