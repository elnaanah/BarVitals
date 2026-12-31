# BarVitals

> Ultra-lightweight, zero-flicker, **native Rust** system monitor built for the Windows 10 & 11 taskbar (centered, left-aligned, classic Win10, and multi-monitor).

![BarVitals running natively on the Windows 11 taskbar](assets/preview.png)

**BarVitals v2.2** is engineered from the ground up in **Rust + Win32 + DirectWrite + Pure-Rust Sub-Pixel SDF** to look, feel, and behave like a built-in Windows 11 shell component — without `explorer.exe` DLL injection, without `.NET`/WebView/Electron runtimes, without `Direct2D`/`D3D10Warp` thread pools, without kernel drivers (`WinRing0`/`PawnIO`), without administrator privileges, and without ever waking a sleeping discrete laptop GPU.

---

## ✨ Key Features

- **Native Windows 11 Aesthetic** — Seamless per-pixel alpha layered compositing (`UpdateLayeredWindow`) with zero card/shadow at rest, Fluent hover & pressed tile plates, optional subtle glass pill, Per-Monitor V2 DPI awareness, and instant Light/Dark theme sync (`RegNotifyChangeKeyValue`).
- **Zero-WARP Hybrid Rendering Engine** — Mathematically exact **Sub-Pixel Signed-Distance-Field (SDF)** vector primitives in pure Rust (progress rings, round endcaps, thermometer icon, network arrows, rounded Fluent tooltip) paired with **DirectWrite 3× supersampled typography** (`Segoe UI Variable`) — **zero `d2d1.dll`, zero `D3D10Warp.dll`, zero `d3d11.dll`, zero `dxgi.dll`**.
- **Live System Telemetry at ~0% Idle CPU:**
  - **CPU & RAM** — Circular progress rings (`GetSystemTimes` + `GlobalMemoryStatusEx`) with automatic amber/red usage warning thresholds.
  - **CPU & GPU Temperatures** — Native `pdh.dll` ACPI Thermal Zone + official WDDM `D3DKMTQueryAdapterInfo` (`KMTQAITYPE_ADAPTERPERFDATA`) — **zero UAC, zero WMI, zero third-party drivers**.
  - **Discrete GPU Usage Tile (toggleable)** — A dedicated `GPU` ring tile shows real hardware usage of your discrete NVIDIA / Radeon RX / Arc GPU plus live `VRAM` and temperature on hover. On **NVIDIA** GPUs it lazily loads lightweight `System32\nvapi64.dll` (`NvAPI_GPU_GetDynamicPstatesInfoEx`, only while the GPU is awake in `D0`) so **3D games, Blender Cycles OptiX/CUDA, and AI/Compute** workloads all read accurately even under Windows 11 HAGS without `nvml.dll`'s 24 MB memory overhead; on **AMD / Intel** (and fallback) it uses WDDM `D3DKMTQueryStatistics` over `3D` + `Compute` engine nodes. Show/hide it from the right-click menu (`Show Discrete GPU Usage`); the option appears only when a discrete GPU exists, and polling/NVAPI unloads completely when sleeping (`D3`), hidden, or in Compact Mode.
  - **Zero dGPU Wake Guarantee** — Checks PCI power state via `cfgmgr32.dll` (`DEVPKEY_Device_PowerData`) before every GPU poll; skips `D3DKMT` whenever the discrete GPU is in `D3` sleep (displays `—`).
  - **Physical-Only Network Throughput** — Zero-allocation `iphlpapi.dll` (`GetIfTable2` + `GetIfEntry2`) filtering out VPN tunnels (`ProtonVPN`, `WireGuard`, `Tailscale`, `OpenVPN`) and virtual adapters (`WSL vEthernet`, `Hyper-V`, `Loopback`) so speeds reflect true physical Wi-Fi / Ethernet traffic.
  - **System Drive Ring** — Automatically detects the Windows system drive (`C:`, etc.) and displays free capacity & usage ring.
- **Streamlined Fluent Hover Card (English LTR)** — Custom rounded DirectWrite popup showing only non-redundant diagnostic details on hover: exact `RAM` GB used/total/free, `Top` 3 RAM-consuming apps via native `NtQuerySystemInformation(SystemProcessInformation)`, secondary local `Disks`, and `Session` traffic + uptime (+ `VPN` / `GPU Sleep` badges only when active).
- **Zero-Flicker Taskbar Attachment & Broad Compatibility** — Owned by `Shell_TrayWnd` (or `Shell_SecondaryTrayWnd`) via `GWLP_HWNDPARENT`, recovers automatically after `explorer.exe` restarts (`TaskbarCreated`), adapts dynamically to both **Centered** and **Left-aligned** Windows 11 taskbars (automatically placing next to the system tray/clock when left space is unavailable), supports **multi-monitor setups** (`Primary`, `Follow Active Window`, or any specific display), and hides instantaneously per-monitor during fullscreen games/videos via `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` + `SHQueryUserNotificationState`.
- **Native Windows Identity** — Embeds a crisp multi-resolution vector icon (`16px–256px`), official PE `VS_VERSION_INFO` metadata, and a Windows 11 `PerMonitorV2` + `asInvoker` manifest directly inside `BarVitals.exe` via a pure-Rust `build.rs` (zero external `rc.exe` / `windres.exe` dependencies).
- **Event-Driven & Battery-Friendly** — Uses kernel **Timer Coalescing** (`SetWaitableTimerEx`), Windows 11 **EcoQoS** (`ProcessPowerThrottling`) + `BelowNormal` priority, and pauses completely on screen lock or sleep (`WM_WTSSESSION_CHANGE` / `WM_POWERBROADCAST`).
- **Auto-Localized Context Menu** — Displays in Arabic (RTL) when Windows UI language is Arabic, and English (LTR) otherwise.

---

## 📊 Real-World Benchmarks (v1.0 C# vs v2.0 Rust)

Measured live on **Windows 11 Pro (Build 26300)**, Intel Core `i5-13420H` (12 logical cores), `16 GB RAM`, Intel UHD + `RTX 4050` Laptop GPU, `1920×1080 @ 125% DPI`:

| Metric | v1.0.0 (`C# / .NET 4.x + WinForms + GDI+`) | v2.0-proto (`Rust + Direct2D SW / WARP`) | **v2.0.0 (`Rust + DirectWrite + Pure-Rust SDF`)** | Improvement vs v1.0 |
|---|---:|---:|---:|---:|
| **Working Set (RAM)** | `49.07 MB` | `7.38 MB` | **`2.81 MB`** | **-94.3% (~17.5× less)** |
| **Private Bytes (Committed)** | `35.86 MB` | `10.74 MB` | **`6.34 MB`** | **-82.3% (~5.7× less)** |
| **OS Threads** | `12` | `12` | **`6`** | **-50%** |
| **OS Handles** | `447` | `212` | **`173`** | **-61.3%** |
| **Loaded DLLs** | `92` | `43` | **`36`** | **-60.9% (0 .NET, 0 D2D1, 0 WARP, 0 D3D11)** |
| **Idle CPU (4s window)** | `~0.043%` | `~0.033%` | **`0.000%` (`<1 ms`)** | **Sub-quantum** |
| **Standalone Native EXE** | `50 KB` *(requires .NET 4.8)* | `325 KB` | **`328.5 KB`** *(zero runtime deps)* | **100% self-contained** |
| **dGPU Wakeups in D3** | `0` | `0` | **`0`** | Guaranteed by CfgMgr32 guard |

> **Why we replaced `Direct2D` with Pure-Rust SDF + `DirectWrite`:** Profiling v2.0's loaded DLLs revealed that even `D2D1_RENDER_TARGET_TYPE_SOFTWARE` silently loads `D3D10Warp.dll`, `d3d11.dll`, and `dxgi.dll`, spawning a multi-threaded WARP rasterizer pool (~6 extra threads and +4.4 MB private RAM). Drawing our 5 simple geometric primitives directly into the premultiplied `CreateDIBSection` via sub-pixel SDF and invoking `IDWriteGlyphRunAnalysis::CreateAlphaTexture` eliminated WARP and D3D11 completely while keeping crisp Windows 11 `Segoe UI Variable` text.
>
> 📖 **Full Engineering Study & Before/After Benchmarks:** Read [docs/ARCHITECTURE_MIGRATION.md](docs/ARCHITECTURE_MIGRATION.md) for the complete rationale behind migrating from `v1.0.0` (C# / .NET Framework 4.x) to `v2.0.x` (Rust + DirectWrite + SDF), language/framework trade-offs, and post-reboot verification data.

---

## 🏗️ Architecture & Framework Overview

```mermaid
flowchart TB
    subgraph Loop["Event-Driven Main Loop (src/main.rs)"]
        Wait["MsgWaitForMultipleObjectsEx"]
        Timer["SetWaitableTimerEx\n(2s idle / 1s hover + 150ms Coalescing)"]
        ThemeEv["RegNotifyChangeKeyValue\n(Instant Dark/Light Switch)"]
        NetEv["NotifyIpInterfaceChange\n(Instant Wi-Fi / VPN Change)"]
        FgHook["SetWinEventHook\n(Instant Fullscreen Detection)"]
        Pwr["WM_WTSSESSION_CHANGE &\nWM_POWERBROADCAST (Zero-CPU Pause)"]
        Timer --> Wait
        ThemeEv --> Wait
        NetEv --> Wait
    end

    subgraph Telemetry["Zero-Allocation Telemetry"]
        Core["src/telemetry.rs\nGetSystemTimes • GlobalMemoryStatusEx\nGetIfEntry2 • GetDiskFreeSpaceExW\nNtQuerySystemInformation (Top 3 RAM)"]
        Therm["src/thermal.rs\nPDH Thermal Zone (CPU °C)\nCfgMgr32 D0/D3 Guard → WDDM D3DKMT (GPU °C)"]
    end

    subgraph Graphics["Zero-WARP Hybrid Graphics"]
        Canvas["src/canvas.rs\nPersistent 32bpp CreateDIBSection\nPure-Rust Sub-Pixel SDF Primitives\nDirectWrite 3x-Supersampled Alpha Glyphs"]
        Bar["src/render.rs\nFNV-1a Dirty-Frame Skip\nUpdateLayeredWindow (Bar)"]
        Tip["src/tooltip.rs\nFluent Rounded Hover Card\nUpdateLayeredWindow (Tooltip)"]
        Canvas --> Bar
        Canvas --> Tip
    end

    subgraph Shell["Taskbar Integration (src/taskbar.rs)"]
        Owner["GWLP_HWNDPARENT → Shell_TrayWnd\nAdaptive 6-Tile Layout\nNative Popup Menu (AR RTL / EN LTR)"]
    end

    Wait --> Core
    Wait --> Therm
    Core --> Bar
    Therm --> Bar
    Core --> Tip
    Therm --> Tip
    FgHook --> Owner
    Owner --> Bar
```

### Module Breakdown

| File | Responsibility |
|---|---|
| `src/main.rs` | Single-instance guard, EcoQoS, Per-Monitor V2 DPI, coalesced waitable timer, `MsgWaitForMultipleObjectsEx` event loop, session/power/fullscreen hooks |
| `src/canvas.rs` | Persistent 32bpp top-down `CreateDIBSection`, pure-Rust sub-pixel SDF vector primitives, and `IDWriteTextRenderer` (`CreateGlyphRunAnalysis` 3× supersampled DirectWrite glyphs) |
| `src/render.rs` | Taskbar tile renderer (`CPU`, `RAM`, `GPU`, `TEMP`, `NET`, `SSD`), zero-allocation scratch formatting, and FNV-1a dirty-frame skipping |
| `src/tooltip.rs` | Custom rounded Fluent layered popup window (`RAM`, `GPU`, `Top`, `Disks`, `Session`) in English LTR |
| `src/telemetry.rs` | Native CPU, RAM, physical-only network (`GetIfTable2`/`GetIfEntry2` + `NotifyIpInterfaceChange`), fixed drives, and `NtQuerySystemInformation` Top-3 RAM apps |
| `src/gpu.rs` | Discrete-GPU utilisation + dedicated VRAM via D0-gated hybrid backend (`System32\nvapi64.dll` on NVIDIA for 3D + CUDA + OptiX + AI, WDDM `D3DKMTQueryStatistics` 3D/Compute on AMD/Intel & fallback) |
| `src/thermal.rs` | Persistent `pdh.dll` CPU thermal zone + `cfgmgr32.dll` `D0/D3` power guard + dynamic `gdi32.dll` WDDM `D3DKMT` GPU temperature |
| `src/taskbar.rs` | Multi-monitor taskbar enumeration (`Shell_TrayWnd` + `Shell_SecondaryTrayWnd`), centered & left-aligned taskbar zone resolution, per-monitor fullscreen detection, dynamic 6-tile priority layout, and native localized context menu |
| `src/config.rs` | Per-user Registry preferences (`HKCU\Software\BarVitals`), AutoStart (`Run` key), theme watcher (`RegNotifyChangeKeyValue`), taskbar alignment & system drive detection |
| `build.rs` | Zero-dependency pure-Rust Windows resource compiler embedding `BarVitals.ico`, `VS_VERSION_INFO`, and Windows 11 `PerMonitorV2` manifest into both MSVC (`.res`) and GNU (`.o`) builds |

### Native Windows API Stack

| Subsystem | Win32 / Kernel API | DLL | Purpose |
|---|---|---|---|
| **Text Rendering** | `DWriteCreateFactory`, `CreateGlyphRunAnalysis`, `CreateAlphaTexture` | `dwrite.dll` | Native Windows 11 `Segoe UI Variable` 3× supersampled glyphs |
| **Windowing & Compositing** | `CreateDIBSection`, `UpdateLayeredWindow`, `SetWindowLongPtrW` | `user32.dll`, `gdi32.dll` | Per-pixel alpha layered bar & tooltip owned by `Shell_TrayWnd` |
| **Event Hooks & Coalescing** | `SetWaitableTimerEx`, `MsgWaitForMultipleObjectsEx`, `SetWinEventHook` | `kernel32.dll`, `user32.dll` | Kernel timer coalescing + instant fullscreen/theme/network wakeups |
| **CPU & RAM** | `GetSystemTimes`, `GlobalMemoryStatusEx` | `kernel32.dll` | Direct kernel counters |
| **Top Memory Apps** | `NtQuerySystemInformation(SystemProcessInformation)` | `ntdll.dll` | Single-syscall process enumeration with reusable byte buffer (on hover only) |
| **CPU Temperature** | `PdhOpenQueryW`, `PdhExpandWildCardPathW`, `PdhCollectQueryData` | `pdh.dll` | Persistent ACPI Thermal Zone sensor (zero admin, zero drivers) |
| **GPU Power Guard** | `CM_Get_Device_ID_ListW`, `CM_Get_DevNode_PropertyW` | `cfgmgr32.dll` | Pure kernel read of `DEVPKEY_Device_PowerData` (`D0` vs `D3`) |
| **GPU Usage & VRAM** | `NvAPI_GPU_GetDynamicPstatesInfoEx` (NVIDIA D0-only) / `D3DKMTQueryStatistics` (`ADAPTER`, `NODE`, `SEGMENT`) | `nvapi64.dll` *(lazy)*, `gdi32.dll` | True hardware GPU utilisation (3D + CUDA + OptiX + Compute); dedicated (non-aperture) segment residency for VRAM |
| **GPU Temperature** | `D3DKMTEnumAdapters2`, `D3DKMTOpenAdapterFromLuid`, `D3DKMTQueryAdapterInfo` | `gdi32.dll` | Official WDDM `KMTQAITYPE_ADAPTERPERFDATA (62)` (~24 µs/read) |
| **Network Traffic** | `GetIfTable2`, `GetIfEntry2`, `NotifyIpInterfaceChange` | `iphlpapi.dll` | Physical-only interface counters + event-driven NIC refresh |
| **Efficiency Mode** | `SetProcessInformation(ProcessPowerThrottling)`, `SetPriorityClass` | `kernel32.dll` | Windows 11 EcoQoS scheduling on E-cores |

---

## 🚀 Quick Start

### Option 1 — Install via Scoop (One-Command)
```powershell
scoop bucket add barvitals https://github.com/elnaanah/BarVitals
scoop install barvitals
```

### Option 2 — Download Prebuilt Binary (No Rust Required)
1. Download `BarVitals.exe` from the [**Releases**](https://github.com/elnaanah/BarVitals/releases) page.
2. Run `BarVitals.exe` directly — or install it with Start Menu shortcut & Windows Auto-Start:
   ```powershell
   .\install.ps1 -PrebuiltExe .\BarVitals.exe
   ```

> **WinGet Packaging:** Validated multi-file WinGet manifests (`elnaanah.BarVitals`) are maintained in [`packaging/winget/`](packaging/winget/manifests/e/elnaanah/BarVitals) and ready for `microsoft/winget-pkgs` submission (validated via `winget validate`).

### Option 3 — Build & Install from Source (Rust)
Requires [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-gnu` or `stable-x86_64-pc-windows-msvc`):

```powershell
git clone https://github.com/elnaanah/BarVitals.git
cd BarVitals
.\install.ps1
```

To compile only without installing:
```powershell
.\build.ps1
# or directly:
cargo build --release
```

### Uninstall
```powershell
.\uninstall.ps1
```
Cleanly stops `BarVitals`, removes `%LOCALAPPDATA%\BarVitals`, deletes the Start Menu shortcut, and removes Registry entries.

> **Looking for the legacy zero-SDK single-file C# (.NET Framework 4.x) version?** It is preserved under git tag [`v1.0.0`](https://github.com/elnaanah/BarVitals/tree/v1.0.0).

---

## 🖱️ Controls & Settings

| Action | Behavior |
|---|---|
| **Left-click `CPU`, `RAM`, or `TEMP`** | Opens Windows Task Manager |
| **Left-click `NET`** | Opens Windows Network & Internet Settings |
| **Left-click `SSD`** | Opens This PC in File Explorer |
| **Middle-click anywhere** | Opens Resource Monitor (`resmon.exe`) |
| **Hover over any tile** | Shows Fluent English LTR diagnostic card (`RAM`, `Top`, `Disks`, `Session`) |
| **Right-click anywhere** | Opens settings menu (Temperatures, Discrete GPU Usage, System Drive, Compact Mode, Glass Pill, Taskbar Position: Auto/Left/Right, Display: Primary/Follow Active/Specific Monitor, Auto-Start, Snooze 1m, Exit) |

All preferences persist under `HKCU\Software\BarVitals` (`ShowTemp`, `ShowGpu`, `ShowDisk`, `Compact`, `GlassPill`, `Position`, `MonitorMode`, `MonitorDevice`).

---

## 🔒 Security & Design Tradeoffs

- **No `explorer.exe` injection** — Runs strictly out-of-process; cannot crash the Windows shell.
- **No kernel drivers (`WinRing0` / `PawnIO`)** — Avoids vulnerable ring-0 drivers and anti-cheat conflicts.
- **CPU temperature note:** Reads the ACPI Thermal Zone reported by your motherboard Embedded Controller (EC) via `pdh.dll` (zero admin). On systems that do not expose an ACPI Thermal Zone, the CPU temperature gracefully shows `--` while GPU temperature (via WDDM) and all other metrics continue operating normally.
- **Taskbar alignment & multi-monitor:** In `Auto` position mode, BarVitals occupies the empty left space on centered Windows 11 taskbars and automatically falls back to the right space next to the system tray/clock on left-aligned taskbars (or when centered icons fill the left zone). Lower-priority tiles drop gracefully (`SSD` → `NET` → `TEMP` → `GPU`) if space narrows, hiding automatically if fewer than `154 DIP` remain. On multi-monitor setups, you can pin BarVitals to any display or follow the active window — and fullscreen hiding applies per monitor so secondary displays remain live while gaming on primary.

---

## 📄 License

MIT License — see [LICENSE](LICENSE).
