# Proposal

## Why

当前调暗存在两套机制：`flags == 0` 时程序不抓屏，改用窗口分层透明度加纯黑帧形成半透明黑层（`src/main.rs:301-316` 调用 `set_alpha` 和 `present_black`）；`flags != 0` 时由 `protect.hlsl` 在着色器里按 `outp * g_alpha + g_gamma` 输出。亮度档位写死为 `[1.0, 0.66, 0.33]`（`src/main.rs:157`），配置里的 `brightness.level` 会被吸附到这三个值，热键 `Ctrl+Alt+B` 只能在这三个固定值之间循环，切换时亮度瞬间跳变，没有渐变过渡。

## What Changes

- 新增一个独立的调暗着色器 `shaders/dim.hlsl`：它只对像素做亮度缩放，不包含 `protect.hlsl` 中的棋盘格互补色和黑白抖动网点算法，因此属于通用滤镜，按开源边界进入公开仓库。
- 把只调暗模式（`flags == 0`）从窗口分层透明度路径迁移到着色器路径：抓屏、调用调暗着色器、写入输出纹理、再呈现到覆盖层窗口，与其它效果共用同一套纹理和呈现流程；`set_alpha` 与 `present_black` 不再用于调暗。
- 亮度值改为连续值（0.05 到 1.0）：配置 `brightness.level` 直接生效，不再吸附到固定档位。
- 亮度档位改为可配置的数组（`config.toml` 中 `[brightness] levels`），热键 `Ctrl+Alt+B` 在数组中的档位之间循环，档位数量和取值由配置决定。
- 档位切换支持渐变过渡：切换后亮度在可配置的过渡时长内从当前值平滑变化到目标值，不再瞬间跳变；过渡时长放进 `config.toml`。
- 已有 `config.toml` 缺少新增字段时按默认值处理，旧配置里的 `brightness.level` 继续生效。

## Capabilities

### New Capabilities

- `dim-brightness`: 描述调暗效果的实现方式与亮度控制行为，包括调暗着色器路径、连续亮度、可配置档位数组和档位切换的渐变过渡。

### Modified Capabilities

（无。本仓库还没有已归档的主规格。）

## Impact

- 新增文件：`shaders/dim.hlsl`（开源通用着色器，进入公开仓库）。
- 修改文件：`src/main.rs`（调暗路径、档位循环、渐变状态）、`src/config.rs`（`[brightness]` 新增 `levels` 与过渡时长字段及默认值）、`src/compute.rs`（调暗着色器加载与运行、亮度参数）、`src/overlay.rs`（调暗不再调用分层透明度接口）、`README.md` 与 `native/AGENTS.md`（配置字段、热键说明与开源边界同步更新）。
- 发布打包无需改动：`dim.hlsl` 通过 `include_str!` 内嵌进可执行文件，`scripts/release-pack.ps1` 和 `.github/workflows/release.yml` 不包含通用着色器文件，受保护着色器包也不应加入 `dim.hlsl`。
- 行为影响：只调暗模式从"不抓屏"变为"抓屏后经着色器处理"，需要验证覆盖层不会被自己抓进画面造成回授（`src/overlay.rs:119` 已设置 `WDA_EXCLUDEFROMCAPTURE`，但 `src/main.rs:300` 的注释记录了此前抓屏回授的现象）。
- 配置影响：`%LOCALAPPDATA%\Pingfeng\config.toml` 的 `[brightness]` 段新增字段；`brightness.level` 的语义从固定档位吸附改为连续值。
- 依赖：不新增第三方依赖，继续使用系统 `d3dcompiler_47.dll` 运行时编译 HLSL。
