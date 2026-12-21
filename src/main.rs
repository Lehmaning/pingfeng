//! Pingfeng 实时屏幕滤镜覆盖层（Windows，Direct3D 11 + 计算着色器）。
//!
//! 管线（全 GPU，CPU 只做 GDI 抓屏）：
//!   1. GDI BitBlt 抓整屏到 DIB 缓冲（capture.rs），上传纹理
//!   2. CopyResource 原图到输出，绑定当前计算着色器与 cbuffer，Dispatch
//!   3. 整屏结果写入置顶不透明覆盖层（overlay.rs，WDA_EXCLUDEFROMCAPTURE 防回授）
//!
//! 引擎是通用着色器运行器，不内嵌任何效果分支；当前着色器由 config.toml
//! `[shader].name` 指定（默认 dim，对应开源 shaders/dim.hlsl，只做亮度缩放）。
//! 保护着色器 protect.hlsl 经 GitHub Release 分发，不在公开仓库。
//!
//! 亮度由 %LOCALAPPDATA%\Pingfeng\config.toml 控制（只存开关与参数，不含公式）：
//!   - 整机亮度（热键循环配置档位，带线性过渡，transition_ms 可配置）
//!   - 热重载：改 config.toml 每秒自动生效，无需重启
//!
//! 热键（候选键依次尝试注册，本机实际注册成功的是 Ctrl+Alt+F/B/Q）：
//!   - 切换：Ctrl+Alt+F
//!   - 亮度档位：Ctrl+Alt+B
//!   - 退出：Ctrl+Alt+Q
//!
//! 命令行：
//!   --off        以关闭防窥状态启动
//!   --dump <dir> 把 src/targ/out 三张纹理导出 PNG（离线核对用）
//!   --precompile [dir] 把着色器编译成 DXBC 后退出（生成分发版本用）
#![windows_subsystem = "windows"]
mod capture;
mod config;
mod compute;
mod logf;
mod overlay;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use compute::{ShaderParams, Protector};
use overlay::Overlay;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::HiDpi::*;

const HOT_TOGGLE: i32 = 1;
const HOT_DIM: i32 = 3;
const HOT_EXIT: i32 = 2;

// 过渡推进：按真实经过时间在 duration_ms 内把亮度从 from 线性推进到 target。
// duration_ms 为 0 时直接返回 target；返回值按到达时刻对齐，避免浮点误差残留。
fn advance_alpha(from: f32, target: f32, elapsed_ms: f32, duration_ms: u32) -> f32 {
    if duration_ms == 0 {
        return target;
    }
    let t = (elapsed_ms / duration_ms as f32).clamp(0.0, 1.0);
    if t >= 1.0 {
        target
    } else {
        from + (target - from) * t
    }
}

// 主屏是否变化：设备名不同，或矩形 (x, y, w, h) 任一不同。
fn display_changed(old_label: &str, old_rect: (i32, i32, u32, u32), new_label: &str, new_rect: (i32, i32, u32, u32)) -> bool {
    old_label != new_label || old_rect != new_rect
}

// 枚举所有附加到桌面的输出，按桌面原点覆盖加分 + 面积打分选主屏
fn find_primary_output(factory: &IDXGIFactory) -> Result<(String, RECT)> {
    unsafe {
        let mut best: Option<(i64, String, RECT)> = None;
        for i in 0..16 {
            let adapter = match factory.EnumAdapters(i) {
                Ok(a) => a,
                Err(_) => break,
            };
            for j in 0..8 {
                let output = match adapter.EnumOutputs(j) {
                    Ok(o) => o,
                    Err(_) => break,
                };
                let desc = output.GetDesc()?;
                if desc.AttachedToDesktop.into() {
                    let name = String::from_utf16_lossy(&desc.DeviceName);
                    let r = desc.DesktopCoordinates;
                    let area = ((r.right - r.left) as i64) * ((r.bottom - r.top) as i64);
                    let origin_covered = (r.left <= 0 && r.top <= 0) as i64;
                    let score = area + origin_covered * 10_000_000;
                    let take = best.as_ref().map(|(s, _, _)| score > *s).unwrap_or(true);
                    if take {
                        best = Some((score, name, r));
                    }
                }
            }
        }
        if let Some((_, name, r)) = best {
            Ok((name, r))
        } else {
            Err(Error::from_hresult(HRESULT(0x80070490u32 as i32)))
        }
    }
}

fn main() -> Result<()> {
    run()
}

fn run() -> Result<()> {
    unsafe {
        logf::init();
        crate::logln!("[init] DPI 感知");
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // --precompile [dir]：把所有着色器编译成 DXBC 后退出（生成分发版本用）
        {
            let args: Vec<String> = std::env::args().collect();
            if let Some(pos) = args.iter().position(|a| a == "--precompile") {
                let dir = args.get(pos + 1).cloned().unwrap_or_else(|| {
                    let mut d = std::env::current_exe()
                        .ok()
                        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
                        .unwrap_or_else(|| std::path::PathBuf::from("."));
                    d.push("shaders");
                    d.push("precompiled");
                    d.to_string_lossy().into_owned()
                });
                match compute::precompile_all(&std::path::PathBuf::from(&dir)) {
                    Ok(()) => crate::logln!("[precompile] 完成，输出目录：{dir}"),
                    Err(e) => crate::logln!("[precompile] 失败：{e:?}"),
                }
                return Ok(());
            }
        }

        let factory = CreateDXGIFactory1()?;
        let (mut label, rect) = find_primary_output(&factory)?;
        // 本机 D3D11CreateDevice(None, ...) 直接报 E_INVALIDARG，必须枚举 adapter 后传入
        let adapter = factory.EnumAdapters(0)?;
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        crate::logln!("[init] creating device on adapter0");
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE(std::ptr::null_mut()),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device = device.unwrap();
        let context = context.unwrap();
        crate::logln!("[init] device ok");
        let (mut x, mut y) = (rect.left, rect.top);
        let (mut w, mut h) = ((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32);
        crate::logln!("[init] 主屏 {label} ({x},{y} {w}x{h})");

        let factory2 = factory.cast::<IDXGIFactory2>()?;
        let title_buf = "Pingfeng\0".encode_utf16().collect::<Vec<u16>>();
        let mut overlay = Overlay::new(&device, &factory2, x, y, w, h, PCWSTR(title_buf.as_ptr()))?;
        crate::logln!("[init] overlay ok");

        // 特效配置（config.toml，只存开关与参数）
        let cfg_path = config::config_path();
        let (mut cfg, cfg_warnings) = config::load_or_create(&cfg_path);
        for w2 in &cfg_warnings {
            crate::logln!("[config] {w2}");
        }

        let mut protector = Protector::new(
            device.clone(), context.clone(), w, h,
            &cfg.shader.name, cfg.shader.path.as_deref(),
        )?;
        crate::logln!("[init] protector ok (shader={})", cfg.shader.name);

        let mut cap = capture::ScreenCapture::new(x, y, w, h)?;
        crate::logln!("[init] 抓屏就绪");
        let mut params = ShaderParams::from_config(&cfg);
        // 启动亮度直接取配置值，不吸附到任何固定档位
        let mut current_alpha = if cfg.brightness.enabled { cfg.brightness.level } else { 1.0 };
        let mut target_alpha = current_alpha;
        let mut from_alpha = current_alpha;
        let mut transition_started = Instant::now();
        // 过渡时长在开始过渡时锁定：热重载 transition_ms 只影响后续过渡
        let mut active_transition_ms = cfg.brightness.transition_ms;
        params.alpha = current_alpha;
        crate::logln!("[init] shader={} sigma={} grid={} pix={} gamma={} brightness={} ({}%) 配置 {}",
            cfg.shader.name, params.sigma, params.grid, params.pix_size, params.gamma,
            params.alpha, (params.alpha * 100.0) as u32, cfg_path.display());
        crate::logln!("[zorder] enabled={} coalesce_ms={} fallback_interval_ms={} hook={}",
            cfg.zorder.enabled, cfg.zorder.coalesce_ms, cfg.zorder.fallback_interval_ms,
            if overlay.zorder_hook.is_some() { "installed" } else { "failed" });
        if overlay.zorder_hook.is_none() {
            crate::logln!("[zorder] 警告：层级变化事件钩子安装失败，退化为仅备用定时器模式");
        }

        const TOGGLE_KEYS: [u32; 8] = [0x46, 0x44, 0x42, 0x47, 0x4C, 0x4D, 0x54, 0x59]; // F 优先，退 D
        const DIM_KEYS: [u32; 8] = [0x42, 0x47, 0x4C, 0x4D, 0x54, 0x59, 0x55, 0x49];
        const EXIT_KEYS: [u32; 8] = [0x51, 0x57, 0x45, 0x52, 0x54, 0x59, 0x55, 0x4F];
        let mut toggle_vk = TOGGLE_KEYS[0];
        let mut dim_vk = DIM_KEYS[0];
        let mut exit_vk = EXIT_KEYS[0];
        for vk in TOGGLE_KEYS.iter() {
            if Overlay::register_hotkey(overlay.hwnd, HOT_TOGGLE, *vk).is_ok() { toggle_vk = *vk; break; }
        }
        for vk in DIM_KEYS.iter() {
            if Overlay::register_hotkey(overlay.hwnd, HOT_DIM, *vk).is_ok() { dim_vk = *vk; break; }
        }
        for vk in EXIT_KEYS.iter() {
            if Overlay::register_hotkey(overlay.hwnd, HOT_EXIT, *vk).is_ok() { exit_vk = *vk; break; }
        }
        crate::logln!("[hotkey] 切换键 Ctrl+Alt+{}", (toggle_vk as u8) as char);
        crate::logln!("[hotkey] 亮度档位键 Ctrl+Alt+{}", (dim_vk as u8) as char);
        crate::logln!("[hotkey] 退出键 Ctrl+Alt+{}", (exit_vk as u8) as char);

        let enabled = AtomicBool::new(!std::env::args().any(|a| a == "--off"));
        if !enabled.load(Ordering::Relaxed) {
            crate::logln!("[init] --off：覆盖层隐藏，按热键显示");
            overlay.set_enabled(false);
        }

        let mut last_cfg_check = Instant::now();
        let mut last_cfg_mtime = config::file_mtime(&cfg_path);
        let mut shown: u64 = 0;
        let mut overlay_transparent = false;
        let mut fallback_logged = false;
        let mut fallback_active = false;
        let start = Instant::now();
        // 置顶重申状态：首次进入循环立即执行一次
        let mut last_zorder_reassert_ms = 0u64;
        let mut last_reorder_seen_ms = 0u64;
        let mut zorder_first = true;
        // 主屏复查：收到显示器变化消息立即处理，否则每 2 秒复查一次；
        // 重建失败时置位重试标志，下一轮先重试（失败后短暂休眠 200ms）。
        let mut last_display_check = Instant::now();
        let mut display_rebuild_pending = false;

        loop {
            if !Overlay::pump() {
                crate::logln!("[main] 收到退出消息");
                break;
            }
            // 主屏复查与重建：显示器/设备变化消息触发，或每 2 秒周期复查一次。
            // 重建只换交换链后备缓冲、着色器纹理与抓屏缓冲，不重置亮度、过渡与开关状态。
            let display_msg = Overlay::take_display_changed();
            if display_msg || display_rebuild_pending || last_display_check.elapsed() >= Duration::from_secs(2) {
                last_display_check = Instant::now();
                match find_primary_output(&factory) {
                    Ok((new_label, new_rect)) => {
                        let (nx, ny) = (new_rect.left, new_rect.top);
                        let (nw, nh) = ((new_rect.right - new_rect.left) as u32, (new_rect.bottom - new_rect.top) as u32);
                        if display_rebuild_pending || display_changed(&label, (x, y, w, h), &new_label, (nx, ny, nw, nh)) {
                            crate::logln!("[display] 主屏变化: {label} ({x},{y} {w}x{h}) -> {new_label} ({nx},{ny} {nw}x{nh})");
                            context.Flush();
                            let mut step = "overlay";
                            let rebuilt = overlay.resize(&device, nx, ny, nw, nh)
                                .and_then(|_| {
                                    step = "protector";
                                    protector.resize(nw, nh)
                                })
                                .and_then(|_| {
                                    step = "capture";
                                    capture::ScreenCapture::new(nx, ny, nw, nh).map(|c| {
                                        cap = c;
                                    })
                                });
                            match rebuilt {
                                Ok(()) => {
                                    label = new_label;
                                    x = nx;
                                    y = ny;
                                    w = nw;
                                    h = nh;
                                    display_rebuild_pending = false;
                                    crate::logln!("[display] 重建完成: {label} ({x},{y} {w}x{h})");
                                }
                                Err(e) => {
                                    display_rebuild_pending = true;
                                    crate::logln!("[display] 重建失败于 {step}: {e:?}，保留原状态，200ms 后重试");
                                    std::thread::sleep(Duration::from_millis(200));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        crate::logln!("[display] 主屏复查失败: {e:?}，2 秒后重试");
                    }
                }
            }
            let hk = Overlay::take_hotkey();
            if hk == HOT_EXIT {
                crate::logln!("[hotkey] 退出");
                break;
            }
            if hk == HOT_TOGGLE {
                let on = !enabled.load(Ordering::Relaxed);
                enabled.store(on, Ordering::Relaxed);
                overlay.set_enabled(on);
                crate::logln!("[hotkey] 模式切换: 防窥{}", if on { "开" } else { "关" });
            }
            if hk == HOT_DIM && cfg.brightness.enabled && !cfg.brightness.levels.is_empty() {
                let levels = &cfg.brightness.levels;
                let idx = levels.iter().position(|l| (*l - target_alpha).abs() < 1e-6);
                let next = match idx {
                    Some(i) => (i + 1) % levels.len(),
                    None => 0,
                };
                from_alpha = current_alpha;
                target_alpha = levels[next];
                transition_started = Instant::now();
                active_transition_ms = cfg.brightness.transition_ms;
                crate::logln!("[hotkey] 亮度档位: {:.0}% -> {:.0}% ({}ms 过渡)",
                    current_alpha * 100.0, target_alpha * 100.0, active_transition_ms);
            }
            // 渐变：按真实经过时间线性推进当前亮度
            if (current_alpha - target_alpha).abs() > f32::EPSILON {
                let elapsed_ms = transition_started.elapsed().as_millis() as f32;
                current_alpha = advance_alpha(from_alpha, target_alpha, elapsed_ms, active_transition_ms);
                params.alpha = current_alpha;
            }
            // 配置热重载：每秒检查一次文件修改时间
            if last_cfg_check.elapsed() >= Duration::from_secs(1) {
                last_cfg_check = Instant::now();
                let m_now = config::file_mtime(&cfg_path);
                if m_now != last_cfg_mtime {
                    last_cfg_mtime = m_now;
                    let (new_cfg, warns) = config::load_or_create(&cfg_path);
                    for w2 in &warns {
                        crate::logln!("[config] {w2}");
                    }
                    // 亮度：只有 level 或 enabled 变化才立即生效，不经过渡
                    let brightness_changed = new_cfg.brightness.level != cfg.brightness.level
                        || new_cfg.brightness.enabled != cfg.brightness.enabled;
                    if brightness_changed {
                        let new_target = if new_cfg.brightness.enabled { new_cfg.brightness.level } else { 1.0 };
                        crate::logln!("[config] 亮度热重载: enabled={} level={} -> enabled={} level={}，立即生效（不经过渡）",
                            cfg.brightness.enabled, cfg.brightness.level,
                            new_cfg.brightness.enabled, new_cfg.brightness.level);
                        target_alpha = new_target;
                        current_alpha = new_target;
                        from_alpha = new_target;
                        transition_started = Instant::now();
                    }
                    if new_cfg.brightness.levels != cfg.brightness.levels
                        || new_cfg.brightness.transition_ms != cfg.brightness.transition_ms
                    {
                        crate::logln!("[config] 亮度参数热重载: levels={:?} transition_ms={}（当前亮度不变）",
                            new_cfg.brightness.levels, new_cfg.brightness.transition_ms);
                    }
                    if new_cfg.shader.name != cfg.shader.name
                        || new_cfg.shader.path != cfg.shader.path
                    {
                        crate::logln!("[config] 着色器热重载: {} ({:?}) -> {} ({:?})",
                            cfg.shader.name, cfg.shader.path, new_cfg.shader.name, new_cfg.shader.path);
                        match protector.reload_shader(&new_cfg.shader.name, new_cfg.shader.path.as_deref()) {
                            Ok(()) => crate::logln!("[config] 着色器热重载成功: {}", new_cfg.shader.name),
                            Err(e) => crate::logln!("[config] 着色器热重载失败: {e:?}"),
                        }
                    }
                    let mut new_params = ShaderParams::from_config(&new_cfg);
                    new_params.alpha = current_alpha;
                    if new_params.sigma != params.sigma
                        || new_params.grid != params.grid
                        || new_params.pix_size != params.pix_size
                        || new_params.gamma != params.gamma
                    {
                        crate::logln!("[config] 热重载 sigma={} grid={} pix={} gamma={}",
                            new_params.sigma, new_params.grid, new_params.pix_size, new_params.gamma);
                    }
                    params = new_params;
                    if new_cfg.zorder.enabled != cfg.zorder.enabled
                        || new_cfg.zorder.coalesce_ms != cfg.zorder.coalesce_ms
                        || new_cfg.zorder.fallback_interval_ms != cfg.zorder.fallback_interval_ms
                    {
                        crate::logln!("[zorder] 热重载 enabled={} coalesce_ms={} fallback_interval_ms={}",
                            new_cfg.zorder.enabled, new_cfg.zorder.coalesce_ms, new_cfg.zorder.fallback_interval_ms);
                    }
                    cfg = new_cfg;
                }
            }
            if !enabled.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            // 置顶重申：首次立即执行；层级变化事件经过合并窗口后触发；备用间隔兜底。
            if cfg.zorder.enabled {
                let now_ms = Overlay::now_ms();
                let event_ms = Overlay::last_reorder_ms();
                let event_ready = event_ms > last_reorder_seen_ms
                    && now_ms.saturating_sub(event_ms) >= cfg.zorder.coalesce_ms as u64;
                let fallback_ready = zorder_first
                    || now_ms.saturating_sub(last_zorder_reassert_ms) >= cfg.zorder.fallback_interval_ms as u64;
                if event_ready || fallback_ready {
                    match overlay.reassert_topmost() {
                        Ok(()) => {
                            crate::logln!("[zorder] 重申置顶: 事件={} 距上次={}ms 合并={}ms 备用={}ms",
                                event_ms, now_ms.saturating_sub(last_zorder_reassert_ms),
                                cfg.zorder.coalesce_ms, cfg.zorder.fallback_interval_ms);
                            last_zorder_reassert_ms = now_ms;
                            if event_ready {
                                last_reorder_seen_ms = event_ms;
                            }
                            zorder_first = false;
                        }
                        Err(e) => {
                            crate::logln!("[zorder] 置顶重申失败（继续运行）: {e:?}");
                        }
                    }
                }
            }
            // 抓屏不可用（WDA 失败）或着色器加载失败：禁止抓屏，回退黑层调暗。
            // 黑层不依赖着色器，调暗仍然生效；日志明确记录原因。
            let in_fallback = !overlay.wda_ok || protector.is_passthrough();
            if !in_fallback {
                fallback_logged = false;
                if fallback_active {
                    // 从黑层回退恢复：恢复不透明，并重置透明标记，
                    // 让后续透明分支或抓屏分支按当前状态重新设定 alpha
                    overlay.set_alpha(255);
                    fallback_active = false;
                    overlay_transparent = false;
                    crate::logln!("[main] 退出黑层回退，恢复正常呈现");
                }
            }
            if in_fallback {
                fallback_active = true;
                if !fallback_logged {
                    if protector.is_passthrough() {
                        crate::logln!("[main] 着色器加载失败，回退黑层调暗（无保护滤镜）");
                    } else {
                        crate::logln!("[main] WDA 设置失败，回退黑层调暗");
                    }
                    fallback_logged = true;
                }
                let a = ((1.0 - current_alpha) * 255.0).round().clamp(0.0, 255.0) as u8;
                overlay.set_alpha(a);
                unsafe { overlay.present_black(&context); }
                shown += 1;
                if shown % 30 == 0 {
                    let el = start.elapsed();
                    crate::logln!("[main] {} 帧, {:.1} FPS, 运行 {:.0}s", shown, shown as f64 / el.as_secs_f64(), el.as_secs_f64());
                }
                std::thread::sleep(Duration::from_millis(16));
                continue;
            }
            // 跳过规则：着色器报告不需要抓屏时，覆盖层保持透明
            if !protector.needs_capture(current_alpha) {
                if !overlay_transparent {
                    overlay.set_alpha(0);
                    overlay_transparent = true;
                    crate::logln!("[main] 跳过抓屏：当前状态无需抓屏，覆盖层保持透明");
                }
                shown += 1;
                if shown % 30 == 0 {
                    let el = start.elapsed();
                    crate::logln!("[main] {} 帧, {:.1} FPS, 运行 {:.0}s", shown, shown as f64 / el.as_secs_f64(), el.as_secs_f64());
                }
                std::thread::sleep(Duration::from_millis(16));
                continue;
            }
            if overlay_transparent {
                overlay.set_alpha(255);
                overlay_transparent = false;
                crate::logln!("[main] 退出跳过：覆盖层恢复不透明，准备呈现");
            }
            // 抓屏 -> 上传 -> 着色器 -> 覆盖层显示
            if let Err(e) = cap.grab() {
                crate::logln!("[main] 抓屏失败: {e:?}，跳过本帧");
                std::thread::sleep(Duration::from_millis(16));
                continue;
            }
            context.UpdateSubresource(&protector.upload_tex, 0, None, cap.bits as *const _, cap.stride, 0);
            protector.run(&params)?;
            overlay.present(&context, &protector.out_tex)?;
            shown += 1;
            if shown % 30 == 0 {
                let el = start.elapsed();
                crate::logln!("[main] {} 帧, {:.1} FPS, 运行 {:.0}s", shown, shown as f64 / el.as_secs_f64(), el.as_secs_f64());
            }
            std::thread::sleep(Duration::from_millis(16));
        }

        // 可选：--dump <dir> 导出 src/targ/out 三张纹理（离线核对用）
        if let Some(pos) = std::env::args().position(|a| a == "--dump") {
            if let Some(dir) = std::env::args().nth(pos + 1) {
                let dump_to = |name: &str, tex: &ID3D11Texture2D| -> Result<()> {
                    let mut rtex: Option<ID3D11Texture2D> = None;
                    device.CreateTexture2D(&D3D11_TEXTURE2D_DESC {
                        Width: w,
                        Height: h,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    }, None, Some(&mut rtex))?;
                    let rt = rtex.unwrap();
                    context.CopyResource(&rt, tex);
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    context.Map(&rt, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                    let bytes = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, (mapped.RowPitch as u32 * h) as usize) };
                    let rgba: Vec<u8> = bytes.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect();
                    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
                    match image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(w, h, rgba) {
                        Some(img) => match img.save(&path) {
                            Ok(()) => crate::logln!("[dump] 已导出 {} -> {}", name, path.display()),
                            Err(e) => crate::logln!("[dump] 保存失败: {e:?}"),
                        },
                        None => crate::logln!("[dump] 像素缓冲尺寸不符，导出 {} 失败", name),
                    }
                    Ok(())
                };
                let _ = dump_to("src", &protector.src_tex);
                let _ = dump_to("targ", &protector.targ_tex);
                let _ = dump_to("out", &protector.out_tex);
            }
        }

        overlay.uninstall_zorder_hook();
        Overlay::unregister_hotkey(overlay.hwnd, HOT_TOGGLE);
        Overlay::unregister_hotkey(overlay.hwnd, HOT_DIM);
        Overlay::unregister_hotkey(overlay.hwnd, HOT_EXIT);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{advance_alpha, display_changed};

    #[test]
    fn zero_duration_jumps_to_target() {
        assert_eq!(advance_alpha(1.0, 0.33, 0.0, 0), 0.33);
        assert_eq!(advance_alpha(0.5, 1.0, 100.0, 0), 1.0);
    }

    #[test]
    fn linear_midpoint() {
        let mid = advance_alpha(1.0, 0.33, 100.0, 200);
        assert!((mid - 0.665).abs() < 1e-6, "mid={mid}");
    }

    #[test]
    fn clamps_before_start_and_after_end() {
        assert_eq!(advance_alpha(1.0, 0.33, -50.0, 200), 1.0);
        assert_eq!(advance_alpha(1.0, 0.33, 500.0, 200), 0.33);
    }

    #[test]
    fn display_rect_change_detected() {
        // 设备名不变、矩形变化 → 需要重建
        assert!(display_changed("\\\\.\\DISPLAY1", (0, 0, 1920, 1080), "\\\\.\\DISPLAY1", (0, 0, 1024, 768)));
        // 设备名变化、矩形不变 → 需要重建
        assert!(display_changed("\\\\.\\DISPLAY1", (0, 0, 1920, 1080), "WinDisc", (0, 0, 1920, 1080)));
    }

    #[test]
    fn display_unchanged_skips_rebuild() {
        // 两者都不变 → 不重建
        assert!(!display_changed("\\\\.\\DISPLAY1", (0, 0, 1920, 1080), "\\\\.\\DISPLAY1", (0, 0, 1920, 1080)));
    }

    #[test]
    fn dim_pixel_mapping() {
        // 调暗着色器语义：saturate(rgb * alpha)，alpha=0.5 时白像素变灰、alpha 保持 1
        let alpha = 0.5f32;
        let src = [1.0f32, 1.0, 1.0, 1.0];
        let out = [
            (src[0] * alpha).clamp(0.0, 1.0),
            (src[1] * alpha).clamp(0.0, 1.0),
            (src[2] * alpha).clamp(0.0, 1.0),
            src[3],
        ];
        assert_eq!(out, [0.5, 0.5, 0.5, 1.0]);
    }
}






