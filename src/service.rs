#![windows_subsystem = "windows"]
//! PingfengSvc - Windows 服务：在用户会话中拉起并监管 pingfeng_native.exe 覆盖层。
//! 服务本体跑 Session 0（SYSTEM），通过 WTSQueryUserToken + DuplicateTokenEx +
//! CreateProcessAsUserW 把 GUI 进程创建到活动控制台会话，并用 Job Object 绑定，
//! 服务停止或崩溃时覆盖层进程随 Job Object 一起被内核终止。
//!
//! 子命令（供安装脚本与排障使用）：
//!   --install    注册或更新本机服务，ImagePath 取自身真实路径，随后启动服务
//!   --uninstall  停止并删除本机服务
//!   --status     查询服务状态、注册路径、覆盖层程序是否存在
//!   --console    前台直接跑监管循环（调试用）
//!
//! 子命令为什么不用 stdout 汇报：本程序是 windows 子系统，标准输出没有接回调用者的终端
//! （实测 AttachConsole 也不能恢复）。子命令把结果写 Windows 事件日志（源 PingfengSvc），
//! 并用退出码表示结果；install-service.ps1 负责把状态打印到控制台。

use std::ffi::{c_void, OsString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::EventLog::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Environment::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::JobObjects::*;
use windows_service::define_windows_service;
use windows_service::service::{
    Service, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self as sch, ServiceControlHandlerResult};
use windows_service::service_dispatcher;
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WTSGetActiveConsoleSessionId() -> u32;
}

const SERVICE_NAME: &str = "PingfengSvc";
const DISPLAY_NAME: &str = "Pingfeng Privacy Service";
const OVERLAY_PROC: &str = "pingfeng_native.exe";
const EVENT_SOURCE: &str = "PingfengSvc";

// 事件 ID：写进 Windows 应用程序日志，排障时按 ID 过滤。
const EVT_SERVICE_STARTED: u32 = 1000;
const EVT_OVERLAY_LAUNCHED: u32 = 1001;
const EVT_OVERLAY_LAUNCH_FAILED: u32 = 1002;
const EVT_OVERLAY_MISSING: u32 = 1003;
const EVT_INSTALLED: u32 = 1004;
const EVT_UNINSTALLED: u32 = 1005;
const EVT_CONTROL_FAILED: u32 = 1006;
const EVT_STATUS: u32 = 1007;
const EVT_SERVICE_STOPPED: u32 = 1008;

/// 覆盖层缺失或拉起失败时，重复写事件日志的最小间隔，避免刷屏。
const EVENT_REPEAT_INTERVAL: Duration = Duration::from_secs(60);
/// 监管循环的轮询间隔。
const SUPERVISE_INTERVAL: Duration = Duration::from_secs(5);

static STOP: AtomicBool = AtomicBool::new(false);

/// 写一条 Windows 事件日志。不依赖预先注册事件源（未注册也能落记录，
/// 正文在事件的属性字段里；注册 EventMessageFile 由安装脚本负责）。
fn log_event(level: REPORT_EVENT_TYPE, id: u32, message: &str) {
    unsafe {
        let Ok(handle) = RegisterEventSourceW(PCWSTR::null(), w!("PingfengSvc")) else {
            return;
        };
        let text: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        let parts = [PCWSTR(text.as_ptr())];
        let _ = ReportEventW(handle, level, 0, id, None, 0, Some(&parts), None);
        let _ = DeregisterEventSource(handle);
    }
}

/// 覆盖层 exe 路径：取服务程序自身所在目录，拼上覆盖层文件名。
/// 路径跟着部署位置走，不写死用户目录。
fn overlay_exe_path() -> Result<PathBuf> {
    let exe = std::env::current_exe()
        .map_err(|_| Error::from_hresult(HRESULT(0x80070005u32 as i32)))?;
    let dir = exe.parent()
        .ok_or_else(|| Error::from_hresult(HRESULT(0x80070005u32 as i32)))?;
    Ok(dir.join(OVERLAY_PROC))
}

fn service_info(executable_path: PathBuf) -> ServiceInfo {
    ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path,
        launch_arguments: Vec::new(),
        dependencies: Vec::new(),
        account_name: None,
        account_password: None,
    }
}

fn is_service_missing(err: &windows_service::Error) -> bool {
    // ERROR_SERVICE_DOES_NOT_EXIST
    matches!(err, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(1060))
}

fn wait_for_state(svc: &Service, want: ServiceState, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(status) = svc.query_status() {
            if status.current_state == want {
                return true;
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// 注册或更新服务：ImagePath 取自身真实路径，避免换目录后服务指向不存在的文件。
fn install_service() -> std::result::Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("取自身路径失败：{e}"))?;
    let overlay = overlay_exe_path().map_err(|e| format!("取覆盖层路径失败：{e:?}"))?;
    if !overlay.exists() {
        log_event(
            EVENTLOG_WARNING_TYPE,
            EVT_OVERLAY_MISSING,
            &format!("安装时警告：覆盖层程序不存在：{}", overlay.display()),
        );
    }
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(|e| format!("连接服务管理器失败（需要管理员权限）：{e:?}"))?;
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::QUERY_CONFIG
        | ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::DELETE;
    let info = service_info(exe.clone());
    let mut created = false;
    match manager.open_service(SERVICE_NAME, access) {
        Ok(svc) => {
            if let Ok(status) = svc.query_status() {
                if status.current_state != ServiceState::Stopped {
                    let _ = svc.stop();
                    if !wait_for_state(&svc, ServiceState::Stopped, Duration::from_secs(20)) {
                        return Err("旧服务停止超时，覆盖层可能仍占着屏幕".into());
                    }
                }
            }
            svc.change_config(&info)
                .map_err(|e| format!("更新服务配置失败：{e:?}"))?;
        }
        Err(e) if is_service_missing(&e) => {
            manager
                .create_service(&info, access)
                .map_err(|e| format!("创建服务失败（需要管理员权限）：{e:?}"))?;
            created = true;
        }
        Err(e) => return Err(format!("打开已存在的服务失败：{e:?}")),
    }
    let svc = manager
        .open_service(SERVICE_NAME, ServiceAccess::START | ServiceAccess::QUERY_STATUS)
        .map_err(|e| format!("打开服务失败：{e:?}"))?;
    svc.start(&[] as &[&str])
        .map_err(|e| format!("启动服务失败：{e:?}"))?;
    if !wait_for_state(&svc, ServiceState::Running, Duration::from_secs(30)) {
        return Err("服务已请求启动，但 30 秒内没有进入运行状态".into());
    }
    log_event(
        EVENTLOG_INFORMATION_TYPE,
        EVT_INSTALLED,
        &format!(
            "{}服务注册完成：{}；覆盖层程序：{}（存在={}）",
            if created { "新建" } else { "更新" },
            exe.display(),
            overlay.display(),
            overlay.exists()
        ),
    );
    Ok(())
}

/// 停止并删除服务。服务不存在时按成功处理（幂等）。
fn uninstall_service() -> i32 {
    let manager = match ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    ) {
        Ok(m) => m,
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("连接服务管理器失败（需要管理员权限）：{e:?}"),
            );
            return 1;
        }
    };
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE;
    match manager.open_service(SERVICE_NAME, access) {
        Ok(svc) => {
            if let Ok(status) = svc.query_status() {
                if status.current_state != ServiceState::Stopped {
                    let _ = svc.stop();
                    if !wait_for_state(&svc, ServiceState::Stopped, Duration::from_secs(20)) {
                        log_event(
                            EVENTLOG_ERROR_TYPE,
                            EVT_CONTROL_FAILED,
                            "停止服务超时，没有删除服务，请先手动确认覆盖层进程已退出",
                        );
                        return 1;
                    }
                }
            }
            match svc.delete() {
                Ok(()) => {
                    log_event(EVENTLOG_INFORMATION_TYPE, EVT_UNINSTALLED, "服务已停止并删除");
                    0
                }
                Err(e) => {
                    log_event(
                        EVENTLOG_ERROR_TYPE,
                        EVT_CONTROL_FAILED,
                        &format!("删除服务失败：{e:?}"),
                    );
                    1
                }
            }
        }
        Err(e) if is_service_missing(&e) => {
            log_event(
                EVENTLOG_INFORMATION_TYPE,
                EVT_UNINSTALLED,
                "服务本来就没有安装，无需删除",
            );
            0
        }
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("打开服务失败：{e:?}"),
            );
            1
        }
    }
}

/// 查询服务状态并写事件日志。退出码：0 运行中，2 未安装，3 已安装但没在运行，1 查询失败。
fn status_service() -> i32 {
    let manager = match ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT) {
        Ok(m) => m,
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("连接服务管理器失败：{e:?}"),
            );
            return 1;
        }
    };
    match manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG,
    ) {
        Ok(svc) => {
            let status = svc.query_status();
            let mut text = String::new();
            match &status {
                Ok(s) => text.push_str(&format!("状态={:?}", s.current_state)),
                Err(e) => text.push_str(&format!("查询状态失败：{e:?}")),
            }
            if let Ok(cfg) = svc.query_config() {
                text.push_str(&format!(
                    "；启动类型={:?}；已注册程序={}",
                    cfg.start_type,
                    cfg.executable_path.display()
                ));
            }
            if let Ok(overlay) = overlay_exe_path() {
                text.push_str(&format!(
                    "；覆盖层程序={}（存在={}）",
                    overlay.display(),
                    overlay.exists()
                ));
            }
            log_event(EVENTLOG_INFORMATION_TYPE, EVT_STATUS, &format!("服务状态查询：{text}"));
            match status {
                Ok(s) if s.current_state == ServiceState::Running => 0,
                Ok(_) => 3,
                Err(_) => 1,
            }
        }
        Err(e) if is_service_missing(&e) => {
            log_event(
                EVENTLOG_WARNING_TYPE,
                EVT_STATUS,
                &format!("服务 {SERVICE_NAME} 没有安装"),
            );
            2
        }
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("打开服务失败：{e:?}"),
            );
            1
        }
    }
}

define_windows_service!(ffi_service_main, service_main);


fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "--install" => {
            if let Err(msg) = install_service() {
                log_event(EVENTLOG_ERROR_TYPE, EVT_CONTROL_FAILED, &format!("安装失败：{msg}"));
                std::process::exit(1);
            }
            return;
        }
        "--uninstall" => std::process::exit(uninstall_service()),
        "--status" => std::process::exit(status_service()),
        "--console" => {
            service_main(Vec::new());
            return;
        }
        _ => {}
    }
    if let Err(e) = service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        log_event(
            EVENTLOG_ERROR_TYPE,
            EVT_CONTROL_FAILED,
            &format!("服务分发器启动失败：{e:?}"),
        );
        std::process::exit(1);
    }
}

fn make_status(state: ServiceState) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: ServiceControlAccept::STOP,
        exit_code: ServiceExitCode::NO_ERROR,
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    }
}

fn service_main(_args: Vec<OsString>) {
    let handler = match sch::register(SERVICE_NAME, |control| {
        if control == ServiceControl::Stop {
            STOP.store(true, Ordering::SeqCst);
        }
        ServiceControlHandlerResult::NoError
    }) {
        Ok(h) => h,
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("注册服务控制处理函数失败：{e:?}"),
            );
            return;
        }
    };
    let _ = handler.set_service_status(make_status(ServiceState::Running));
    let overlay_exe = match overlay_exe_path() {
        Ok(p) => p,
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("无法确定覆盖层程序路径：{e:?}"),
            );
            let _ = handler.set_service_status(make_status(ServiceState::Stopped));
            return;
        }
    };
    // 启动自检：覆盖层程序在不在。缺失不退出服务（补齐文件后由监管循环自动拉起），
    // 但必须留一条可查的记录，否则服务看起来是运行中而屏幕上什么都不会出现。
    let mut last_missing: Option<Instant> = None;
    if overlay_exe.exists() {
        log_event(
            EVENTLOG_INFORMATION_TYPE,
            EVT_SERVICE_STARTED,
            &format!("服务已启动，覆盖层程序：{}", overlay_exe.display()),
        );
    } else {
        log_event(
            EVENTLOG_ERROR_TYPE,
            EVT_OVERLAY_MISSING,
            &format!(
                "启动自检失败：覆盖层程序不存在：{}。服务保持运行，补齐文件后会自动拉起覆盖层。",
                overlay_exe.display()
            ),
        );
        last_missing = Some(Instant::now());
    }
    // Job Object：KILL_ON_JOB_CLOSE，覆盖层进程绑定到它。服务退出（含被 SCM 强制杀）时
    // 内核关闭句柄，覆盖层自动被终止。
    let job = match unsafe { create_job() } {
        Ok(j) => j,
        Err(e) => {
            log_event(
                EVENTLOG_ERROR_TYPE,
                EVT_CONTROL_FAILED,
                &format!("创建 Job Object 失败：{e:?}"),
            );
            let _ = handler.set_service_status(make_status(ServiceState::Stopped));
            return;
        }
    };
    let mut last_launch_failure: Option<Instant> = None;
    // 本服务实例拉起的覆盖层进程号；只信任这个进程，其他同名残留进程一律清掉后重拉。
    let mut owned_pid: Option<u32> = None;
    while !STOP.load(Ordering::SeqCst) {
        if !overlay_exe.exists() {
            let due = last_missing.is_none_or(|t| t.elapsed() >= EVENT_REPEAT_INTERVAL);
            if due {
                log_event(
                    EVENTLOG_ERROR_TYPE,
                    EVT_OVERLAY_MISSING,
                    &format!("覆盖层程序仍不存在：{}", overlay_exe.display()),
                );
                last_missing = Some(Instant::now());
            }
        } else {
            last_missing = None;
        }
        match unsafe { overlay_pids() } {
            Ok(pids) => {
                // 清理不属于本实例的同名进程（上一次服务实例或手工启动留下的）
                for pid in pids {
                    if Some(pid) != owned_pid {
                        unsafe { terminate_pid(pid) };
                    }
                }
                let alive = owned_pid.is_some_and(|p| unsafe { process_alive(p) });
                if !alive {
                    owned_pid = None;
                    unsafe { wait_overlay_gone(Duration::from_secs(1)) };
                    if STOP.load(Ordering::SeqCst) {
                        break;
                    }
                    match unsafe { launch_overlay_in_session(job) } {
                        Ok(pid) => {
                            log_event(
                                EVENTLOG_INFORMATION_TYPE,
                                EVT_OVERLAY_LAUNCHED,
                                &format!("已在用户会话中拉起覆盖层，进程号 {pid}"),
                            );
                            owned_pid = Some(pid);
                            last_launch_failure = None;
                        }
                        Err(e) => {
                            let due = last_launch_failure.is_none_or(|t| t.elapsed() >= EVENT_REPEAT_INTERVAL);
                            if due {
                                log_event(
                                    EVENTLOG_ERROR_TYPE,
                                    EVT_OVERLAY_LAUNCH_FAILED,
                                    &format!("拉起覆盖层失败：{e:?}（没有已登录的交互用户时会这样）"),
                                );
                                last_launch_failure = Some(Instant::now());
                            }
                        }
                    }
                } else {
                    last_launch_failure = None;
                }
            }
            Err(e) => {
                let due = last_launch_failure.is_none_or(|t| t.elapsed() >= EVENT_REPEAT_INTERVAL);
                if due {
                    log_event(
                        EVENTLOG_ERROR_TYPE,
                        EVT_OVERLAY_LAUNCH_FAILED,
                        &format!("枚举进程失败：{e:?}"),
                    );
                    last_launch_failure = Some(Instant::now());
                }
            }
        }
        sleep_interruptible(SUPERVISE_INTERVAL);
    }
    // 服务停止：显式杀掉 Job Object 里的覆盖层，再关句柄；等残留进程真正退出后才报告停止。
    let _ = unsafe { TerminateJobObject(job, 1) };
    let _ = unsafe { CloseHandle(job) };
    if let Ok(pids) = unsafe { overlay_pids() } {
        for pid in pids {
            unsafe { terminate_pid(pid) };
        }
    }
    unsafe { wait_overlay_gone(Duration::from_secs(2)) };
    let _ = handler.set_service_status(make_status(ServiceState::Stopped));
    log_event(EVENTLOG_INFORMATION_TYPE, EVT_SERVICE_STOPPED, "服务已停止");
}

/// 可被停止信号打断的等待：按最长 100 毫秒切片检查 STOP。
fn sleep_interruptible(total: Duration) {
    const SLICE: Duration = Duration::from_millis(100);
    let deadline = Instant::now() + total;
    loop {
        if STOP.load(Ordering::SeqCst) {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        std::thread::sleep(SLICE.min(deadline - now));
    }
}

/// 创建并配置 Job Object（KILL_ON_JOB_CLOSE）。
unsafe fn create_job() -> Result<HANDLE> {
    let job = CreateJobObjectW(None, PWSTR::null())?;
    let mut limit: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
    limit.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    SetInformationJobObject(
        job,
        JobObjectExtendedLimitInformation,
        std::ptr::addr_of!(limit) as *const c_void,
        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
    )?;
    Ok(job)
}

/// 用 Toolhelp 快照枚举 pingfeng_native.exe 的所有 PID。
unsafe fn overlay_pids() -> Result<Vec<u32>> {
    let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
    if snap == INVALID_HANDLE_VALUE {
        return Ok(vec![]);
    }
    let mut entry: PROCESSENTRY32W = std::mem::zeroed();
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut out = Vec::new();
    if Process32FirstW(snap, &mut entry).is_ok() {
        loop {
            let name = String::from_utf16_lossy(&entry.szExeFile);
            let name = name.trim_end_matches(char::from(0)).to_ascii_lowercase();
            if name == OVERLAY_PROC {
                out.push(entry.th32ProcessID);
            }
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
    }
    let _ = CloseHandle(snap);
    Ok(out)
}

unsafe fn terminate_pid(pid: u32) {
    if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
        let _ = TerminateProcess(h, 1);
        let _ = CloseHandle(h);
    }
}

/// 进程是否仍在运行：打开查询权限句柄并判断退出码是否为 STILL_ACTIVE。
unsafe fn process_alive(pid: u32) -> bool {
    match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
        Ok(h) => {
            let mut code = 0u32;
            let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
            let _ = CloseHandle(h);
            alive
        }
        Err(_) => false,
    }
}

/// 等待所有 pingfeng_native.exe 退出：每 50 毫秒枚举一次，为空或超时返回。
unsafe fn wait_overlay_gone(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        match overlay_pids() {
            Ok(pids) if pids.is_empty() => return,
            Ok(_) => {}
            Err(_) => return,
        }
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn no_session_err() -> Error {
    Error::from_hresult(HRESULT(0x8007001fu32 as i32)) // 无活动登录会话
}

/// 在活动控制台会话中以用户令牌启动覆盖层 GUI，并把进程绑定到 Job Object。
unsafe fn launch_overlay_in_session(job: HANDLE) -> Result<u32> {
    let session = WTSGetActiveConsoleSessionId();
    if session == 0xFFFF_FFFF {
        return Err(no_session_err());
    }
    let mut token = HANDLE::default();
    WTSQueryUserToken(session, &mut token)?;
    if token.0.is_null() {
        return Err(no_session_err());
    }
    let mut dup = HANDLE::default();
    DuplicateTokenEx(
        token,
        TOKEN_ALL_ACCESS,
        None,
        SecurityImpersonation,
        TokenPrimary,
        &mut dup,
    )?;
    let _ = CloseHandle(token);
    let mut env: *mut c_void = std::ptr::null_mut();
    CreateEnvironmentBlock(&mut env, Some(dup), false)?;
    let mut cmdline: Vec<u16> = overlay_exe_path()?
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let desktop: Vec<u16> = "winsta0\\default".encode_utf16().chain(std::iter::once(0)).collect();
    let mut si: STARTUPINFOW = std::mem::zeroed();
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.lpDesktop = PWSTR(desktop.as_ptr() as *mut u16);
    let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
    let flags = PROCESS_CREATION_FLAGS(CREATE_UNICODE_ENVIRONMENT.0 | CREATE_NO_WINDOW.0);
    let r = CreateProcessAsUserW(
        Some(dup),
        None,
        Some(PWSTR(cmdline.as_mut_ptr())),
        None,
        None,
        false,
        flags,
        Some(env),
        None,
        &si,
        &mut pi,
    );
    DestroyEnvironmentBlock(env);
    let _ = CloseHandle(dup);
    r?;
    // 把覆盖层进程绑定到 Job Object：服务退出时内核自动终止它。
    AssignProcessToJobObject(job, pi.hProcess)?;
    let _ = CloseHandle(pi.hProcess);
    let _ = CloseHandle(pi.hThread);
    Ok(pi.dwProcessId)
}
