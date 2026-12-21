# Design: 显示器拓扑变化自适应与服务重启恢复

## Context

- 现状（2026-12-21 复核）：`src/main.rs:131` 只调用一次 `find_primary_output`，`src/main.rs:157-173` 用这一次结果建 `Overlay`、`Protector`、`ScreenCapture`。`src/overlay.rs:60-75` 的 `wndproc` 只处理 `WM_HOTKEY`、`WM_NCHITTEST`、`WM_DESTROY`。`src/overlay.rs:19-30` 持有交换链、后备缓冲、纯黑纹理与尺寸。`src/compute.rs:111-182` 的 `Protector::new` 按 w/h 创建 5 张纹理、3 个 SRV、1 个 UAV；`src/capture.rs:21-56` 的 `ScreenCapture::new` 按 (x,y,w,h) 创建 DIB 与兼容 DC。
- 现场日志证据（2026-12-14）：第一份日志显示覆盖层在 1024x768 时按 1920x1080 运行 6 小时无重建；2026-12-21 复核本机 overlay.log 只有一段 `[init] 主屏 \\.\DISPLAY1 (0,0 1920x1080)`，覆盖层启动后桌面主屏变成虚拟显示器 WinDisc 1024x768。
- 服务侧：`src/service.rs:447-471` 只判断 `overlay_pids()` 是否为空；`src/service.rs:513-535` 只按进程名匹配；`src/service.rs:484` 用 `sleep(SUPERVISE_INTERVAL)`（5 秒）不可中断；停止路径见 `src/service.rs:469-495`。服务由自身 `--install` 注册，不由 nssm 注册；nssm 只对服务发 SCM 停止/启动。

## Goals / Non-Goals

目标：

1. 虚拟显示器接入/断开或分辨率变化后，覆盖层在一帧内（消息触发）或最迟 2 秒内（周期复查）按新主屏矩形重建，且不丢失亮度、过渡、开关、透明与回退状态。
2. 服务重启（SCM 停止再启动、nssm restart）后一定得到一个本服务实例拉起的覆盖层，不受残留进程影响；停止能及时完成。
3. 不改配置文件结构，不新增依赖。

非目标：

- 不支持没有活动控制台会话时拉起覆盖层（沿用现有事件与重试）。
- 不改变主屏选择启发式（`find_primary_output` 的评分规则）。
- 不在本变更处理外部控制接口、渐变曲线与可视化控件（后续变更）。
- 不做按显示器 DPI 缩放或非整数缩放适配。

## Decisions

### D1：在原 HWND 上调整，不重建窗口

`Overlay` 保留现有 HWND，新增 `resize(&mut self, device, x, y, w, h) -> Result<()>`：释放本地后备缓冲引用后调用 `IDXGISwapChain1::ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, 0)`，重新 `GetBuffer(0)` 并重建纯黑纹理，再 `SetWindowPos(HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE)`。理由：热键通过 `RegisterHotKey(Some(hwnd), ...)` 绑定到窗口句柄，置顶钩子与 `WM_DISPLAYCHANGE` 广播也依赖现有窗口；保留 HWND 后无需重复注册与重装钩子，也符合"热键重建后仍可用"的需求。`back` 字段由 `ID3D11Texture2D` 改为 `Option<ID3D11Texture2D>`，以便在 `ResizeBuffers` 前释放本地引用。

顺序：先创建新尺寸的纯黑纹理（失败时不动现有状态）→ `self.back = None` → 调 `ResizeBuffers`；若 `ResizeBuffers` 失败，用 `GetBuffer(0)` 恢复旧后备缓冲引用并返回错误 → 成功后写入新后备缓冲、纯黑纹理与尺寸 → `SetWindowPos`。调用前主循环执行 `context.Flush()`，减少上下文引用后备缓冲的机会。

### D2：触发源为窗口消息加 2 秒周期复查

`wndproc` 增加 `WM_DISPLAYCHANGE | WM_DEVICECHANGE` 分支：置位静态原子 `DISPLAY_CHANGED`，然后交 `DefWindowProcW` 处理。主循环每帧读取并清零该标志（`Overlay::take_display_changed`），并维护 `last_display_check`，每 2 秒重新调用 `find_primary_output(factory)` 一次。两者共用同一判断：新设备名或新矩形与当前值不同才进入重建。理由：虚拟显示器接入/断开与分辨率变化在多数情况会广播消息，但部分远程/虚拟驱动只改 DXGI 输出而不同步广播，周期复查兜底。

### D3：重建顺序与失败重试

主循环按以下顺序执行：`context.Flush()` → `overlay.resize(&device, nx, ny, nw, nh)` → `protector.resize(nw, nh)` → `cap = ScreenCapture::new(nx, ny, nw, nh)`。三步均成功才更新主循环的 `(label, x, y, w, h)` 并记录"重建完成"。任一步失败：记录失败步骤与错误，保持在原逻辑状态并设置重试标志，下一轮主循环继续复查并重试（重试前短暂休眠 200 毫秒）。各步骤对相同新尺寸重复调用应无副作用：`overlay.resize` 在新尺寸相同且窗口已在目标位置时只重复 `SetWindowPos`；`protector.resize` 在新尺寸相同时直接返回成功；`ScreenCapture::new` 每次新建对象替换旧对象（旧对象在赋值时析构并释放 GDI 资源）。`ScreenCapture` 保持 `src/capture.rs` 现有结构，不改文件。

### D4：`Protector` 纹理集合抽成私有 `Targets`

`src/compute.rs` 新增私有结构 `Targets { src_tex, upload_tex, tmp_tex, targ_tex, out_tex, src_srv, tmp_srv, targ_srv, out_uav }` 与 `Targets::new(device, w, h)`；`Protector::new` 用它创建纹理与视图，`Protector::resize(&mut self, w, h)` 重新创建成功后替换字段并更新 `w/h`，调用前 `self.context.Flush()`。着色器对象（`shader_cs`、`blur_cs`）与 cbuffer 与尺寸无关，不重加载；所有 `Dispatch` 的线程组数由现有 `self.w/self.h` 计算，自动跟随新尺寸。`ShaderParams` 与 `from_config` 不变。

### D5：重建不改运行时状态

主循环中的 `enabled`、`current_alpha`、`target_alpha`、`from_alpha`、`transition_started`、`active_transition_ms`、`overlay_transparent`、`fallback_active`、`fallback_logged` 均不在重建时重置。`set_alpha` 设置的窗口分层透明度在 `SetWindowPos` 后保持；隐藏窗口（`ShowWindow(SW_HIDE)`）在 `SetWindowPos(SWP_NOACTIVATE)` 后保持隐藏。重建完成后当帧直接进入正常流程，按当前状态选择回退、跳过或抓屏呈现。

### D6：服务用"本实例拉起的进程号"监督，清理一切非本实例同名进程

`service_main` 新增局部变量 `owned_pid: Option<u32>`。每轮监督：

1. 调 `overlay_pids()` 枚举全部 `pingfeng_native.exe` 进程号。
2. 对每个不等于 `owned_pid` 的进程号执行 `terminate_pid`。
3. 用 `process_alive(owned_pid)`（`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetExitCodeProcess` 判 `STILL_ACTIVE`）确认本实例进程是否存活；不存活则清空 `owned_pid`，等待残留进程退出（`wait_overlay_gone`，每次 50 毫秒轮询，最多 1 秒），再 `launch_overlay_in_session(job)`；成功后写入 `owned_pid` 并记录事件 1001。
4. 本实例进程存活时保持不动。

理由：`overlay_pids` 只看进程名，无法区分本服务实例刚拉起的进程与上一次服务实例或手工启动留下的进程；只要残留进程存在，旧逻辑就不会再拉起。`process_alive` 只依赖已有 `Win32_System_Threading` feature。

`wait_overlay_gone` 同时用于停止路径：`TerminateJobObject` → `CloseHandle(job)` → 对 `overlay_pids()` 返回的残留逐个 `terminate_pid` → `wait_overlay_gone(Duration::from_secs(2))`，之后才记录服务已停止事件（1008），保证 SCM 置 Stopped 时旧覆盖层已退出，随后的 restart 不会撞上残留进程。

### D7：可中断等待

`SUPERVISE_INTERVAL` 仍为 5 秒（现有常量）；新增 `sleep_interruptible(total)` 把它切分为最长 100 毫秒的休眠片段，每片检查 `STOP` 原子量，使停止响应在 500 毫秒内完成。其余行为（无活动会话重试、事件 1002 限频 60 秒、启动自检事件 1000/1003、安装、卸载、状态查询）不变。无会话与拉起失败仍按现有限频规则记录 1002。

## Risks / Trade-offs

- `ResizeBuffers` 失败后恢复依赖 `GetBuffer(0)` 取回旧后备缓冲；如果交换链处于设备丢失状态，恢复也会失败，此时 `overlay.back` 为 None，后续 `present`/`present_black` 需要检查并跳过（不能 `unwrap` 崩溃）。实现中 `present` 在 `back` 为 None 时直接返回错误，主循环抓屏分支会记录"呈现失败"，等下次重建重试。
- 重建期间旧纹理与新纹理短暂同时存在（5 张 1920x1080 BGRA 纹理约各 8MB），峰值内存多约 40MB；同尺寸不重建。
- 2 秒周期复查每次调用 `find_primary_output`（枚举 adapter/output），开销远小于一帧抓屏与计算着色器调度。
- 清理非本实例覆盖层会终止手工启动的 `pingfeng_native.exe`；这与服务是唯一实例管理者的约定一致。
- 本机事件日志正文为空（见只读排查），排障时事件编号仍可读取；新行为不新增事件编号。
- 主屏变化幅度仅由 `find_primary_output` 的输出决定；如果虚拟显示器与物理屏评分相同或系统报告的输出顺序变化导致选了另一个屏，这是现有选择规则的延续，不在本次变更内改变。

## Migration Plan

这是一个纯代码修复，无配置迁移、无数据迁移：

1. 修改 `src/overlay.rs`、`src/compute.rs`、`src/main.rs`（显示器拓扑重建）。
2. 修改 `src/service.rs`（监督与停止）。
3. 远端编译与单元测试；本机安装新版本并重启服务后做一次实机验收（断开远程桌面后观察重建日志、重启服务后观察 1001 事件与新进程）。
4. 旧配置无需修改；回退代码即可回到原行为。

## Open Questions

- 没有解决：服务没有活动控制台会话时无法拉起覆盖层，是否需要枚举远程/断开会话或改用其他机制，留给后续调研。
- 后续变更（不在本次范围）：外部控制接口（命名管道方案已调研）、过渡曲线的呼吸灯式缓入缓出、可视化调节控件。
