# Proposal: 让屏风覆盖层盖过 PowerToys 置顶窗口

## Why

屏风覆盖层只在创建窗口时通过 WS_EX_TOPMOST 样式声明一次置顶，程序启动后不再重新声明。PowerToys 的 Always On Top 会把目标窗口设置成 topmost，Windows 于是把这个新置顶的窗口排在屏风覆盖层之上，导致该窗口的内容没有被防窥覆盖。用户希望被 PowerToys 置顶的窗口同样被屏风遮住。

## What Changes

- 在覆盖层运行期间监听顶层窗口层级变化事件（EVENT_OBJECT_REORDER），事件发生后重新声明 HWND_TOPMOST 置顶状态，使屏风保持在所有 topmost 窗口之上。
- 重新置顶时带上 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE 标志，避免改变窗口的位置和尺寸，也避免夺取键盘焦点。
- 把事件合并窗口与备用定时器间隔做成配置项，放进 %LOCALAPPDATA%\Pingfeng\config.toml，并为旧配置提供默认值；事件钩子安装失败时退化为仅备用定时器模式。
- 在日志里记录置顶重申的执行情况、事件钩子的安装结果和失败原因，便于现场核对。
- 抓屏、模糊、棋盘格、网点、亮度这些现有防窥算法保持不变。

## Capabilities

### New Capabilities

- `overlay-z-order`: 覆盖层在窗口层级中的置顶行为，覆盖启动时的置顶建立，以及运行期间对抗其他 topmost 窗口的置顶重申。

### Modified Capabilities

- （无）目前 openspec/specs 为空，没有需要修改的能力。

## Impact

- 代码：src/overlay.rs 增加重新置顶方法，src/main.rs 在主循环中调用，src/config.rs 新增置顶重申间隔配置项。
- 依赖：继续使用已有的 windows crate，SetWindowPos 已在现有依赖范围内，不需要引入新依赖。
- 配置：config.toml 新增置顶重申间隔字段，需要兼容旧配置，字段缺失时使用默认值。
- 风险：无差别重新置顶会把屏风压在其他 topmost 窗口之上，包括用户可能希望保持在屏风之上的窗口，例如密码管理器弹窗。design.md 需要评估这一点并给出取舍。
