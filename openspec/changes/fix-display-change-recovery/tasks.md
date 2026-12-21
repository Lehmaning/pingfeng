# Tasks: fix-display-change-recovery

## 1. 覆盖层窗口、交换链与消息监听（src/overlay.rs）

- [x] 1.1 `wndproc` 增加 `WM_DISPLAYCHANGE | WM_DEVICECHANGE` 分支：置位静态原子并用 `DefWindowProcW` 继续默认处理；新增 `pub fn take_display_changed() -> bool` 取走并清零标志
- [x] 1.2 `Overlay.back` 从 `ID3D11Texture2D` 改为 `Option<ID3D11Texture2D>`，`present` 在 `back` 为 None 时返回错误并记日志，`present_black` 在 None 时跳过并记日志
- [x] 1.3 抽出 `create_black_texture(device, w, h)`，`Overlay::new` 复用它
- [x] 1.4 新增 `Overlay::resize(&mut self, device, x, y, w, h) -> Result<()>`：先建新纯黑纹理；释放 `back`；调用 `ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, 0)`，失败时用 `GetBuffer(0)` 恢复并返回错误；成功后重取 `back`、更新 `black`/`w`/`h`，再用 `SetWindowPos(HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE)` 调整窗口位置尺寸；记录一条日志

## 2. 着色器运行器纹理重建（src/compute.rs）

- [x] 2.1 新增私有 `Targets` 结构与 `Targets::new(device, w, h) -> Result<Targets>`，承载 5 张纹理、3 个 SRV、1 个 UAV
- [x] 2.2 `Protector::new` 改用 `Targets::new`；字段与公开可见性保持（`src_tex`、`upload_tex`、`tmp_tex`、`targ_tex`、`out_tex` 仍为 pub）
- [x] 2.3 新增 `Protector::resize(&mut self, w: u32, h: u32) -> Result<()>`：同尺寸直接返回；否则 `context.Flush()` 后重建纹理并替换字段与 `w/h`，不重载着色器，记日志

## 3. 主循环主屏复查与重建（src/main.rs）

- [x] 3.1 让主屏 `label`、`x`、`y`、`w`、`h` 与 `cap` 可变
- [x] 3.2 在主循环顶部增加主屏复查：`Overlay::take_display_changed()` 或距上次复查 2 秒到期时调用 `find_primary_output(&factory)`；设备名或矩形任一变化才进入重建，日志记录旧值与新值
- [x] 3.3 重建顺序：`context.Flush()` → `overlay.resize` → `protector.resize` → `cap = capture::ScreenCapture::new(nx, ny, nw, nh)`；全部成功才更新 `label/x/y/w/h` 并记"重建完成"；失败记录失败步骤与原因、保留原状态并设置重试标志，重试前休眠 200 毫秒后继续循环
- [x] 3.4 确认重建不重置 `enabled`、`current_alpha`、`target_alpha`、`from_alpha`、`transition_started`、`active_transition_ms`、`overlay_transparent`、`fallback_active`、`fallback_logged`
- [x] 3.5 提取纯函数 `display_changed(old_label, old_rect, new_label, new_rect) -> bool`（设备名或矩形任一变化返回 true）并加 2 个单元测试：`display_rect_change_detected` 与 `display_unchanged_skips_rebuild`

## 4. 服务监督与停止（src/service.rs）

- [x] 4.1 新增 `fn sleep_interruptible(total: Duration)`：以 100 毫秒为切片检查 `STOP`，替换监督循环尾部的 `std::thread::sleep(SUPERVISE_INTERVAL)`
- [x] 4.2 新增 `unsafe fn process_alive(pid: u32) -> bool`（`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetExitCodeProcess` 判 `STILL_ACTIVE`）
- [x] 4.3 新增 `unsafe fn wait_overlay_gone(timeout: Duration)`：每 50 毫秒枚举一次 `overlay_pids()`，为空或超时返回
- [x] 4.4 `service_main` 增加 `owned_pid: Option<u32>`：每轮先终止所有 `pid != owned_pid` 的同名进程；`owned_pid` 不存活时清空它、等待残留退出（最多 1 秒）、拉起新覆盖层并写入 `owned_pid`；拉起成功记事件 1001，失败按 60 秒限频记 1002
- [x] 4.5 停止路径在终止 Job 并清理残留进程后调用 `wait_overlay_gone(Duration::from_secs(2))`，再置 Stopped 并记事件 1008

## 5. 验证与文档

- [x] 5.1 本机（未连远端）执行 `cargo build --bins`、`cargo test --bins`、`cargo build --release --bins`，退出码均为 0；17 个测试全部通过
- [x] 5.2 `openspec validate fix-display-change-recovery --strict` 通过
- [x] 5.3 本机更新程序并重启服务后验收：停止耗时 0.4 秒且无残留覆盖层进程；重启后事件 1001 记录新进程号 60984；新覆盖层日志主屏为 `\\.\DISPLAY1 (0,0 1920x1080)`
- [x] 5.4 写入验证记录文档 native/docs/显示与重启恢复修复验证记录-v0.1.md，写明版本、日期、改动文件、验证命令与结果
- [x] 5.5 提交前检查：`git status --porcelain` 无意外未跟踪文件；`git ls-files` 无 protect.hlsl / 截图 / 配置；源码中无用户名与绝对路径
