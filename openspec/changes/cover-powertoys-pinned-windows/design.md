# Design: 让屏风覆盖层盖过 PowerToys 置顶窗口

版本：v0.3（2026-12-14 补充 windows crate 0.62.2 API 精确签名、代码改动点与 Cargo feature 结论；v0.2 修订为混合策略；v0.1 是纯周期重申 500 毫秒）

## Context

屏风覆盖层（src/overlay.rs）在创建时用 WS_EX_TOPMOST 样式声明置顶，主循环（src/main.rs 第 200-294 行）只处理热键、配置热重载、抓屏、保护计算与呈现，运行期间没有任何重新声明置顶的代码。Windows 的 topmost 层级内，窗口按最后一次 SetWindowPos(HWND_TOPMOST) 的先后排序；PowerToys Always On Top 每次钉窗口都会调用 SetWindowPos 把目标窗口置为 topmost，于是该窗口排到屏风覆盖层之上，防窥效果盖不住它。

v0.1 设计选择纯周期重申。用户在规划阶段提出“只在有东西置顶时才重申、不要一直周期轮询”，据此调研了两个采用事件驱动方案的开源项目（vibespan 与 tabdock），据它们的实际实现把方案修订为混合策略。

调研证据：

- vibespan 项目 src/TopmostWatcher.cs 用 SetWinEventHook 注册 EVENT_SYSTEM_FOREGROUND，收到事件后等 80 毫秒合并再修复 z-order；它把原来的 500 毫秒轮询降级成 3 秒 DispatcherTimer 后备，源码注释写明两条钩子覆盖不到的情况：全屏应用自己改变窗口矩形，以及其他置顶窗口自己重申但没有切换前台。
- tabdock 项目 Services/WinEventMonitor.cs 用 SetWinEventHook 注册 EVENT_OBJECT_REORDER，其代码注释记录了一个关键细节：顶层窗口 z-order 变化时，事件报告过来的 hwnd 是桌面的 client 对象（hwnd 等于 GetDesktopWindow() 且 idObject 等于 OBJID_CLIENT），不是被重排的那个窗口；它把这个桌面级 reorder 钩子称作“最早的可靠 z-order 信号”。
- PowerToys 自家 MouseHighlighter（src/modules/MouseUtils/MouseHighlighter/MouseHighlighter.cpp）每帧确认置顶，注释写明 "Get back on top in case other Window is now the topmost."。omencore 提交 04613be 记录了单次 SetWindowPos(HWND_TOPMOST) 不够、需要重申的教训。

## Goals / Non-Goals

**Goals:**
- 覆盖层在运行期间保持位于所有 topmost 窗口之上，包括 PowerToys 钉住的窗口。
- 有其他程序重排 topmost 层级时尽快恢复置顶（目标在 100 毫秒量级）。
- 重申动作不改变覆盖层的位置、尺寸、透明度，不抢键盘焦点。
- 重申的事件合并窗口与备用间隔可配置，配置文件缺失时有默认值，改配置后热重载生效。
- 执行与失败情况写入日志，可现场排查。
- 事件钩子安装失败时自动退化为仅备用定时器模式，重申功能保持完整。

**Non-Goals:**
- 不解决覆盖层尺寸不随分辨率变化的问题（那是另一个已立项排查的任务）。
- 不拦截或修改 PowerToys 的行为，不枚举或识别哪些窗口是 PowerToys 钉住的。
- 不改变抓屏、模糊、棋盘格、网点、亮度等防窥算法。
- 不处理多显示器拓扑变化时的重建（与分辨率适配问题同属后续任务）。
- 不做窗口排除名单（例如让密码管理器弹窗留在屏风之上）。

## Decisions

### 决策 1：用 EVENT_OBJECT_REORDER 事件钩子加备用定时器的混合方案，替代纯周期重申

**选择**：安装 SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, null, callback, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)。回调只把事件发生的时间戳写入进程内的原子变量，不在这里做任何窗口操作；真正的置顶重申统一在主循环里执行。同时保留一个默认 1000 毫秒的备用定时器。

**理由**：

- EVENT_OBJECT_REORDER 能覆盖“别的窗口改变顶层 z-order”这一信号。PowerToys 的 Always On Top 调用 SetWindowPos(HWND_TOPMOST) 钉窗口，这会改变顶层 z-order，事件随之触发。
- 不能用 EVENT_SYSTEM_FOREGROUND 作为唯一信号。钉一个本来就在前台的窗口不会切换前台，前台事件不触发。vibespan 的源码注释明确写了两条它覆盖不到的情况：全屏应用自己改变窗口矩形（无边框切换为独占全屏、修改分辨率），以及其他置顶窗口自己重申但没有切换前台。这两条正好命中屏风的实际场景。
- 事件来源有关键限制：顶层窗口 z-order 变化报告过来的 hwnd 是桌面的 client 对象，不是被重排的那个窗口。因此回调不必也无法从事件参数判断是哪个窗口造成的重排。重申本身幂等且开销在微秒级（SetWindowPos 带 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE），所以直接重申比枚举顶层窗口判定谁排在前面更简单可靠。
- WINEVENT_SKIPOWNPROCESS 会跳过本进程自己造成的事件。覆盖层重申引发的层级变化不会再次触发回调，不会形成来回触发。
- Rust 侧的回调是普通 extern "system" fn 的地址，不存在 C# 里委托被垃圾回收导致进程以 CallbackOnCollectedDelegate 崩溃的问题（vibespan 专门用字段保存委托就是为了避开这个坑）。回调仍然只做一次原子写入，所有实际工作放主循环，保证重入安全。
- 备用定时器必须保留。vibespan 的注释记录了 Windows 11 24H2 一个未修复的回归：打开 WinUI 3 应用会把别的进程的置顶窗口挤出 z-order，只有再重申一次才能恢复；全屏应用切换到独占全屏时也不会产生顶层重排事件。这两种情况钩子不触发，只有兜底能覆盖。
- SetWinEventHook 带 WINEVENT_OUTOFCONTEXT 时，回调由安装线程的消息泵触发。屏风覆盖层的主循环本来就每帧泵消息，天然满足这个前提，不需要新线程。

**替代方案与否决理由**：

- 纯周期重申（v0.1 方案，默认 500 毫秒）：否决。空闲时无人钉窗口也在空转，最坏延迟 500 毫秒。用户明确要求惰性方案。
- 只挂 EVENT_SYSTEM_FOREGROUND：否决。钉已在前台的窗口不触发，恰好漏掉最常见的入口动作。
- 全局线程钩子 SetWindowsHookEx：否决。需要往所有进程注入 DLL，复杂度和崩溃风险都高，不属于本次范围。
- 用 EVENT_OBJECT_LOCATIONCHANGE 等其他对象事件：否决。噪声比 EVENT_OBJECT_REORDER 更大（tabdock 需要对它做立即的成员过滤和合并），语义也不直接对应 z-order 变化。

### 决策 2：事件合并窗口与备用间隔都进配置文件

**选择**：config.toml 增加 [zorder] 段，三个字段：enabled（默认 true）、coalesce_ms（默认 100）、fallback_interval_ms（默认 1000）。主循环的重申条件取二者之一：事件时间戳比上次重申新，且距该事件至少 coalesce_ms；或者距上次重申超过 fallback_interval_ms。

**理由**：

- 事件到达是成串的，一次窗口激活往往伴随多次顶层重排。合并成一次 SetWindowPos 可以避免连续调用，100 毫秒的合并窗口低于人眼可感知的程度。
- 备用间隔取 1000 毫秒是隐私覆盖与空转开销之间的折中：钩子正常工作时恢复延迟约 100 毫秒，只有钩子漏掉的情况才退化到最多 1 秒。vibespan 取 3 秒，因为它守护的是普通桌面挂件，不是全屏防窥层。
- 项目已有配置热重载机制（main.rs 第 222-251 行按文件修改时间检查），新字段直接复用这条路径，符合项目 AGENTS.md"策略值必须可配置"的规范。

### 决策 3：重申调用带 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE

**选择**：重申调用带这三个标志。

**理由**：

- 覆盖层是 WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE 的点击穿透窗口（overlay.rs 第 74 行），SWP_NOACTIVATE 保证重申不会把焦点从用户正在用的窗口抢过来。
- SWP_NOMOVE | SWP_NOSIZE 保证位置和尺寸不动，避免与后续的分辨率适配逻辑冲突。

### 决策 4：关闭状态停止重申，进程退出时卸载钩子

**选择**：enabled 为 false 时跳过重申与事件响应；覆盖层销毁或进程退出时调用 UnhookWinEvent。

**理由**：覆盖层隐藏时没有视觉义务。SetWinEventHook 的句柄是进程级资源，必须显式卸载，否则钩子会残留到进程退出，属于资源泄漏。

## Risks / Trade-offs

- [风险] 无差别重申会把屏风压在任何其他 topmost 窗口之上，包括用户可能希望露出来的窗口（例如密码管理器输入框、某些视频通话悬浮窗）。→ 缓解：这是屏风作为全屏防窥层的既定语义，用户主动开启防窥即接受全屏覆盖；间隔可调，未来可以增加排除名单，本次不做。
- [风险] 钩子漏掉时最坏 1 秒内 PowerToys 钉住的窗口盖过覆盖层。→ 缓解：正常工作路径下恢复延迟约 100 毫秒；兜底间隔可调小；Windows 11 24H2 的回归与全屏独占切换属于已知会漏的场景，用兜底覆盖。
- [风险] SetWinEventHook 安装失败（返回空句柄）。→ 缓解：记录 warning 日志并退化为仅备用定时器模式，重申功能仍然完整，只是延迟退化到最坏 1 秒。
- [风险] 桌面级的 EVENT_OBJECT_REORDER 无法从事件参数判断来源窗口，任何不相关的顶层重排（切换窗口、alt-tab）都会触发一次合并后的重申。→ 缓解：重申幂等，重复调用无副作用；合并窗口把连续事件压成一次调用，开销仍是微秒级。
- [权衡] 相比纯 500 毫秒轮询，钩子方案多了一个进程级钩子句柄和一段跨进程事件代码，复杂度更高；换来的是正常场景下延迟从 500 毫秒降到约 100 毫秒，以及空闲时不依赖高频轮询。

## Migration Plan

- config.toml 新增 [zorder] 段属于可选字段：旧配置文件没有这段时走默认值，不需要迁移脚本。若此前已经按 v0.1 方案写入过 [zorder].interval_ms，读取端不再识别该字段，走默认值即可。
- 部署时直接替换 exe 并重启服务即可；服务（service.rs）拉起覆盖层的方式不变。
- 回滚：把 [zorder].enabled 设为 false 即恢复旧行为（只创建时置顶一次），无需回退二进制。

## Open Questions

- 钩子在某些显卡驱动或远程桌面环境下是否有已知失效案例？本次按“安装失败即退化兜底”处理，现场验证时留意。
- 未来是否需要“排除名单”（用户指定某些窗口不被覆盖层盖住）？本次不做，留作后续需求。

## 实现要点（2026-12-14 调研补充，基于 windows crate 0.62.2 本地源码）

以下结论来自本机 C:\Users\jaggar\AppData\Local\scoop\persist\rustup\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\windows-0.62.2\src\Windows\Win32\UI，与网络文档交叉核对，apply 阶段按此实现。

### API 精确位置与签名

- SetWinEventHook 与 UnhookWinEvent 在 windows::Win32::UI::Accessibility 模块，不在 WindowsAndMessaging。Cargo.toml 当前 windows features 列表没有 Win32_UI_Accessibility，apply 时必须追加这个 feature。
- SetWinEventHook 的 0.62.2 签名：pub unsafe fn SetWinEventHook(eventmin: u32, eventmax: u32, hmodwineventproc: Option<HMODULE>, pfnwineventproc: WINEVENTPROC, idprocess: u32, idthread: u32, dwflags: u32) -> HWINEVENTHOOK。第三个参数用 None。
- UnhookWinEvent 的 0.62.2 签名：pub unsafe fn UnhookWinEvent(hwineventhook: HWINEVENTHOOK) -> BOOL。返回 BOOL，调用方可以忽略结果。
- WINEVENTPROC 在 Accessibility 模块：pub type WINEVENTPROC = Option<unsafe extern "system" fn(hwineventhook: HWINEVENTHOOK, event: u32, hwnd: HWND, idobject: i32, idchild: i32, ideventthread: u32, dwmseventtime: u32)>。
- HWINEVENTHOOK 在 Accessibility 模块，有 is_invalid(&self) -> bool 方法，返回 true 表示句柄为 0 或 -1，可用于判断安装失败。
- 常量EVENT_OBJECT_REORDER: u32 = 32772，WINEVENT_OUTOFCONTEXT: u32 = 0，WINEVENT_SKIPOWNPROCESS: u32 = 2，都在 windows::Win32::UI::WindowsAndMessaging 模块，该 feature 已开启。
- SetWindowPos 的 0.62.2 签名：pub unsafe fn SetWindowPos(hwnd: HWND, hwndinsertafter: Option<HWND>, x: i32, y: i32, cx: i32, cy: i32, uflags: SET_WINDOW_POS_FLAGS) -> windows_core::Result<()>。hwndinsertafter 传 Some(HWND_TOPMOST)，x/y/cx/cy 都传 0，uflags 传 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE。
- HWND_TOPMOST 是 Foundation::HWND(-1i32 as _)，SWP_NOMOVE 是 SET_WINDOW_POS_FLAGS(2)，SWP_NOSIZE 是 SET_WINDOW_POS_FLAGS(1)，SWP_NOACTIVATE 是 SET_WINDOW_POS_FLAGS(16)，都在 windows::Win32::UI::WindowsAndMessaging 模块。

### 代码改动点清单

- src/config.rs：第 11-17 行 AppConfig 结构体在第 16 行 pub pixel 后追加 pub zorder: ZorderCfg；第 19-29 行 Default 实现追加 zorder: ZorderCfg::default()；第 67-70 行 PixelCfg 定义之后增加 ZorderCfg 结构体与 Default 实现，字段 enabled: bool = true、coalesce_ms: u32 = 100、fallback_interval_ms: u32 = 1000；第 83-112 行 default_toml() 在 [pixel] 段之后追加 [zorder] 段模板；第 135-138 行 clamp 段之后追加两个毫秒字段的 clamp（建议 0..=60000）。
- src/overlay.rs：第 17-24 行 Overlay 结构体追加 win_event_hook: Option<HWINEVENTHOOK>；第 48-138 行 new() 内 CreateWindowExW 之后调用 SetWinEventHook 并把句柄存入字段；新增 extern "system" fn reorder_callback 只把 Instant 毫秒时间戳写入 static AtomicU64；新增 pub fn reassert_topmost(&self) -> Result<()> 调用 SetWindowPos；新增 pub fn destroy(&mut self) 调用 UnhookWinEvent 并把字段置 None；第 177-189 行 pump() 不变，事件回调由该消息泵派发。
- src/main.rs：第 188 行附近增加 zorder 状态（上次重申时间、上次事件时间戳、钩子是否可用）；第 200 行 pump() 之后插入重申判定：enabled 为真时，事件时间戳新于上次处理且距事件超过 coalesce_ms，或距上次重申超过 fallback_interval_ms，任一满足就调用 overlay.reassert_topmost()；第 222-251 行热重载分支同步更新 zorder 三个配置值并写日志；第 335-337 行退出前调用 overlay.destroy() 卸载钩子。
- src/logf.rs：不需要修改函数签名，复用 crate::logln! 宏。
- Cargo.toml：windows features 列表追加 "Win32_UI_Accessibility"。

### 关键实现约束

- 回调用 WINEVENT_OUTOFCONTEXT，由安装线程的消息泵派发，因此钩子必须在主线程安装，主线程的 Overlay::pump() 每帧泵消息。回调不能执行 SetWindowPos，只写 AtomicU64 时间戳，避免重入与锁竞争。
- WINEVENT_SKIPOWNPROCESS 让覆盖层自己重申引发的层级变化不触发回调，避免自激循环。
- 顶层 z-order 变化事件报告过来的 hwnd 是桌面 client 对象，不能从事件参数判断来源窗口，重申直接对覆盖层自身调用即可。
- config.rs 的 #[serde(default)] 已经在 AppConfig 与各子 struct 上使用，新增 ZorderCfg 必须同样标注 #[serde(default)]，旧配置缺 [zorder] 段时才能回退默认值。
- 钩子安装失败时用 is_invalid() 判断，返回 Option<HWINEVENTHOOK> 为 None，主循环退化为仅备用定时器，写 warning 日志，进程不退出。
