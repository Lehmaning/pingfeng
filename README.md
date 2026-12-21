# Pingfeng (屏风)

> A real-time GPU filter engine for the Windows desktop. Captures the screen, runs HLSL compute shaders on it, and composites the result back through a transparent overlay window.

Pingfeng is the Chinese folding screen: a piece of furniture placed between a person and the room to block sightlines. The name carries the same idea as this project. The engine itself is general-purpose; screen protection is one filter it ships with, not the whole product.

This is an independent implementation. It does not use any code released by the original authors.

## Status

Early-stage and experimental. Verified on Windows 11 only.

## Features

- **Real-time GPU pipeline.** Desktop capture, HLSL compute shaders, and overlay compositing run every frame on the GPU.
- **Pluggable filter architecture.** Filters are declared as bit flags in a TOML file and hot-reload every second.
- **Service mode.** An optional Windows service keeps the overlay alive across reboots and binds it to a Job Object so it never outlives the service.
- **Capture-safe.** The overlay window sets `WDA_EXCLUDEFROMCAPTURE`, so screen recorders and screen shares do not pick it up.
- **Shader precompilation.** Shaders can be compiled to DXBC ahead of time with `--precompile` for distribution.

## Built-in Filters

| Filter | Effect |
|---|---|
| Brightness | Continuous dimming: multiply the captured frame by a level between 0.05 and 1.0, with an optional linear fade (transition) between levels. The hotkey cycles through a configurable `levels` array. |
| Blur | Separable Gaussian blur with a configurable sigma. |
| Checkerboard | Alternating checkerboard cells with configurable grid size. |
| Pixel | Ordered dithering with a configurable block size. |

Filters combine. Any subset can be enabled at the same time.

## Build

Requires Rust 1.85 or newer, Windows 10 or newer, and a GPU with D3D11 support.

```powershell
cargo build --release
```

This produces two binaries:

- `target/release/pingfeng_native.exe` — the overlay process.
- `target/release/pingfeng_service.exe` — the Windows service wrapper.

## Run

Start the overlay directly:

```powershell
.\target\release\pingfeng_native.exe
```

Or install the service for auto-start and supervision:

```powershell
powershell -Verb RunAs -File install-service.ps1
```

The install script lives in the deployment directory and requires elevated (Administrator) privileges.

## Service CLI

`pingfeng-service.exe` controls the Windows service from a terminal. The binary is a Windows-subsystem program, so its subcommands do not print to the console. Each subcommand writes its result to the Windows Application event log under the source `PingfengSvc` and returns an exit code. Treat `$LASTEXITCODE` together with the event log entry as the authoritative result.

```powershell
pingfeng-service.exe --install
pingfeng-service.exe --uninstall
pingfeng-service.exe --status
pingfeng-service.exe --console
```

- `--install` registers or updates the service using the binary's own path, then starts it. It requires elevated (Administrator) privileges.
- `--uninstall` stops and removes the service.
- `--status` reports the service state, the registered image path, and whether the overlay binary is present.
- `--console` runs the supervision loop in the foreground for debugging.

These subcommands match the dispatch in `src/service.rs:328-345`. A nonzero `$LASTEXITCODE` means the operation failed, and the `PingfengSvc` event entry explains why. To read recent entries:

```powershell
Get-WinEvent -LogName Application -Source PingfengSvc -MaxEvents 20
```

## for AI agents

Install Pingfeng from Scoop in one shot:

```powershell
scoop bucket add pingfeng https://github.com/Lehmaning/pingfeng.git
scoop install pingfeng
```

`scoop install` puts two commands on `PATH`: `pingfeng` for the overlay and `pingfeng-service` for the service wrapper. Scoop itself runs without elevation, so register the service in a separate elevated terminal:

```powershell
pingfeng-service.exe --install
```

Verify the result through the service status and the event log. A zero exit code from `--status` together with a matching `PingfengSvc` entry means the service registered and started:

```powershell
pingfeng-service.exe --status
Get-WinEvent -LogName Application -Source PingfengSvc
```

To roll back, remove the service first and then move to the previous package version:

```powershell
pingfeng-service.exe --uninstall
scoop update pingfeng
```

## Configuration

Runtime configuration lives at `%LOCALAPPDATA%\Pingfeng\config.toml`. The overlay polls the file every second and hot-reloads on change without a restart.

```toml
[brightness]
enabled = true
level = 0.66
levels = [1.0, 0.66, 0.33]
transition_ms = 200

[shader]
name = "dim"

[blur]
enabled = false
sigma = 8

[checkerboard]
enabled = false
grid = 1

[pixel]
enabled = false
size = 2
```

## Hotkeys

- `Ctrl+Alt+F` — toggle all filters on or off.
- `Ctrl+Alt+B` — cycle to the next level in the `levels` array under `[brightness]` (default `[1.0, 0.66, 0.33]`), fading over `transition_ms` milliseconds.
- `Ctrl+Alt+Q` — exit the overlay.

## Logging

The overlay writes to `%LOCALAPPDATA%\Pingfeng\overlay.log`. The log rotates at 2 MB.

## Anti-Shoulder-Surfing Filter

Pingfeng ships a screen-protection filter based on the Eye-Shield algorithm. The idea is to add a carefully crafted pattern to the screen so that a viewer sitting close sees a normal image, while a viewer farther away sees a blurred version.

The implementation captures each frame, blurs it into a target, and composites the two through a checkerboard mask. Cells in one phase show the original pixel; cells in the other phase show a value derived from both the original and the blurred target. At close range the eye resolves individual cells and reads the original image. At longer range the cells average together and the viewer sees only the blurred target.

The transition distance depends on the checkerboard cell size and the physical pixel pitch of the display. For a 27-inch 1440p panel, a grid size of 1 gives roughly 0.8 m, 2 gives 1.6 m, 3 gives 2.3 m, and 4 gives 3.1 m.

This filter is off by default. Enable the `checkerboard` and `blur` filters in the config file to turn it on.

## Filter Shader Distribution

The `checkerboard` filter implements the pattern described in the Eye-Shield paper, whose algorithm is covered by US Patent 12,792,787 B2, assigned to the University of Michigan. That shader is therefore not kept in this repository. The other filters (brightness, blur, pixel) are built in and always available.

`protect.hlsl` is distributed as an asset of each GitHub Release. The public repository carries the open-source filter shaders: `blur.hlsl` and `dim.hlsl` (the built-in dimming shader).

To install the filter shader:

1. Download the shader package attached to the latest Release (`pingfeng-shaders-<version>.zip`).
2. Extract it into a `shaders` directory next to `pingfeng_native.exe`. The result looks like `shaders\protect.hlsl`, or `shaders\precompiled\protect.dxbc` for the pre-compiled form.
3. Restart the overlay (the process reads the shader once at startup).

Loading order at startup is: `shaders\precompiled\protect.dxbc` first, then `shaders\protect.hlsl` compiled at runtime. When both are missing the overlay logs `保护滤镜着色器不可用，仅保留调暗层` and keeps every filter except `checkerboard`, which cannot work without the shader.

## License

This project is licensed under Apache-2.0. See `LICENSE`.

## References

The anti-shoulder-surfing filter is based on the following publication. The algorithm described there may fall within the claims of US Patent 12,792,787 B2, assigned to the University of Michigan. This repository makes no determination of patent validity and provides no legal advice. Before redistributing or using this filter commercially, perform your own freedom-to-operate analysis or contact the University of Michigan Office of Technology Transfer.

```bibtex
@inproceedings{tang2023eyeshield,
  title     = {Eye-Shield: Real-Time Protection of Mobile Device Screen Information from Shoulder Surfing},
  author    = {Tang, Brian and Shin, Kang G.},
  booktitle = {32nd USENIX Security Symposium (USENIX Security 23)},
  year      = {2023},
  url       = {https://www.usenix.org/conference/usenixsecurity23/presentation/tang}
}
```
