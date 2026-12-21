# Spec Delta

## Purpose

Pingfeng 的调暗能力通过一个由配置指定的通用着色器实现，引擎与着色器本身分离；静态配置文件通过 `[shader].name` 指定默认运行的着色器，默认值为 `dim`。本能力描述调暗效果的行为约定，不限定内部实现细节。

## ADDED Requirements

### Requirement: 引擎按配置指定的着色器运行

系统 SHALL 通过 `[shader].name` 指定每帧运行的计算着色器，引擎不再内嵌效果分支；新增或替换效果不修改引擎代码。

#### Scenario: name 指定调暗着色器
- **WHEN** 配置文件设置 `[shader] name = "dim"`
- **THEN** 引擎加载并运行 `shaders/dim.hlsl`，画面为抓屏结果经该着色器按亮度缩放后的图像

#### Scenario: name 指定保护着色器
- **WHEN** 配置文件设置 `[shader] name = "protect"`
- **THEN** 引擎加载并运行 `shaders/protect.hlsl`，画面出现模糊、棋盘格或网点效果，并受亮度系数缩放

#### Scenario: name 未配置时默认 dim
- **WHEN** 配置文件没有 `[shader]` 段
- **THEN** 引擎按 `"dim"` 加载调暗着色器，与旧行为一致，旧配置无需修改

#### Scenario: name 写了未知值
- **WHEN** 配置文件设置 `[shader] name = "foo"`
- **THEN** 引擎不尝试加载 `foo.hlsl`，回退到 `"dim"` 并记录警告日志

#### Scenario: name 热重载
- **WHEN** 程序运行期间把 `[shader].name` 从 `"dim"` 改为 `"protect"` 并保存配置文件
- **THEN** 程序在热重载后重新加载对应着色器，下一帧开始画面出现保护滤镜效果

### Requirement: 调暗着色器不含受保护算法

调暗着色器 SHALL 作为通用滤镜源文件存放在公开仓库中，其内容 SHALL 只做亮度缩放，不得包含棋盘格互补色或黑白抖动网点的算法公式。

#### Scenario: 公开仓库包含调暗着色器
- **WHEN** 维护者检查公开仓库的文件列表
- **THEN** `shaders/dim.hlsl` 在 `git ls-files` 结果中，且文件中没有棋盘格和网点算法

#### Scenario: 调暗着色器只缩放亮度
- **WHEN** 调暗着色器以亮度系数 0.5 处理输入像素 `float4(1.0, 1.0, 1.0, 1.0)`
- **THEN** 输出像素为 `float4(0.5, 0.5, 0.5, 1.0)`

### Requirement: 连续亮度值

配置项 `brightness.level` SHALL 作为 0.05 到 1.0 的连续亮度系数直接生效，系统 SHALL NOT 把该值吸附到固定档位；超出范围的值 SHALL 被限制到 0.05 到 1.0，非有限数值 SHALL 回退默认值并记录警告。

#### Scenario: 连续值直接生效
- **WHEN** 配置文件设置 `brightness.level = 0.5`
- **THEN** 程序以 0.5 的亮度系数输出画面，日志记录的亮度为 50%

#### Scenario: 非有限数值回退默认
- **WHEN** 配置文件把 `brightness.level` 或 `levels` 中的某个档位写成 `nan` 或 `inf`
- **THEN** 程序对该值使用默认档位，继续运行并记录警告日志

#### Scenario: 亮度禁用时不变暗
- **WHEN** 运行中配置热重载后 `brightness.enabled = false`
- **THEN** 亮度立即恢复 1.0，画面不再因亮度设置变暗，热键不切换档位

### Requirement: 可配置亮度档位

亮度档位 SHALL 由配置文件 `[brightness] levels` 数组决定，热键 `Ctrl+Alt+B` SHALL 按数组顺序在这些档位之间循环，档位数量 SHALL 不限于固定个数；数组为空或缺失时 SHALL 使用默认值 `[1.0, 0.66, 0.33]`。

#### Scenario: 自定义档位循环
- **WHEN** 当前目标亮度为 1.0，配置文件设置 `levels = [1.0, 0.5, 0.25]`，用户连续按下热键 `Ctrl+Alt+B`
- **THEN** 目标亮度依次变为 0.5、0.25、1.0，再重复循环

#### Scenario: 档位值超出范围
- **WHEN** 配置文件中的 `levels` 含有小于 0.05 或大于 1.0 的值
- **THEN** 程序把每个档位值限制到 0.05 到 1.0 之间后再使用

### Requirement: 档位切换渐变过渡

按下热键切换亮度档位时，实际亮度 SHALL 按线性插值在配置的过渡时长内从切换时的亮度变化到目标档位，而不是瞬间跳变；过渡时长由 `[brightness] transition_ms` 配置，取值为 0 时立即切换；过渡进行中再次切换时，SHALL 从当前实际亮度开始向新目标过渡。

#### Scenario: 渐变过渡
- **WHEN** 当前亮度为 1.0，`transition_ms = 200`，用户按下热键把目标档位切到 0.33
- **THEN** 切换后的中间帧亮度介于 0.33 和 1.0 之间，并在 200 毫秒加一个帧间隔的时间内到达 0.33

#### Scenario: 关闭渐变
- **WHEN** `transition_ms = 0` 时用户切换档位
- **THEN** 下一帧亮度直接等于目标档位

#### Scenario: 过渡中再次切换
- **WHEN** 亮度正在从 1.0 向 0.66 过渡且尚未到达时，用户再次按下热键把目标切到 0.33
- **THEN** 亮度从按下时的实际亮度继续向 0.33 过渡，不跳回 1.0 重新开始

### Requirement: 配置兼容与热重载

缺少 `levels`、`transition_ms` 或 `[shader]` 段的旧配置文件 SHALL 使用默认值继续工作；修改配置文件后，`brightness.level` 与 `brightness.enabled` 的变化 SHALL 在热重载后立即生效（不经渐变过渡），`levels` 与 `transition_ms` 的变化 SHALL 只影响后续的热键循环与过渡，不改变当前亮度。

#### Scenario: 旧配置继续工作
- **WHEN** 配置文件只有 `[brightness] enabled = true` 和 `level = 0.66`
- **THEN** 程序不报错，热键档位使用默认值 `[1.0, 0.66, 0.33]`，过渡时长使用默认值

#### Scenario: 修改 level 立即生效
- **WHEN** 程序运行期间把 `brightness.level` 从 0.66 改为 0.4 并保存配置文件
- **THEN** 热重载后亮度立即变为 0.4，不经过渡

#### Scenario: 修改档位不改变当前亮度
- **WHEN** 程序运行期间只把 `levels` 改为 `[1.0, 0.4]` 并保存配置文件
- **THEN** 当前亮度保持不变，此后按下热键按新数组循环

### Requirement: 默认配置模板

程序首次生成 `config.toml` 时，SHALL 在 `[brightness]` 段写入 `levels` 和 `transition_ms` 的默认值，并在 `[shader]` 段写入 `name = "dim"`。

#### Scenario: 首次生成的配置包含新字段
- **WHEN** 配置文件不存在，程序首次启动并写入默认配置
- **THEN** 生成的 `config.toml` 的 `[brightness]` 段包含 `levels = [1.0, 0.66, 0.33]` 和 `transition_ms = 200`，`[shader]` 段包含 `name = "dim"`

### Requirement: 着色器加载失败回退

引擎按 `name` 加载对应着色器，加载失败时 SHALL 记录警告并回退到窗口分层透明度加纯黑层的调暗方式，不阻塞启动；调暗仍然生效，保护滤镜不可用。

#### Scenario: 保护着色器缺失
- **WHEN** 程序目录下不存在 `protect.hlsl` 和 `protect.dxbc`，且 `[shader].name = "protect"`
- **THEN** 程序以黑层方式调暗（无保护滤镜），并记录警告日志

#### Scenario: 调暗不依赖保护着色器
- **WHEN** 程序目录下不存在 `protect.hlsl` 和 `protect.dxbc`，且 `[shader].name = "dim"`
- **THEN** 程序正常加载调暗着色器并输出按亮度缩放的画面

### Requirement: 抓屏排除不可用时回退黑层

`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` 设置失败时，程序 SHALL 禁止进入抓屏路径，回退到窗口分层透明度加纯黑层的调暗方式并记录警告日志。

#### Scenario: 亲和性设置失败
- **WHEN** 程序在不支持把窗口从抓屏中排除的系统上运行
- **THEN** 日志记录亲亲性设置失败，程序以黑层方式调暗而不抓屏

### Requirement: 无效果时跳过抓屏

当前亮度为 1.0 且着色器不需要抓屏时，程序 SHALL 跳过抓屏、着色器调度与呈现，覆盖层保持完全透明；进入调暗或保护模式时恢复窗口不透明。

#### Scenario: 亮度 1.0 不抓屏
- **WHEN** `[shader].name = "dim"` 且当前亮度为 1.0
- **THEN** 日志显示不执行抓屏与着色器调度，覆盖层透明

#### Scenario: 切换档位后恢复不透明
- **WHEN** 从亮度 1.0 切换到 0.33
- **THEN** 窗口恢复不透明并开始抓屏与着色器调度

### Requirement: 回授验证

用固定测试画面连续检查多个 `src/out` 帧，确认输出 SHALL 在持续运行后不随时间变暗。

#### Scenario: 连续帧无衰减
- **WHEN** 程序以固定测试画面运行并连续导出 5 帧 `src/out`
- **THEN** 各帧亮度一致，没有逐帧衰减到全黑的现象

### Requirement: 开源边界

`blur.hlsl` 与 `dim.hlsl` SHALL 进入公开仓库，`protect.hlsl` 及其 DXBC 编译产物 SHALL 不进入公开仓库，经 GitHub Release 单独分发。

#### Scenario: 仓库只含通用着色器
- **WHEN** 维护者检查公开仓库的文件列表
- **THEN** `git ls-files shaders/` 列出 `blur.hlsl` 与 `dim.hlsl`，不列出 `protect.hlsl`

#### Scenario: 提交前检查
- **WHEN** 维护者每次 commit 前运行检查
- **THEN** `git status --porcelain` 无意外未跟踪文件，源码 grep 无绝对路径与个人目录名