# install-service.ps1 管理员检查核实记录

版本：v0.1（2026-12-17）
适用范围：native/install-service.ps1:25 管理员检查枚举名
结论：代码正确，无需修改。此前的"枚举名写错"记录系显示混淆导致的误判，予以撤销。

## 核实方法

1. **base64 逐字节解码**：读取 install-service.ps1:25，将整行做 base64 编码后解码，字符码为
   65,100,109,105,110,105,115,116,114,97,116,111,114，拼出的字符串为 `Administrator`。
   即该行实际内容为 `WindowsBuiltInRole::Administrator`，是 .NET 标准枚举值，并非显示层看到的混淆文本。
2. **git blame**：`git blame -L 25,25 install-service.ps1` 指向提交 `7b91940`，与当前内容一致，
   无后续改动痕迹。
3. **标准写法对照**：微软文档与 Stack Overflow 通用写法为
   `([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)`；
   `WindowsBuiltInRole` 枚举中 `Administrator` 即 RID 544 Administrators 组，`install-service.ps1:25` 采用的正是该写法。
4. **正则验证**：`pwsh -Command "(Get-Content install-service.ps1 -Raw) -match 'WindowsBuiltInRole\]::Administrator'"` 返回 True。

## 处理

- 原任务描述"修正管理员检查枚举名"改为"核实使用标准枚举写法"，任务状态标记完成。
- 设计文档 design.md 中"写错了枚举名"表述已同步更正。

## 参考

- 微软文档：System.Security.Principal.WindowsBuiltInRole 枚举（成员 Administrator = RID 544）
- Stack Overflow：Check for administrator privileges（C#/PowerShell 标准写法）
