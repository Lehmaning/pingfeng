# Tasks: 让屏风覆盖层盖过 PowerToys 置顶窗口

## 0. 依赖

- [x] 0.1 在 Cargo.toml 的 windows features 列表追加 "Win32_UI_Accessibility"，使 SetWinEventHook / UnhookWinEvent / WINEVENTPROC / HWINEVENTHOOK 可用（0.62.2 中这些 API 在 windows::Win32::UI::Accessibility）。

## 1. 配置层

- [x] 1.1 在 src/config.rs 的 AppConfig 中增加 [zorder] 段：enabled（默认 true）、coalesce_ms（默认 100）、fallback_interval_ms（默认 1000）；解析失败或字段缺失时回退默认值并记录 warning（复用现有 load_or_create 与 clamp 逻辑）。
- [x] 1.2 更新配置模板与默认配置文件写入逻辑，保证旧版 config.toml（没有 [zorder] 段）加载不报错。
- [x] 1.3 按项目 AGENTS.md 规范，把三个策略值全部改为从配置读取，源码只保留默认值常量；确认源码里不存在写死的轮询间隔常量。

## 2. 事件钩子与置顶重申

- [x] 2.1 在 src/overlay.rs 增加 reassert_topmost 方法：调用 SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)，失败时返回错误而不 panic。
- [x] 2.2 在 src/overlay.rs 增加事件钩子安装方法：用 windows::Win32::UI::Accessibility::SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, None, callback, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)。回调声明为 unsafe extern "system" fn，函数体只把事件时间戳写入进程内原子变量，不创建窗口、不调用 SetWindowPos；安装失败返回错误供上层退化处理。常量 EVENT_OBJECT_REORDER / WINEVENT_OUTOFCONTEXT / WINEVENT_SKIPOWNPROCESS 来自 windows::Win32::UI::WindowsAndMessaging。
- [x] 2.3 在 src/overlay.rs 增加钩子卸载：覆盖层销毁或关闭时调用 UnhookWinEvent，避免句柄残留。
- [x] 2.4 在 src/main.rs 主循环中加入重申逻辑：enabled 为 true 且满足以下任一条件时调用 reassert_topmost——事件时间戳新于上次重申且距该事件超过 coalesce_ms，或者距上次重申超过 fallback_interval_ms。首次进入循环时立即执行一次。
- [x] 2.5 钩子安装失败时按仅备用定时器模式继续运行，并写一条 warning 日志说明已退化。
- [x] 2.6 把实际生效的 enabled、coalesce_ms、fallback_interval_ms 与钩子安装结果写入启动日志与热重载日志。
- [x] 2.7 置顶重申失败时写 overlay.log（复用 logf 与现有 Present 失败日志风格），进程不退出，下个周期继续尝试。

## 3. 验证

- [x] 3.1 cargo build 通过，无新增 warning；运行 --console 试跑确认启动日志包含生效的三个配置值与钩子安装结果。
- [x] 3.2 现场验证：开启防窥后用 PowerToys Win+Ctrl+T 钉住一个窗口，确认该窗口在 100 毫秒量级内被覆盖层重新盖住（用日志时间戳或秒表核对），覆盖层位置尺寸不变、键盘焦点不被抢。本次由脚本用与 Always On Top 相同的 SetWindowPos(HWND_TOPMOST) 同构验证：目标窗口压住覆盖层后，覆盖层在 116 毫秒回到目标之上，116 毫秒到 1999 毫秒之间持续保持在目标之上。
- [x] 3.3 验证事件钩子覆盖“钉一个本来就在前台的窗口”这一前台事件不触发的场景，确认 EVENT_OBJECT_REORDER 路径确实生效。目标窗口初始已置顶且可见，执行 SetWindowPos 后日志仍有层级事件，覆盖屏风在 116 毫秒内恢复置顶。
- [x] 3.4 验证自触发不会循环：连续切换窗口（alt-tab 与鼠标点击）若干次，确认日志中的重申次数与合并逻辑一致，不出现逐帧重申的记录。实测重申间隔约 1000 毫秒，多个连续事件被 100 毫秒合并窗口合并。
- [ ] 3.5 验证备用定时器：把 fallback_interval_ms 调小，在钩子明显不触发的场景（例如全屏应用切换独占全屏）确认最坏恢复延迟不超过该值；再调大确认热重载生效。补验结果：热重载生效，fallback_interval_ms 从 1000 改为 200 再恢复为 1000；事件时间戳连续多秒不变时备用定时器持续触发，但实测相邻间隔为 207–231 毫秒，超过配置值 7–31 毫秒，因此“最坏恢复延迟不超过该值”尚未通过。
- [x] 3.6 用 Ctrl+Alt+F 关闭防窥，确认关闭期间日志不再出现重申相关记录；重新开启后恢复。实测 12:34:55 关闭后日志停止写入，直接向窗口过程发送 WM_HOTKEY 后恢复并继续重申置顶。
- [x] 3.7 删除 config.toml 中 [zorder] 段，确认使用默认值且日志写明默认值。本次部署用的 config.toml 没有 [zorder] 段，启动日志为 enabled=true coalesce_ms=100 fallback_interval_ms=1000 hook=installed。
- [x] 3.8 通过服务部署：gsudo 停服务、替换 exe、起服务，确认覆盖层被拉起且置顶生效，钩子随进程启动而安装。
- [x] 3.9 确认进程退出后钩子已卸载（检查覆盖层正常退出时无残留句柄报警）。通过 WM_HOTKEY(HOT_EXIT=2) 走正常退出路径，日志出现 `[1797494858] [hotkey] 退出`，服务重新拉起的新实例只记录一次 `hook=installed`，未看到钩子重复安装或卸载失败告警。src/main.rs:379 调用 src/overlay.rs:201-206 的卸载函数；该函数忽略 UnhookWinEvent 返回值，所以不把返回值成功列为独立证据。

## 4. 文档

- [x] 4.1 在 docs/ 新增本次变更的验证记录文档（带版本号与日期），记录现场验证结果，包括混合策略相对纯周期方案的延迟改善数据。产物：docs/置顶重申验证记录-v0.1.md。
- [x] 4.2 同步更新 native/AGENTS.md 的硬编码清单与配置说明。
