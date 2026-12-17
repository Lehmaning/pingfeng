# Proposal

## Why

Pingfeng 目前只能在源码树里手工构建后部署，没有自动化发布流程。用户和自动化工具要拿到可执行程序，只能自己构建，或从 GitHub Release 手动下载着色器包；安装成 Windows 服务也需要管理员手工跑脚本。仓库已经发布到公共 GitHub 仓库 `Lehmaning/pingfeng`，并且已有 `v0.6.2` 标签和一次 Release，具备建立自动化发布的基础。

## What Changes

- 新增 GitHub Actions 工作流：标签推送（`v*`）或手工触发时，在 Windows 上构建 release 版本，打包覆盖层与服务程序、安装脚本、README、许可证和着色器包，创建 GitHub Release 并上传资产。
- 新增 Scoop 安装清单：让用户可以用 `scoop install` 安装 Pingfeng，得到 `pingfeng` 和 `pingfeng-service` 两个命令。
- 核实 `install-service.ps1` 的管理员检查：`install-service.ps1:25` 使用标准枚举写法 `WindowsBuiltInRole::Administrator`（RID 544 Administrators），已核实无误，无需修改。
- 在 README 新增 `for AI agents` 一句式安装入口：用 Scoop 安装 Pingfeng，服务注册由显式提权命令完成。
- 保持现有开源边界：`protect.hlsl` 及其 DXBC 继续通过 GitHub Release 资产分发，不进入公开仓库。

## Capabilities

### New Capabilities

- `release-distribution`: 描述 Pingfeng 的版本化发布与安装能力，包括 GitHub Actions 发布流程、Release 资产内容、Scoop 清单提供的安装入口、README 中给 AI Agent 的一句式安装命令，以及把程序安装成 Windows 服务的命令约定。

### Modified Capabilities

（无。本仓库还没有已归档的主规格。）

## Impact

- 新增文件：`.github/workflows/release.yml`、Scoop 清单 `bucket/pingfeng.json`。
- 修改文件：`README.md`（加入 `for AI agents` 一句式安装入口与 CLI 服务文档）、`install-service.ps1`（已核实管理员检查为标准写法，无需改动）。
- 发布流程新增 GitHub Actions 运行权限：`contents: write`，用于创建 Release 与上传资产。
- 版本号：发布工作流由标签驱动，实际发布前需要确定下一个版本号并打标签；本变更不预设版本号。
