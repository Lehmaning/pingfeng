# Tasks

## 1. 配置与默认模板

- [x] 1.1 在 `src/config.rs` 新增 `ShaderCfg` 结构（`name: String` 默认 `"dim"`，可选 `path`），并加入 `AppConfig`；在 `BrightnessCfg` 增加 `levels: Vec<f32>`（默认 `[1.0, 0.66, 0.33]`）和 `transition_ms: u32`（默认 200）；加载配置时对 `level` 和每个档位执行 `is_finite()` 检查，非有限值使用默认值并记录警告，合法值限制到 0.05 到 1.0，`levels` 为空数组时使用默认值，`transition_ms` 限制到 0 到 5000，`name` 为空或未知时回退 `"dim"` 并记录警告；验证：`cargo test config` 通过。
- [x] 1.2 更新 `src/config.rs` 的 `default_toml`，在 `[brightness]` 段写入 `levels` 和 `transition_ms`，新增 `[shader]` 段写入 `name = "dim"`；验证：单元测试断言首次生成的配置文本包含 `name = "dim"`、`levels = [1.0, 0.66, 0.33]` 和 `transition_ms = 200`。
- [x] 1.3 为配置解析补充单元测试，覆盖旧配置缺少 `[shader]` 段与新字段、`levels` 为空数组、档位值越界被限制、自定义档位数组、`level` 与档位为 `nan`/`inf`、`transition_ms` 为 0 或大于 5000、`name` 为空与未知值、`level = 1.0`、`brightness.enabled = false` 九种情况；验证：`cargo test config` 全部通过。

## 2. 着色器资产

- [ ] 2.1 新增开源文件 `shaders/dim.hlsl`，实现只做亮度缩放的计算着色器（cbuffer 含宽、高、亮度系数，输出 `float4(saturate(img.rgb * g_alpha), 1.0)`）；验证：文件中没有棋盘格和网点算法，`git ls-files shaders/` 列出 `dim.hlsl`。
- [ ] 2.2 `blur.hlsl` 与 `dim.hlsl` 进公开仓库，`protect.hlsl` 与 `shaders/precompiled/` 不进公开仓库；验证：`git ls-files shaders/` 只跟踪前两者，`git status --porcelain` 无 `protect.hlsl`。

## 3. 引擎通用着色器运行器

- [x] 3.1 在 `src/compute.rs` 把 `Protector` 改为通用着色器运行器：删除 `blur_cs`/`protect_cs` 的固定分支，改为按 `cfg.shader.name` 加载一个当前着色器（计算着色器 + 常量缓冲区），每帧固定执行抓屏、`CopyResource`、绑定着色器与 cbuffer、`Dispatch`、呈现四步；验证：`cargo build` 成功，`name = "dim"` 与 `name = "protect"` 两种配置下日志分别显示加载对应着色器。
- [x] 3.2 着色器加载按名字从 `shaders/` 目录查找：优先读取 exe 旁边的 `shaders/precompiled/<name>.dxbc`，否则用 `D3DCompile` 编译 `shaders/<name>.hlsl` 源码；加载失败时记录警告并回退黑层调暗（禁止抓屏，调暗仍生效），不阻塞启动；验证：`cargo build` 成功，删除 `protect.hlsl` 后 `name = "protect"` 记录警告并以黑层调暗，`name = "dim"` 仍正常调暗。
- [x] 3.3 引擎每帧把宽、高与亮度系数 `alpha` 传进当前着色器的 cbuffer，由着色器自己决定怎么用；效果参数（sigma、grid、pix_size 等）按着色器名从对应配置段取并传值；验证：`cargo build` 成功，`protect` 模式下模糊参数仍由配置控制。
- [x] 3.4 当前亮度为 1.0 且着色器不需要抓屏时跳过抓屏、着色器调度与呈现，覆盖层保持透明（`set_alpha(0)`）；进入调暗或保护模式时恢复窗口不 opaque；验证：运行日志显示亮度 1.0 时不执行抓屏，切换档位后窗口恢复不透明。
- [x] 3.5 检查 `SetWindowDisplayAffinity` 的返回值，失败时禁止进入抓屏路径并回退黑层调暗方式，记录警告日志；最低支持系统定为 Windows 10 2004；验证：日志记录亲和性设置结果，失败时程序仍以黑层方式调暗。

## 4. 主循环渐变与热重载

- [x] 4.1 删除 `src/main.rs` 中写死的 `dim_levels` 数组和初始化、热重载时的档位吸附逻辑，启动亮度直接取 `cfg.brightness.level`，目标档位取 `cfg.brightness.levels`；验证：`cargo build` 成功，日志中的初始亮度与配置 `brightness.level` 一致（例如配置 0.5 时日志为 50%）。
- [x] 4.2 在 `src/main.rs` 实现当前亮度、目标亮度、过渡起始亮度和过渡开始时间四个状态，按真实经过时间和 `transition_ms` 线性推进，热键 `Ctrl+Alt+B` 按 `cfg.brightness.levels` 数组循环切换目标档位；验证：热键切换后日志或连续帧中亮度出现介于起止值之间的中间值，约 `transition_ms` 后到达目标档位，`transition_ms = 0` 时下一帧即为目标值，过渡中再次切换时从当前值继续向新目标推进。
- [x] 4.3 删除 `src/main.rs` 中 `params.flags == 0` 时调用 `present_black` 的早退分支，让所有模式走抓屏、着色器调度与 `overlay.present`；验证：运行日志显示只调暗模式也执行抓屏与着色器调度。
- [x] 4.4 在 `src/main.rs` 的配置热重载分支中，只有 `brightness.level` 或 `brightness.enabled` 实际变化时才更新目标亮度并立即生效（不经过渡），单独修改 `levels` 或 `transition_ms` 不改变当前亮度；`brightness.enabled = false` 时当前亮度和目标亮度立即设为 1.0，热键不切换档位；`[shader].name` 变化时重新加载对应着色器并立即生效；验证：运行中修改 `level` 立即生效，只改 `levels` 时当前亮度不变，`enabled = false` 后亮度立即恢复 1.0 且热键无效，改 `name` 后下一帧切换着色器。
- [x] 4.5 删除 `src/main.rs` 中 `params.flags == 0` 时调用 `present_black` 的早退分支（所有模式走抓屏与着色器调度），但保留黑纹理与 `present_black` 作为回退手段（WDA 失败或着色器加载失败时使用）；更新 `src/main.rs` 顶部说明，改为描述通用着色器运行器；验证：`cargo build` 成功，正常路径不调用 `present_black`，回退路径日志可见黑层调暗。

## 5. 集成验证与文档

- [ ] 5.1 运行 `cargo build --release --bins` 与 `cargo test`，启动覆盖层实测：热键在自定义档位间渐变切换、`name = "protect"` 模式的亮度由对应着色器应用、`--dump` 连续导出多个 `src/out` 帧并确认输出在持续运行后不随时间变暗（无回授）、运行中切换 `[shader].name` 验证着色器热重载；验证：命令退出码为 0 且实测日志与导出图像符合预期。
- [x] 5.2 补充过渡推进的单元测试与固定像素输入输出的调暗验证（如 `float4(1,1,1,1)` 以亮度 0.5 处理得到 `float4(0.5,0.5,0.5,1)`）；验证：`cargo test` 覆盖过渡与调暗用例。
- [x] 5.3 更新文档：`README.md` 的 Brightness 描述、配置示例的 `[brightness]` 与新增的 `[shader]` 段、热键说明和开源边界一句（公开仓库现在包含 `blur.hlsl` 与 `dim.hlsl`）；`native/AGENTS.md` 1.2 硬编码清单（移除亮度档位一行）、1.3 调暗说明与引擎/着色器分离、2.4 开源边界（补入 `dim.hlsl`）；在 `native/docs/` 新增带版本号与日期的验证记录，并在发布说明中注明旧连续亮度行为变化；验证：文档中的字段名、默认值和路径与源码一致。
- [ ] 5.4 运行隐私与仓库检查：`git status --porcelain`、`git ls-files shaders/`、源码 grep 确认没有绝对路径与个人目录名；验证：`shaders/dim.hlsl` 被跟踪，`protect.hlsl` 未被跟踪，检查命令无违规命中。

## Workflow follow-up

- 全部任务（含 5.1 至 5.4）完成后，经评审归档本变更。