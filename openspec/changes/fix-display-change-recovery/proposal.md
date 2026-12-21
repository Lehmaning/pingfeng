# Proposal: 显示器拓扑变化自适应与服务重启恢复

## Why

两起现象有共同点：覆盖层一旦按某个分辨率启动，之后屏幕拓扑怎么变都不会修正自己，服务重启也不会保证得到一个新的覆盖层。

1. 使用远程桌面软件时系统接入虚拟显示器，远程断开后桌面回到不同分辨率的物理屏，屏风仍按旧分辨率显示，覆盖不全或错位。根因：`find_primary_output` 只在启动时调用一次（src/main.rs:131），窗口、交换链、着色器纹理、抓屏缓冲都按那一刻的矩形创建（src/main.rs:157-173）；运行期不监听 WM_DISPLAYCHANGE / WM_DEVICECHANGE，也没有任何重建路径。
2. 用 nssm restart PingfengSvc 重启服务后屏风仍不对。根因：服务监督循环只检查是否存在名为 pingfeng_native.exe 的进程（src/service.rs:447-471、:513-535），只要有一个陈旧或残留的覆盖层进程在跑，新服务就不会再拉起；停止响应依赖 5 秒轮询间隔（src/service.rs:484），停止过程可能被拖慢。

## What Changes

- 覆盖层窗口过程监听 WM_DISPLAYCHANGE / WM_DEVICECHANGE，主循环另按 2 秒周期重新枚举主屏作为兜底。主屏设备名或矩形变化时，在原窗口上按新矩形重建交换链、纯黑纹理、着色器纹理与抓屏缓冲，不重建 HWND，热键与置顶钩子保持不变。
- 重建不改动亮度档位、渐变进度、enabled 状态、透明与回退状态；重建后的下一帧按原状态继续呈现。
- 重建失败只记日志并保持进程运行，稍后自动重试。
- 服务监督循环记录本服务拉起的覆盖层进程号：服务启动或发现本服务拉起的进程已不在时，先终止所有陈旧的 pingfeng_native.exe 并等待其退出，再拉起新的覆盖层；不是本服务拉起的同名进程一律清理。
- 服务等待改为 100 毫秒粒度的可中断等待；停止服务时尽快退出循环，终止 Job 与残留进程，并等待覆盖层退出后再报告已停止。

## Capabilities

### New Capabilities

- `display-change-recovery`: 显示器拓扑（虚拟显示器接入与断开、分辨率变化）改变后，覆盖层按新主屏矩形自动重建，并保持运行时状态。
- `service-overlay-supervision`: PingfengSvc 监督覆盖层的规则，保证重启服务后得到的是新拉起的覆盖层，不会被陈旧进程压制，并且能及时响应停止。

### Modified Capabilities

- 无。openspec/specs 目前为空，没有需要修改的既有能力。

## Impact

- 代码：src/overlay.rs（消息监听、resize、后备缓冲改 Option）、src/compute.rs（纹理集合抽成 Targets、Protector::resize）、src/main.rs（主循环主屏复查与重建）、src/service.rs（owned_pid 监督、清理陈旧进程、可中断等待）；src/capture.rs 不新增方法，按新尺寸重新构造。
- 配置：不新增 config.toml 字段。
- 依赖：不新增 crate，windows crate 现有 feature 已覆盖所需 API。
- 风险与限制：只能感知 Windows 广播的变化与本进程自行复查到的主屏；没有活动控制台会话时服务仍无法拉起覆盖层，沿用现有 1002 事件与持续重试。
