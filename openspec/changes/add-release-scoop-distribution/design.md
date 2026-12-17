# Design

## Context

Pingfeng 是 Windows 专用 Rust 项目，公共仓库 `https://github.com/Lehmaning/pingfeng.git`，默认分支 `master`，当前 Cargo 版本 0.6.2，已有标签 `v0.4.0`、`v0.6.2` 和一次 Release（含 `pingfeng-shaders-0.6.2.zip`）。仓库没有 `.github/workflows`，也没有 Scoop 清单。`protect.hlsl` 及其 DXBC 按开源边界不进仓库，只通过 Release 资产分发。服务程序 `pingfeng_service.exe` 已支持 `--install`、`--uninstall`、`--status`、`--console`，结果写 Windows 事件日志并以退出码返回；`install-service.ps1` 的管理员检查在 `install-service.ps1:25` 使用标准枚举写法 `WindowsBuiltInRole::Administrator`（RID 544 Administrators），核实无误。

## Goals / Non-Goals

**Goals:**
- 标签推送或手工触发即可在 Windows 构建并发布 GitHub Release，资产齐全且文件名带版本号。
- 提供可用的 Scoop 清单，让 `scoop install` 得到 `pingfeng` 与 `pingfeng-service` 命令。
- 修正 `install-service.ps1:25` 的管理员检查，使包装脚本可被自动化工具调用。
- 在 README 提供 `for AI agents` 一句式安装入口（Scoop），使自动化工具可用一条命令装好 Pingfeng 命令；服务注册由显式提权命令完成。

**Non-Goals:**
- 不把 `protect.hlsl` 或 DXBC 放进公开仓库，不改动开源边界。
- 不在 Scoop 安装阶段自动注册 Windows 服务（需要管理员权限，交给显式提权命令）。
- 不增加新的编译目标或运行库依赖。
- 不预设下一个版本号，发布前由用户确认。

## Decisions

### D1：发布触发方式采用标签推送加手工触发

用 `on: push: tags: ['v*']` 加 `workflow_dispatch`（输入 `tag`）。标签推送时用 `github.ref` 作为版本；手工触发时用输入 `tag` 并通过 `gh release create <tag> --target master` 在默认分支顶端补建标签。

备选：只用标签推送。缺点是无法从 Actions 页面手工补发。选择标签加手工，兼顾自动与排障。

### D2：构建用 GitHub 托管 Windows 运行器与稳定 Rust

`runs-on: windows-latest`，用 `dtolnay/rust-toolchain@stable` 提供稳定工具链，`Swatinem/rust-cache@v2` 缓存依赖，执行 `cargo build --release --bins`。Cargo 已有两个 `[[bin]]`（`pingfeng_native` 与 `pingfeng_service`），一条构建命令即可产出两个二进制。

### D3：版本一致性用构建前校验

工作流从 `github.ref` 或输入 `tag` 取出版本号，读 `cargo metadata` 的 `package.version`，两者不一致时失败。这避免标签与 Cargo 版本脱节导致资产文件名和实际程序版本对不上。

### D4：着色器包从上一个 Release 资产复用

`protect.hlsl` 不在仓库里，CI 用 `gh release download` 取最新 `pingfeng-shaders-*.zip`，改名 `pingfeng-shaders-<version>.zip` 后上传到新 Release。下载失败则工作流失败，不产出缺着色器的包。

备选：把 `protect.hlsl` 的 base64 放进仓库加密 secret（如 `PROTECT_HLSL`）。优点是首次发布也能产出，缺点是用户需要额外配置 secret。选择复用已有 Release 资产，避免新增 secret；v0.6.2 已有资产，可复用。

### D5：Scoop 清单放在本仓库 `bucket/`

在 `bucket/pingfeng.json` 提供清单，用户用 `scoop bucket add pingfeng https://github.com/Lehmaning/pingfeng.git` 后 `scoop install pingfeng`。清单 `url` 指向 `pingfeng-<version>.zip`，`hash` 由 CI 计算 SHA-256 并回写后推回 `master`。

备选：单独 bucket 仓库。优点是应用仓库不混入清单；缺点是跨仓库推送需要 PAT secret。选择同仓库 `bucket/`，因为 `GITHUB_TOKEN` 就能推回，且清单与 Release 在同一个仓库保持一致。

### D6：Scoop 清单只提供命令，不自动装服务

清单 `bin` 为 `[["pingfeng_native.exe","pingfeng"],["pingfeng_service.exe","pingfeng-service"]]`，不带 `post_install`。服务注册由用户在提权终端运行 `pingfeng-service.exe --install`，避免普通 Scoop 会话里的 UAC 弹窗破坏无人值守流程。

### D7：AI Agent 入口采用 README 里的 Scoop 一句式

调研网络后确认，仓库常见的 "for AI agents / for LLMs" 写法是 README 里一句安装命令，不是单独写一份安装指南。生态里两种模式：`npx skills add <owner>/<repo>` 是给 agent 注入 skill 指令，不装运行时工具；`irm .../install.ps1 | iex` 或 `curl ... | sh` 是安装器一句式，装工具本身。Pingfeng 是 Windows 原生屏幕调暗服务，属于后者，且用户已选 Scoop 一句式。

因此 README 新增 `for AI agents` 小节，给出一条 `scoop install pingfeng` 安装命令，服务注册用提权 `pingfeng_service.exe --install`。不新增 `native/docs/AI-Agent-安装指南-v0.1.md`，避免与 README 重复。

备选：仓库加 `scripts/install.ps1` 提供 `irm .../install.ps1 | iex`。优点是不依赖用户先装 Scoop；缺点是维护一个直接下载 Release、解压到 `%LOCALAPPDATA%\Pingfeng`、写 PATH 的安装脚本，与 Scoop 清单重复。用户选 Scoop 一句式，故不采用。

### D8：服务安装结果以退出码和事件日志为准

`pingfeng_service.exe` 是 windows 子系统程序，子命令没有标准输出。README 的 `for AI agents` 小节明确要求读取 `$LASTEXITCODE`，并查询 `PingfengSvc` 来源的应用程序事件日志（`Get-WinEvent` 或 `wevtutil qe`）确认结果，不依赖 stdout。

## Risks / Trade-offs

- [GitHub Actions 运行时长与依赖缓存失效] → 使用 `Swatinem/rust-cache` 缓存 `target`；打包只复制构建产物，不重复编译。
- [`gh release download` 取不到着色器包] → 工作流在取包失败时直接失败，避免发布缺着色器的 Release；提示维护者先确认上一个 Release 有资产。
- [同仓库 `bucket/` 混入应用仓库] → 接受，换取无需 PAT 且清单与版本天然一致；文档说明这是 Scoop 桶。
- [`workflow_dispatch` 用 `--target master` 建标签可能落后于提交] → 手工触发时以输入 `tag` 为准，发布前确认 master 已包含目标提交。
- [服务安装需要管理员权限] → 文档写明需要提权，且 Scoop 安装阶段不自动注册服务。

## Migration Plan

1. 合并本变更到 `master`，推送后创建下一个版本标签（版本号发布前确认）。
2. 工作流在该标签下构建、发布 Release、更新 `bucket/pingfeng.json` 并推回 `master`。
3. 用户 `scoop bucket add pingfeng <repo-url>`，`scoop install pingfeng`，再提权 `pingfeng-service.exe --install`。
4. 回滚：`scoop update pingfeng` 到上一个版本；如服务已装，运行 `pingfeng-service.exe --uninstall`，或安装旧版本 Release 资产。

## Open Questions

- 下一个发布版本号尚未确认（当前 Cargo 0.6.2）。发布前需由用户确认，工作流在版本不一致时会失败，不会误发。
