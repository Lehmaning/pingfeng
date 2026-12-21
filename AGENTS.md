# Pingfeng 项目规范（AGENTS.md）

版本：v0.2（2026-12-14，补充置顶重申相关约定）
适用范围：eye-shield/native（Pingfeng 屏幕防窥滤镜引擎）

## 一、不要硬编码规范

### 1.1 核心规则

所有影响运行行为的"策略值"必须放进配置文件（%LOCALAPPDATA%\Pingfeng\config.toml），不得写死在源码里。源码只允许保留三类常量：

- **协议常量**：Windows API 错误码（HRESULT）、系统标志位（WDA_EXCLUDEFROMCAPTURE 等）、着色器入口名与目标版本（cs_5_0）。这些是操作系统或 GPU 驱动的固定协议，改动没有意义。
- **结构常量**：数据结构字段边界、位宽计算、窗口类名等与实现绑定的标识。
- **兜底默认值**：配置文件缺失时写入的默认值，且必须与配置模板一致。

### 1.2 必须可配置的策略值（当前硬编码清单）

以下值目前写死在源码里，属于待迁移项：

| 硬编码值 | 位置 | 应迁移到 |
|---|---|---|
| 热键候选键码 | main.rs:169-171 TOGGLE/DIM/EXIT_KEYS | config.toml [hotkeys] |
| 服务名 PingfengSvc | service.rs:29 | config.toml 或编译期注入 |
| 帧间隔 16ms | main.rs:293 | config.toml [performance] frame_interval_ms |
| 配置检查间隔 100ms | main.rs:253 | config.toml [performance] |
| 服务轮询间隔 5s | service.rs:98 | config.toml [service] poll_interval_secs |
| 日志轮转阈值 2MB | logf.rs:25 | config.toml [log] max_size_mb |

可以保留硬编码的：进程名 pingfeng_native.exe（跟随二进制名）、配置目录名 Pingfeng（结构常量）、窗口类名 PingfengOverlayClass（结构常量）、FPS 日志间隔 30 帧（调试常量）。

置顶重申的三个策略值已经从源码迁移到 config.toml：src/config.rs:82 定义 coalesce_ms 与 fallback_interval_ms，src/main.rs:275-298 从 cfg.zorder 读取，不再写死；实现说明见 docs/置顶重申验证记录-v0.1.md。

### 1.3 调暗实现（unified-dim-shader 变更后的现状）

引擎是通用着色器运行器：每帧固定执行抓屏、绑定当前着色器与 cbuffer、Dispatch、呈现，调暗不再是引擎里的专用分支，由 [shader].name 选中的着色器承担。默认着色器 dim 是开源着色器 shaders/dim.hlsl，只做亮度缩放（输出 float4(saturate(img.rgb * g_alpha), 1.0)），不含防窥算法。

- brightness.level 是连续值（0.05–1.0，越界 clamp），直接生效，不再吸附到档位；写死的 dim_levels 数组与吸附逻辑已删除。
- 热键 Ctrl+Alt+B 按 config.toml [brightness] levels 数组（默认 [1.0, 0.66, 0.33]）循环切换目标档位。
- 渐变在 CPU 侧完成：主循环按真实经过时间在 transition_ms 内把当前亮度从起始值线性推进到目标值（src/main.rs:241-251），transition_ms=0 时下一帧即达目标；着色器只接收每帧的亮度系数 g_alpha。
- 着色器加载失败时回退黑层调暗（分层透明度加纯黑层，禁止抓屏）并记录警告，不阻塞启动；调暗仍生效，保护滤镜不可用。

### 1.4 路径规范

- 绝不写死含用户名的绝对路径（如 C:\Users\<name>\...）。
- exe 路径用 std::env::current_exe()（service.rs:35-41 已这样做，保持）。
- 配置/日志目录用 LOCALAPPDATA 环境变量（config.rs:76、logf.rs:13 已这样做，保持）。

## 二、隐私与仓库安全

### 2.1 不得进入仓库的内容

- 用户名、绝对路径、个人目录结构。
- API 密钥、令牌、密码。
- 屏幕录制、截图（.gitignore 已用 *.png 挡住）。
- 算法着色器 protect.hlsl（涉及专利，经 GitHub Release 分发，.gitignore 已挡住）。
- 配置文件与日志（存放在 %LOCALAPPDATA%\Pingfeng\，本就在仓库外）。

### 2.2 .gitignore 现状（已验证）

- /target、*.png、*.bak、*.bak2、*.log：构建产物、截图、备份、日志。
- shaders/protect.hlsl、shaders/precompiled/：专利算法着色器，经 Release 分发。
- git status 当前干净，无未跟踪的隐私文件。

### 2.3 提交前检查

每次 commit 前跑一遍：

1. `git status --porcelain` 确认无意外未跟踪文件。
2. `git ls-files` 确认没有 protect.hlsl、截图、配置文件。
3. grep 一遍源码确认没有用户名或绝对路径：`grep -rn "C:\\\\Users|/Users/|AppData" src/`。


### 2.4 开源边界（合规架构，v0.2 设计定稿）

- **引擎源码**（Rust，含调度与资源管理）：MIT 开源，进公开仓库。
- **算法资产**（protect.hlsl 及其 DXBC）：不进公开仓库，经 GitHub Release 单独分发，不公开源码。
- **通用滤镜**（blur.hlsl、dim.hlsl）：MIT 开源，进公开仓库。dim.hlsl 是默认调暗着色器，随 unified-dim-shader 变更新增。
- 合规依据：US 12,792,787 B2（密歇根大学）权利要求覆盖 protect 算法本体，35 USC 271(a) 下公开分发即侵权；引擎代码不被专利覆盖。
- 设计文档：docs/eye-shield-通用引擎架构设计-v0.2.md:18 定稿。
- 当前状态：git ls-files shaders/ 只跟踪 blur.hlsl；protect.hlsl 被 .gitignore 挡住，磁盘存在但不在仓库。
- 不要重新讨论"要不要把核心算法闭源"——这个问题已经解决，开源边界就是上面这四条。
## 三、配置热重载约定

- 配置文件改动后程序每秒检测一次修改时间并自动应用（main.rs:220-249）。
- 解析失败时回退默认值并打 warning 日志，不回滚到上一次有效配置（config.rs:130）。
- 棋盘格依赖模糊目标图：checkerboard.enabled=true 而 blur.enabled=false 时会自动补开 blur（config.rs:141）。
- 网点与棋盘格互斥，同时开启时棋盘格优先（protect.hlsl 分支顺序）。
- [zorder] 段改动同样按秒级热重载生效；enabled 为 true 时主循环按 coalesce_ms 合并层级变化事件，并按 fallback_interval_ms 兜底重申置顶（src/main.rs:274-299）。

## 四、版本管理

- 所有文档（docs/ 目录）必须有明确版本号（v0.1、v0.2 ...）和日期。
- 代码版本号在 Cargo.toml 里维护，当前 0.6.2。
- 每次功能性改动都要更新对应文档版本。