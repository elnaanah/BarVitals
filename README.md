# BarVitals

**A native-feeling, ultra-lightweight Windows 11 taskbar system monitor — built from a single C# source file with zero third-party dependencies, zero admin privileges, zero kernel drivers, and zero discrete GPU wakeups.**

![BarVitals on Windows 11 Taskbar](assets/preview.png)

[![Windows 11](https://img.shields.io/badge/Platform-Windows%2011-0078D4?style=flat-square&logo=windows11&logoColor=white)](#requirements)
[![License: MIT](https://img.shields.io/badge/License-MIT-2EA043?style=flat-square)](LICENSE)
[![Zero Dependencies](https://img.shields.io/badge/Dependencies-Zero%20(Built--in%20Win32%20%2B%20.NET%204.x)-5B5FC7?style=flat-square)](#architecture--framework)
[![No UAC](https://img.shields.io/badge/Privileges-Standard%20User%20(No%20UAC)-0F7B6C?style=flat-square)](#design-tradeoffs--security)

---

## Why BarVitals?

When you disable Windows 11 Widgets on a centered taskbar, the entire left side of the taskbar sits completely empty (~600–700 px on 1080p+). Most existing taskbar monitors either:
- Inject DLLs into `explorer.exe` (fragile across Windows updates),
- Require Electron / WebView2 (~150–300 MB RAM),
- Install privileged kernel drivers (`WinRing0` / `PawnIO`) just to read temperatures,
- Repeatedly wake NVIDIA Optimus / AMD switchable discrete GPUs from `D3` sleep, draining laptop battery, or
- Flicker and disappear whenever you click the taskbar or switch windows.

**BarVitals** solves all of those cleanly using pure documented Win32, WDDM, PDH, IP Helper, and CfgMgr32 APIs in a single auditable source file ([`src/BarVitals.cs`](src/BarVitals.cs)) that compiles on any Windows 10/11 machine without installing Visual Studio or any SDK.

---

## Key Features

- **Native Windows 11 Fluent Look**
  - True per-pixel alpha transparency (`UpdateLayeredWindow` + 32bpp premultiplied DIB) — no opaque box and no DWM drop shadow at rest.
  - Uses native Windows 11 fonts (`Segoe UI Variable Text / Small`), automatic **Light & Dark taskbar theme** adaptation, and full **Per-Monitor V2 DPI scaling**.
  - Individual 40 DIP interactive tiles with subtle Fluent hover/pressed plates (plus an optional *Glass Pill* background toggle).
- **Live Taskbar Vitals**
  - **CPU %** & **RAM %** with dynamic accent rings (shifts to amber at ≥75% and coral red at ≥90%).
  - **CPU & GPU Temperatures** with a live vector thermometer icon, color-coded for warm/hot thresholds.
  - **Physical Network Speeds (`↓ / ↑`)** using native `GetIfEntry2` — filters out VPN tunnels (WireGuard/ProtonVPN/OpenVPN), Hyper-V/WSL `vEthernet`, and loopback adapters to avoid double-counting.
  - **System Drive (`SSD C:`)** free capacity and usage ring (auto-detects your Windows system drive).
- **Non-Redundant Hover Diagnostics (Lazy-Loaded)**
  - Hovering opens a clean, theme-matched LTR diagnostic tooltip containing **only deeper details not already on the bar**:
    - Exact **RAM GB** used / total / free
    - **Top 3 apps by memory** (grouped by process name, e.g., `vmmemWSL`, `chrome`, `Code`, computed *only* on hover)
    - **Other local fixed drives** (e.g., `D:` free / total)
    - **Session total traffic** (`↓` / `↑`), **System Uptime**, and active **VPN / GPU Sleep** badges
- **Adaptive Taskbar Layout & Fullscreen Awareness**
  - Dynamically measures the real Windows `Start` button position via `EnumChildWindows` (`Start` child HWND) and gracefully drops lower-priority tiles (`SSD` → `Net` → `Temp` → hide) if open apps crowd the left side of the taskbar.
  - Automatically hides during fullscreen apps, games, video playback, and auto-hidden taskbars without false triggers on Alt+Tab, Win+D, or Start Menu.
- **Built-in Bilingual Context Menu**
  - Automatically renders the right-click menu in **English** on non-Arabic Windows and **Arabic (RTL)** on Arabic Windows UI locales.

---

## Quick Start

### Requirements
- **Windows 11** (also works on Windows 10 x64)
- **No SDK, no Visual Studio, no third-party runtimes** — compiles with the built-in Windows `.NET Framework 4.x` C# compiler (`csc.exe`).
- **No Administrator (UAC) rights required.**

### Option 1: One-Command Install (Recommended)

Clone the repository and run [`install.ps1`](install.ps1):

```powershell
git clone https://github.com/elnaanah/BarVitals.git
cd BarVitals
.\install.ps1
```

This will:
1. Compile [`src/BarVitals.cs`](src/BarVitals.cs) into `%LOCALAPPDATA%\BarVitals\BarVitals.exe`
2. Create a **Start Menu** shortcut (`BarVitals`)
3. Enable per-user **auto-start** (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\BarVitals`) *(pass `-NoAutoStart` to skip)*
4. Launch `BarVitals.exe` immediately

### Option 2: Build & Run Portable (No Installation)

```powershell
.\build.ps1 -Run
```

Compiles `BarVitals.exe` in the repository directory and launches it directly without touching Startup or the Start Menu.

### Uninstall

```powershell
.\uninstall.ps1
```

Stops `BarVitals.exe` and removes the Startup registry key, preferences (`HKCU\Software\BarVitals`), Start Menu shortcut, and `%LOCALAPPDATA%\BarVitals`.

---

## Interactions & Controls

| Action | Behavior |
|---|---|
| **Left-click `CPU`, `RAM`, or `Temp`** | Opens **Task Manager** (`taskmgr.exe`) |
| **Left-click `Net`** | Opens **Windows Network Settings** (`ms-settings:network-status`) |
| **Left-click `SSD`** | Opens **This PC** (`explorer.exe`) |
| **Middle-click anywhere** | Opens **Resource Monitor** (`resmon.exe`) |
| **Hover** | Shows lazy-computed diagnostic tooltip & temporarily boosts polling to 1s |
| **Right-click** | Opens context menu (toggle Temp, Disk, Compact Mode, Glass Pill, Auto-Start, Snooze 1 min, Exit) |

### Registry Preferences
All settings are stored per-user in `HKEY_CURRENT_USER\Software\BarVitals` (`REG_DWORD`):

| Value | Default | Description |
|---|---:|---|
| `ShowTemp` | `1` | Show CPU & GPU temperature tile |
| `ShowDisk` | `1` | Show system drive (`SSD C:`) tile |
| `Compact` | `0` | Compact mode (`CPU` + `RAM` only) |
| `GlassPill` | `0` | Draw a subtle translucent glass pill behind all tiles |

---

## Architecture & Framework

BarVitals is engineered as a **single-file Win32/GDI+ application** ([`src/BarVitals.cs`](src/BarVitals.cs)) targeting the built-in Windows `.NET Framework 4.x` CLR. This gives instant native compilation (`csc.exe /target:winexe /optimize+`), a ~35 KB executable, and direct P/Invoke access to every low-level Windows telemetry and composition API without bundling external runtimes.

```mermaid
flowchart LR
    subgraph OS["Windows 11 Kernel & Shell"]
        TRAY["Shell_TrayWnd\n(Taskbar HWND)"]
        SYS["kernel32.dll\nGetSystemTimes / GlobalMemoryStatusEx"]
        NET["iphlpapi.dll\nGetIfEntry2 (MIB_IF_ROW2)"]
        PDH["pdh.dll\nACPI Thermal Zone"]
        CFG["cfgmgr32.dll\nDEVPKEY_Device_PowerData"]
        WDDM["gdi32.dll\nD3DKMTQueryAdapterInfo"]
    end

    subgraph BV["BarVitals.exe (EcoQoS + BelowNormal)"]
        POLL["Adaptive Timer\n2s idle / 1s hover\n(Thermal: 4s idle)"]
        GUARD{"dGPU in D0?"}
        DIFF["Render-Key\nDirty Check"]
        DIB["Persistent 32bpp\nCreateDIBSection + GDI+"]
        ULW["UpdateLayeredWindow\n(WS_EX_LAYERED | NOACTIVATE)"]
        TIP["Lazy Hover\nOwnerDraw Tooltip"]
    end

    SYS --> POLL
    NET --> POLL
    PDH --> POLL
    CFG --> GUARD
    GUARD -- "Yes (Active D0)" --> WDDM
    GUARD -- "No (Sleeping D3)" --> POLL
    WDDM --> POLL
    POLL --> DIFF
    DIFF -- "Changed" --> DIB
    DIB --> ULW
    TRAY -. "GWLP_HWNDPARENT\n(Atomic Z-Order)" .-> ULW
    POLL -. "Hover Only" .-> TIP
```

### 1. Zero-Flicker Taskbar Ownership
Unowned `TopMost` windows flicker whenever the user clicks the taskbar because Windows raises `Shell_TrayWnd` to the top of the topmost Z-order band.
- BarVitals binds its window owner directly to `Shell_TrayWnd` via **`SetWindowLongPtr(hWnd, GWLP_HWNDPARENT, Shell_TrayWnd)`**. The Windows window manager then atomically guarantees that BarVitals stays strictly above the taskbar across clicks, focus switches, and window open/close events — **without DLL injection and without attaching input queues to `explorer.exe`**.
- Registers the `"TaskbarCreated"` window message (`RegisterWindowMessage`) to seamlessly re-bind if `explorer.exe` restarts.
- Intercepts `WM_ERASEBKGND` (no-op) and `WM_MOUSEACTIVATE` (`MA_NOACTIVATE`) combined with `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED` so clicking or hovering never steals keyboard focus from your active editor or game.

### 2. True Per-Pixel Alpha Compositing
- Renders onto a **persistent top-down 32bpp premultiplied ARGB `CreateDIBSection`** allocated once per resize (zero bitmap allocations per tick).
- Pushes frames with **`UpdateLayeredWindow` (`ULW_ALPHA`)**, avoiding GDI `Region` jagged edges and eliminating DWM floating-card borders/shadows.
- Paints an invisible `alpha = 1/255` hit-test surface across the bar so mouse hover and right-click never fall through transparent gaps between tiles.
- Uses `TextRenderingHint.AntiAliasGridFit` (never ClearType on transparent ARGB surfaces, avoiding color-fringe alpha artifacts).

### 3. Native Telemetry & Win32 API Map

| Metric | Windows API / DLL | Why This API? |
|---|---|---|
| **CPU Usage** | `kernel32.dll` — `GetSystemTimes` | Direct kernel time deltas, zero allocations |
| **RAM Usage** | `kernel32.dll` — `GlobalMemoryStatusEx` | Single syscall for physical % + GB |
| **Network ↓ / ↑** | `iphlpapi.dll` — `GetIfEntry2` (`MIB_IF_ROW2`, x64 offsets `1208`/`1280`) | Zero-allocation per-adapter byte counters; filters physical Wi-Fi/Ethernet only so VPN tunnels & WSL `vEthernet` aren't double-counted |
| **CPU / ACPI Temp** | `pdh.dll` — `PdhExpandWildCardPathW` + `PdhAddEnglishCounter` + `PdhCollectQueryData` | Reads `\Thermal Zone Information(*)\High Precision Temperature` without admin rights, kernel drivers, or WMI |
| **GPU Temp** | `gdi32.dll` — `D3DKMTEnumAdapters2`, `D3DKMTOpenAdapterFromLuid`, `D3DKMTQueryAdapterInfo` (`KMTQAITYPE_ADAPTERPERFDATA = 62`) | Exact official WDDM kernel API used by Windows Task Manager (~24 µs/read, zero NVML/NVAPI DLL dependency) |
| **dGPU Sleep Guard** | `cfgmgr32.dll` — `CM_Get_Device_ID_ListW`, `CM_Locate_DevNodeW`, `CM_Get_DevNode_PropertyW` (`DEVPKEY_Device_PowerData`) | Pure in-memory kernel query of PCI `D0` vs `D3` power state — **never wakes a sleeping Optimus/hybrid GPU** |
| **Taskbar & Start Position** | `user32.dll` — `FindWindow("Shell_TrayWnd")`, `EnumChildWindows` (`"Start"`), `GetDpiForWindow` | Eliminates heavy WPF `UIAutomationClient` (~25+ MB savings) |
| **Fullscreen Detection** | `shell32.dll` — `SHQueryUserNotificationState` + non-shell borderless window rect check | Reliably detects D3D fullscreen games & presentation mode without false hides on shell popups |
| **Power Efficiency** | `kernel32.dll` — `SetProcessInformation(ProcessPowerThrottling)` + `BelowNormal` | Enables Windows 11 **EcoQoS** so BarVitals runs on Intel E-cores with minimal power draw |

### 4. Zero-dGPU-Wake Protection (Optimus / Switchable Graphics)
Polling `nvml.dll`, `nvapi64.dll`, or holding an open `D3DKMT` handle on laptops with hybrid graphics (e.g., Intel UHD + NVIDIA RTX) can prevent the discrete GPU from entering `D3cold` sleep, adding 5–15 W of unnecessary idle power draw.

BarVitals avoids this completely:
1. At startup (and display/resume events), it caches the discrete GPU's WDDM `LUID` and its PnP `devInst` via `cfgmgr32.dll` (zero WMI).
2. On every thermal poll (every 4 seconds idle), it first checks `CM_Get_DevNode_PropertyW(DEVPKEY_Device_PowerData)` into a reused 128-byte buffer.
3. If `PD_MostRecentPowerState != PowerDeviceD0` (the GPU is in `D3` sleep), BarVitals **skips `D3DKMT` completely** and displays `—` on the GPU line.
4. Only when the GPU is already awake (`D0`) does it call `D3DKMTOpenAdapterFromLuid` → `D3DKMTQueryAdapterInfo` → **`D3DKMTCloseAdapter` immediately**, ensuring BarVitals never holds an open handle that could block sleep transitions.

### 5. Efficiency & Verified Benchmarks
- **Dirty-frame skipping:** Computes a render signature key before every paint; if metrics, hover state, theme, and bounds are unchanged, **zero GDI+ drawing and zero `UpdateLayeredWindow` calls** occur.
- **Session & power awareness:** Automatically stops the polling timer on `SessionLock`, `ConsoleDisconnect`, and `PowerModes.Suspend`, and resumes cleanly on unlock/wake.
- **Lazy hover diagnostics:** `Process.GetProcesses()` (for Top-3 RAM apps) and `DriveInfo.GetDrives()` (for secondary drives) execute **only while hovering** and are cached for 4 seconds.

Measured on **Windows 11 Pro (Build 26300), Intel Core i5-13420H + RTX 4050 Laptop GPU, 1920×1080 @ 125% DPI**:

| Metric | Measured Result |
|---|---|
| **Idle CPU Usage** | **~0.02%** total CPU (`15.6 ms` across 6s on E-cores via EcoQoS) |
| **Idle Working Set** | **< 1 MB – 3 MB** (after initial working-set trim) |
| **Private Commit (.NET 4.x CLR)** | **~27–29 MB** |
| **GPU Temp Poll Latency** | **~24 µs** (`D3DKMTQueryAdapterInfo`) |
| **Z-Order Stress Test** | **0 flickers / 0 Z-order drops** across 15 forced taskbar focus cycles |
| **Binary Size** | **~36 KB** (`BarVitals.exe`) |

---

## Design Tradeoffs & Security

- **Why ACPI Thermal Zone instead of per-core MSR CPU temperatures?**
  Reading Intel/AMD per-core MSRs on Windows requires loading a signed kernel-mode driver (e.g., `WinRing0` or `PawnIO`) and running elevated. `WinRing0` is widely flagged by Windows Defender / anti-cheat engines due to privilege-escalation risks. BarVitals intentionally uses Windows' built-in `PDH Thermal Zone Information` so it runs as a **standard user with zero drivers and zero UAC prompts**. Note that on desktop motherboards that do not expose an ACPI thermal zone to Windows, the CPU temperature will gracefully display `--` while GPU temperature continues working normally.
- **Why no `explorer.exe` injection?**
  Injecting a shell extension or taskbar band DLL into `explorer.exe` can crash the shell or break after cumulative Windows 11 updates. BarVitals runs in an isolated process; if you exit it, nothing in Windows Shell is modified.
- **No network calls & no telemetry:** BarVitals never opens sockets, makes HTTP requests, or phones home.

---

## Project Structure

```text
BarVitals/
├── src/
│   └── BarVitals.cs       # Complete single-file application source
├── assets/
│   └── preview.png        # Taskbar preview screenshot
├── build.ps1              # Standalone zero-SDK build script (csc.exe)
├── install.ps1            # Build + install to %LOCALAPPDATA% + Start Menu + Auto-Start
├── uninstall.ps1          # Clean removal script
├── LICENSE                # MIT License
└── README.md              # Architecture & usage documentation
```

---

## Contributing

Contributions, bug reports, and ideas are welcome! Because BarVitals is designed around **minimalism, zero dependencies, and zero UAC**, please keep pull requests focused, clean, and free of third-party NuGet packages or kernel driver dependencies.

## License

Released under the [MIT License](LICENSE).
