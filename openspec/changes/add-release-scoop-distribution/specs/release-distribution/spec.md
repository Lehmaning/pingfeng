# Spec Delta

## Purpose

Pingfeng 通过版本化 GitHub Release 和 Scoop 清单分发可执行程序、安装脚本与滤镜着色器，并让用户或自动化工具能把程序安装成 Windows 服务。本能力描述这些发布与安装行为的可观察约定。

## ADDED Requirements

### Requirement: 版本标签触发 GitHub Release

系统 SHALL 在推送符合 `v*` 格式的版本标签，或手工触发发布工作流时，在 Windows 构建 release 二进制，并在该标签下创建 GitHub Release。

#### Scenario: 推送版本标签后创建 Release
- **WHEN** 用户推送 `v0.6.3` 标签到公共仓库
- **THEN** 工作流在 Windows 上完成 `cargo build --release`，并在该标签下创建一个 GitHub Release

#### Scenario: 手工触发发布
- **WHEN** 维护者通过 Actions 页手工运行发布工作流并输入版本标签
- **THEN** 工作流使用该标签创建 GitHub Release，不要求事先推送标签

### Requirement: Release 资产内容完整

GitHub Release 的资产 SHALL 包含覆盖层可执行程序、服务程序、安装脚本、README、许可证、滤镜着色器包，以及可供 Scoop 安装的压缩包；文件名 SHALL 带版本号。

#### Scenario: 发布资产齐全
- **WHEN** 用户打开某个版本标签的 Release 页面
- **THEN** 页面上有 `pingfeng_native.exe`、`pingfeng_service.exe`、`install-service.ps1`、`README.md`、`LICENSE`、`pingfeng-shaders-<version>.zip` 和 `pingfeng-<version>.zip`

#### Scenario: 资产文件名带版本号
- **WHEN** 用户下载 Release 资产
- **THEN** 资产文件名中的 `<version>` 与 Release 标签的版本一致

### Requirement: 滤镜着色器保持闭源分发

`protect.hlsl` 及其 DXBC 编译产物 SHALL 不进入公开仓库，并 SHALL 通过 GitHub Release 资产分发。

#### Scenario: 仓库不含保护滤镜着色器
- **WHEN** 维护者检查公开仓库的文件列表
- **THEN** `shaders/protect.hlsl` 和 `shaders/precompiled/protect.dxbc` 不在 `git ls-files` 结果中

#### Scenario: Release 提供着色器包
- **WHEN** 用户下载某个版本标签的 `pingfeng-shaders-<version>.zip`
- **THEN** 解压后得到 `shaders/protect.hlsl` 或 `shaders/precompiled/protect.dxbc`，可用于启动时加载保护滤镜

### Requirement: Scoop 安装提供运行命令

系统 SHALL 提供 Scoop 清单，使 `scoop install` 后得到 `pingfeng` 和 `pingfeng-service` 两个命令。

#### Scenario: 通过 Scoop 安装
- **WHEN** 用户添加包含该清单的 bucket 并运行 `scoop install pingfeng`
- **THEN** `scoop which pingfeng` 返回覆盖层可执行程序路径，`scoop which pingfeng-service` 返回服务程序路径

#### Scenario: Scoop 安装不自动注册服务
- **WHEN** 用户运行 `scoop install pingfeng`
- **THEN** 安装过程不尝试注册 Windows 服务，服务注册由后续显式提权命令完成

### Requirement: CLI 安装与卸载 Windows 服务

服务程序 SHALL 通过命令行子命令注册、更新、查询和删除 `PingfengSvc` 服务，并以退出码和 Windows 事件日志报告结果。

#### Scenario: 安装服务
- **WHEN** 管理员运行 `pingfeng_service.exe --install`
- **THEN** `PingfengSvc` 被注册或更新，ImagePath 指向服务程序自身真实路径，服务进入运行状态，退出码为 0

#### Scenario: 查询服务状态
- **WHEN** 用户运行 `pingfeng_service.exe --status`
- **THEN** 退出码反映服务状态，应用程序事件日志中出现一条来自 `PingfengSvc` 来源的状态记录

#### Scenario: 卸载服务
- **WHEN** 管理员运行 `pingfeng_service.exe --uninstall`
- **THEN** `PingfengSvc` 被停止并删除，重复运行同样命令仍返回成功

### Requirement: AI Agent 安装引导

README SHALL 提供带 `for AI agents` 标记的一句式安装入口，用 Scoop 安装 Pingfeng；安装成 Windows 服务与结果验收通过显式提权命令完成。

#### Scenario: README 提供 AI Agent 安装命令
- **WHEN** AI Agent 阅读仓库 README
- **THEN** 能看到带 `for AI agents` 标记的命令行，包含添加 bucket、`scoop install pingfeng`、提权 `pingfeng_service.exe --install`

#### Scenario: 安装结果可验证
- **WHEN** AI Agent 按 README 的命令安装
- **THEN** README 说明服务安装需要管理员权限，且安装结果通过退出码与 `PingfengSvc` 事件日志确认，而不是通过标准输出
