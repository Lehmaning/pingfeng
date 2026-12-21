# install-service.ps1 - 安装、卸载、查询 PingfengSvc 服务。
# 版本 v0.7.1（2026-12-21，修正管理员角色枚举名拼写）
#
# 用法（需要管理员权限，普通窗口可用 gsudo 提权）：
#   gsudo pwsh -NoProfile -File .\install-service.ps1            安装或更新并启动服务
#   gsudo pwsh -NoProfile -File .\install-service.ps1 -Uninstall  停止并删除服务
#        pwsh -NoProfile -File .\install-service.ps1 -Status       只查询状态（管理员权限可选）
#
# 脚本本身不写死任何路径：服务程序路径由 pingfeng_service.exe --install 用自身真实路径注册，
# 脚本只负责定位程序、校验文件是否齐全、注册事件源、把结果打印到控制台。
[CmdletBinding()]
param(
    [switch]$Uninstall,
    [switch]$Status
)

$ErrorActionPreference = "Stop"
$ServiceName = "PingfengSvc"
$EventSource = "PingfengSvc"
$EventLogKey = "HKLM:\SYSTEM\CurrentControlSet\Services\EventLog\Application\$EventSource"

function Test-Admin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-ServiceExe {
    # 开发目录（target\release）优先，其次脚本同目录，便于源码树与发布包共用一份脚本。
    $candidates = @(
        (Join-Path $PSScriptRoot "target\release\pingfeng_service.exe"),
        (Join-Path $PSScriptRoot "pingfeng_service.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) { return (Resolve-Path $c).Path }
    }
    throw "找不到 pingfeng_service.exe，请确认脚本与程序在同一目录，或已执行 cargo build --release。"
}

function Register-EventSource {
    # 写消息文件指向系统自带的 EventLogMessages.dll，事件查看器里就能显示正文；
    # 不做这一步事件照样会记录，只是正文只出现在事件的详细信息里。
    if (-not (Test-Path $EventLogKey)) {
        New-Item -Path $EventLogKey -Force | Out-Null
    }
    New-ItemProperty -Path $EventLogKey -Name "EventMessageFile" -PropertyType ExpandString -Force `
        -Value "%SystemRoot%\System32\EventLogMessages.dll" | Out-Null
    New-ItemProperty -Path $EventLogKey -Name "TypesSupported" -PropertyType DWord -Force -Value 7 | Out-Null
}

function Unregister-EventSource {
    if (Test-Path $EventLogKey) {
        Remove-Item -Path $EventLogKey -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Show-ServiceState {
    Write-Host ""
    Write-Host "==== 服务状态 ====" -ForegroundColor Cyan
    $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
    if ($null -eq $svc) {
        Write-Host "服务 $ServiceName 未安装。" -ForegroundColor Yellow
        return
    }
    Write-Host ("状态: " + $svc.Status + "    启动类型: " + $svc.StartType)
    $qc = & sc.exe qc $ServiceName 2>&1
    foreach ($line in $qc) {
        if ($line -match "BINARY_PATH_NAME|DISPLAY_NAME|SERVICE_START_NAME") { Write-Host $line.Trim() }
    }
    $overlay = Get-Process -Name "pingfeng_native" -ErrorAction SilentlyContinue
    if ($null -ne $overlay) {
        Write-Host ("覆盖层进程: 运行中，进程号 " + (($overlay | ForEach-Object { $_.Id }) -join ", "))
    } else {
        Write-Host "覆盖层进程: 没有在运行" -ForegroundColor Yellow
    }
}

function Show-RecentEvents {
    Write-Host ""
    Write-Host "==== 最近事件（应用程序日志，来源 $EventSource）====" -ForegroundColor Cyan
    $events = Get-WinEvent -FilterHashtable @{ LogName = "Application"; ProviderName = $EventSource } `
        -MaxEvents 8 -ErrorAction SilentlyContinue
    if ($null -eq $events) {
        Write-Host "没有记录到事件。" -ForegroundColor Yellow
        return
    }
    foreach ($e in $events) {
        $body = ($e.Properties | ForEach-Object { $_.Value }) -join " "
        Write-Host ("[" + $e.TimeCreated.ToString("MM-dd HH:mm:ss") + "] 编号 " + $e.Id + "  " + $body)
    }
}

$serviceExe = Get-ServiceExe
$overlayExe = Join-Path (Split-Path $serviceExe) "pingfeng_native.exe"

Write-Host ("服务程序: " + $serviceExe)
Write-Host ("覆盖层程序: " + $overlayExe)
if (-not (Test-Path $overlayExe)) {
    Write-Host "警告: 覆盖层程序不存在，服务会启动但你不会看到防窥画面。" -ForegroundColor Yellow
}

if ($Status) {
    Show-ServiceState
    Show-RecentEvents
    exit 0
}

if (-not (Test-Admin)) {
    Write-Host "需要管理员权限。请用 gsudo 提权运行，例如：" -ForegroundColor Red
    Write-Host "  gsudo pwsh -NoProfile -File .\install-service.ps1" -ForegroundColor Red
    exit 1
}

if ($Uninstall) {
    Write-Host "停止并删除服务..."
    $proc = Start-Process -FilePath $serviceExe -ArgumentList "--uninstall" -Wait -PassThru
    if ($proc.ExitCode -ne 0) {
        Write-Host ("卸载失败，退出码 " + $proc.ExitCode + "，详情见事件日志。") -ForegroundColor Red
        Show-RecentEvents
        exit $proc.ExitCode
    }
    Unregister-EventSource
    Write-Host "服务已卸载。" -ForegroundColor Green
    Show-ServiceState
    exit 0
}

Write-Host "注册事件源并安装服务..."
Register-EventSource
$proc = Start-Process -FilePath $serviceExe -ArgumentList "--install" -Wait -PassThru
if ($proc.ExitCode -ne 0) {
    Write-Host ("安装失败，退出码 " + $proc.ExitCode + "，详情见事件日志。") -ForegroundColor Red
    Show-RecentEvents
    exit $proc.ExitCode
}
Write-Host "服务已安装并启动。" -ForegroundColor Green
Show-ServiceState
Show-RecentEvents
exit 0
