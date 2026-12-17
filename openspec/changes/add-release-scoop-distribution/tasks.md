# Tasks

## 1. 发布工作流（.github/workflows/release.yml）

- [x] 1.1 创建 `.github/workflows/release.yml`，设置 `name: Release`、`on: push: tags: ['v*']` 与 `workflow_dispatch`（输入 `tag`），并在 job 中分别取 `github.ref` 或输入 `tag` 作为版本。验证：`npx yaml-lint` 或人工检查 YAML 结构，确认 `push.tags` 与 `workflow_dispatch.inputs.tag` 都存在。
- [x] 1.2 构建前校验版本一致：从版本取出去掉 `v` 的标签，读 `cargo metadata --format-version 1` 的 `packages[0].version`，两者不相等则 `exit 1`。验证：在 native 目录用当前 `0.6.2` 测试，等值时通过；用 `0.6.1` 测试，脚本返回非零。
- [x] 1.3 配置 Windows 运行器与 Rust：`runs-on: windows-latest`，`dtolnay/rust-toolchain@stable`，`Swatinem/rust-cache@v2`，执行 `cargo build --release --bins`。验证：在 native 目录手动跑 `cargo build --release --bins` 成功，`target\release\pingfeng_native.exe` 与 `pingfeng_service.exe` 都存在。
- [x] 1.4 打发布包：创建 staging 目录，复制 `target\release\pingfeng_native.exe`、`pingfeng_service.exe`、`install-service.ps1`、`README.md`、`LICENSE`，用 `Compress-Archive` 打成 `pingfeng-<version>.zip`。验证：手动跑打包脚本，检查 zip 内包含上述 5 个文件，且文件名含版本号。
- [x] 1.5 取上一个着色器包并改名：`gh release download` 取最新 `pingfeng-shaders-*.zip`，改名 `pingfeng-shaders-<version>.zip`；失败则工作流失败。验证：在本地对现有 v0.6.2 Release 试跑，得到 `pingfeng-shaders-0.6.2.zip`；对不存在的版本试跑应失败。
- [x] 1.6 发布 Release：`gh release create` 上传 `pingfeng-<version>.zip` 与 `pingfeng-shaders-<version>.zip`。验证：对本地临时标签试跑，确认 Release 资产列表包含两个 zip，文件名带版本号。
- [x] 1.7 更新并推回 Scoop 清单：计算 `pingfeng-<version>.zip` 的 SHA-256，更新 `bucket\pingfeng.json` 的 `version`、`url`、`hash`，`git add` + `git commit` + `git push origin master`（用 `GITHUB_TOKEN` 的 contents 权限）。验证：手动跑脚本，检查 `bucket\pingfeng.json` 中 `version` 与 `hash` 被更新，且 `git push` 成功。

## 2. Scoop 清单（bucket/pingfeng.json）

- [x] 2.1 创建 `bucket\pingfeng.json`：`version` 占位、`url` 指向 `pingfeng-<version>.zip`、`hash` 占位、`bin` 为 `[["pingfeng_native.exe","pingfeng"],["pingfeng_service.exe","pingfeng-service"]]`、`homepage`、`license`、`checkver`、`autoupdate`。验证：用 `scoop checkver pingfeng` 或 `scoop info pingfeng`（需先 `scoop bucket add`）能读到清单字段；手动核对 `bin` 数组两个条目。
- [x] 2.2 配置清单 `architecture` 只留 `64bit`，`depends` 为空，不带 `post_install`。验证：`scoop info pingfeng` 显示 64bit 架构，`post_install` 不存在。

## 3. CLI 服务安装文档与修复

- [x] 3.1 核实 `install-service.ps1:25` 的管理员检查使用标准枚举写法：`[Security.Principal.WindowsBuiltInRole]::Administrator`（RID 544 Administrators）。验证：`pwsh -Command "(Get-Content install-service.ps1 -Raw) -match 'WindowsBuiltInRole\]::Administrator'"` 为 True，且该行字符码经 base64 解码为合法枚举值。
- [x] 3.2 编写 CLI 服务文档：在 `README.md` 写明 `pingfeng-service.exe --install`、`--uninstall`、`--status`、`--console` 的用法与退出码约定，并说明结果以 `$LASTEXITCODE` 与事件日志（源 `PingfengSvc`）为准。验证：文档中的 `--status`、`--uninstall` 命令在 README 中有明确说明，且与 `src/service.rs:328-345` 的子命令一致。

## 4. README 的 for AI agents 一句式

- [x] 4.1 在 `README.md` 新增 `for AI agents` 小节，给出一句式安装命令：`scoop bucket add pingfeng https://github.com/Lehmaning/pingfeng.git` 与 `scoop install pingfeng`，并说明服务注册需提权 `pingfeng-service.exe --install`。验证：`rg "for AI agents" README.md` 命中，且该小节包含 `scoop install pingfeng` 与 `--install` 两条命令。
- [x] 4.2 在该小节写明验收与回滚：验收用 `--status` 与 `Get-WinEvent -LogName Application -Source PingfengSvc`，回滚用 `--uninstall` 与 `scoop update pingfeng`。验证：README 中列出 `--status`、`--uninstall`、`scoop update pingfeng` 与事件日志查询命令，每条可被 `pwsh -Command` 解析。

## 5. 集成验证

- [x] 5.1 完整流程演练：在本机模拟工作流步骤，从 `cargo build --release --bins` 到打 zip、改名着色器包、更新清单，确认 `pingfeng-<version>.zip` 与 `pingfeng-shaders-<version>.zip` 文件名一致，`bucket\pingfeng.json` 的 `hash` 与 zip 实际 SHA-256 一致。验证：运行脚本后 `Get-FileHash` 与清单 `hash` 相等，两个 zip 版本号相同，且 `pingfeng-<version>.zip` 含 README。
- [ ] 5.2 服务安装真实回环：提权运行 `pingfeng-service.exe --install`，检查事件日志 `PingfengSvc` 出现安装成功记录，`--status` 返回正确；再 `--uninstall` 确认清理。验证：`Get-WinEvent -LogName Application -Source PingfengSvc` 有对应记录，`--status` 返回预期退出码。

## Workflow follow-up

- 将变更提交到 `master`，推送下一个版本标签（版本号发布前确认），由工作流构建并发布 Release、更新 Scoop 清单并推回。
- 发布后由用户在提权终端安装服务，验证 `pingfeng` 与 `pingfeng-service` 命令可用。
- 满足评审要求后归档本变更。
