# BarVitals v1.0 → v2.0: Architecture Migration & Efficiency Study

This document records the empirical profiling, engineering tradeoffs, and architectural evolution behind rewriting **BarVitals** from **C# / .NET Framework 4.x + WinForms + GDI+ (`v1.0.0`)** to **Native Rust + Win32 + DirectWrite + Pure-Rust Sub-Pixel SDF (`v2.0.x`)**.

---

## 1. Why Migrate? (Empirical Profiling of v1.0.0)

`BarVitals v1.0.0` proved the core concept: a zero-flicker, zero-admin, zero-driver taskbar monitor built as a single 50 KB C# file that compiled with Windows' built-in `csc.exe`.

However, live process profiling on **Windows 11 Pro (Build 26300, Intel Core i5-13420H, 16 GB RAM, RTX 4050 Laptop GPU, 1920×1080 @ 125% DPI)** revealed a fundamental inefficiency: even though ~90% of BarVitals' logic already called Win32 APIs directly via P/Invoke (`user32`, `gdi32`, `pdh`, `iphlpapi`, `cfgmgr32`), hosting it on .NET Framework 4.x + WinForms carried a heavy fixed runtime tax:

| Largest Mapped Modules in `v1.0.0` (`BarVitals.exe` = `50 KB`) | Mapped Image Size | Purpose |
|---|---:|---|
| `mscorlib.ni.dll` | `22.9 MB` | .NET CLR base class library |
| `System.Windows.Forms.ni.dll` | `17.4 MB` | WinForms UI wrapper |
| `System.ni.dll` | `12.8 MB` | .NET networking / diagnostics |
| `System.Core.ni.dll` | `10.7 MB` | .NET LINQ / core runtime |
| `clr.dll` | `9.9 MB` | JIT compiler & Garbage Collector |
| `System.Xml.ni.dll` | `8.9 MB` | Loaded transitively *(unused by BarVitals!)* |

**Live `v1.0.0` footprint:**
- **Private Bytes (Committed RAM):** `35.86 MB`
- **Working Set:** `49.07 MB`
- **OS Threads:** `12` (despite being a single-threaded UI widget)
- **OS Handles:** `447`
- **Loaded DLLs:** `92`
- **Idle CPU:** `~0.043%` (`15.6 ms` / 3s)

For a background shell utility designed to stay resident 24/7, paying ~33 MB of private RAM and 10+ runtime threads strictly to wrap native Win32 calls left massive efficiency on the table.

---

## 2. Language & Framework Decision Matrix

We evaluated six architectural candidates against five strict requirements for a Windows 11 taskbar utility: **(1) minimal private RAM**, **(2) near-zero CPU & battery wakeups**, **(3) zero risk of waking a sleeping Optimus dGPU**, **(4) 24/7 memory safety**, and **(5) clean open-source build & contribution workflow**.

| Stack | Private RAM | Threads | Binary Size | Cold Start | Memory Safety | Verdict |
|---|---:|---:|---:|---:|---|---|
| **WinUI 3 / Tauri / WebView2 / Electron** | `65–200+ MB` | `15–35` | `15–120 MB` | `400–1200 ms` | High | **Rejected** — unacceptable footprint for a taskbar widget |
| **C# (.NET 4.x + WinForms)** *(v1.0.0)* | `35.9 MB` | `12` | `50 KB` *(+ .NET 4.8)* | `~220 ms` | High | **Legacy baseline** — preserved in tag [`v1.0.0`](../README.md) |
| **C# (.NET 10 NativeAOT + Win32)** | `6–12 MB` | `3–5` | `2.5–4 MB` | `~35 ms` | High | **Good interim**, but still carries GC runtime & larger binary |
| **Go + Win32** | `8–15 MB` | `5–8` | `3–6 MB` | `~25 ms` | High | **Rejected** — Go runtime/GC adds overhead with no Win32 advantage |
| **C++20 + Pure Win32** | `~2–6 MB` | `~5–6` | `~180–280 KB` | `~8 ms` | Manual (RAII) | **Runner-up** — smallest binary, higher manual memory risk & CMake/MSVC friction |
| **Zig + Pure Win32** | `~2–5 MB` | `~5–6` | `~150–250 KB` | `~7 ms` | Medium-High | **Promising**, but pre-1.0 stdlib churn & smaller Windows OSS ecosystem |
| **Rust + Win32 (`windows` crate)** ★ | **`~6.3 MB` idle** *(2.8 MB WS)* | **`6`** | **`329 KB`** | **`~10 ms`** | **Compile-time** | **Selected** — native C++ efficiency + memory safety + `cargo` + CI releases |

### Why Rust Won
1. **Zero GC, Zero Runtime, Native Footprint:** Eliminates the entire CLR/WinForms stack while producing a self-contained **329 KB** native x64 binary (`opt-level = "s"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`).
2. **Isolated `unsafe` FFI Boundaries for 24/7 Stability:** Low-level `PDH`, `WDDM D3DKMT`, `CfgMgr32`, and `NtQuerySystemInformation` calls are isolated in dedicated modules while layout, formatting, state, and pixel rendering remain safe Rust.
3. **Open-Source Ergonomics:** Single-command `cargo build --release` plus automated GitHub Actions (`windows-latest`) publishing prebuilt `BarVitals.exe` + SHA256 checksums on every tagged release.

---

## 3. The Rendering Breakthrough: Why We Dropped Direct2D (`WARP`)

Our first Rust v2.0 prototype used `ID2D1DCRenderTarget` configured with `D2D1_RENDER_TARGET_TYPE_SOFTWARE` + DirectWrite. It looked great, cut Working Set from `49.1 MB` to `7.4 MB`, and cut Private Bytes from `35.9 MB` to `10.7 MB`.

**However, live DLL profiling caught a hidden cost:**
Even with `D2D1_RENDER_TARGET_TYPE_SOFTWARE`, Windows 11's `d2d1.dll` silently loads:
- `d2d1.dll` (`6.6 MB`)
- `D3D10Warp.dll` (`5.8 MB`) — Microsoft's multi-threaded software D3D11 rasterizer
- `d3d11.dll` (`2.4 MB`)
- `dxgi.dll` (`1.3 MB`)

`D3D10Warp.dll` spawned **6 extra worker threads** (keeping total thread count at `12`) and allocated **~4.4 MB** of extra private tile/shader buffers — solely to draw 5 tiny geometric shapes once per second!

### Our Solution: Pure-Rust Sub-Pixel SDF + DirectWrite-Only Glyphs (`src/canvas.rs`)
1. **Vector Geometry (Rings, Arcs, Rounded Plates, Thermometer, Arrows):** Rendered directly into the persistent 32bpp premultiplied `CreateDIBSection` using mathematically exact **2D Signed-Distance-Field (SDF)** anti-aliasing in pure Rust (~250 lines, zero COM allocations per frame).
2. **Typography (`Segoe UI Variable`):** Rendered via **`dwrite.dll` alone** through a custom `IDWriteTextRenderer` calling `IDWriteGlyphRunAnalysis::CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1)` and averaging the 3× horizontal subpixel mask into premultiplied alpha coverage.

**Result:** `d2d1.dll`, `D3D10Warp.dll`, `d3d11.dll`, `dxgi.dll`, and `gdiplus.dll` are **100% gone** (`0` loaded), threads dropped from `12 → 6`, idle Working Set dropped from `7.38 MB → 2.81 MB`, Private Bytes dropped from `10.74 MB → 6.34 MB`, and idle CPU dropped to **`0.000%` (`< 1 ms` over 4 seconds)** — with typography even sharper than `v1.0`!

---

## 4. OS-Level Efficiency Upgrades in v2.0.x

Beyond the language and renderer rewrite, v2.0 replaced polling loops with native Windows kernel event mechanisms:

| Mechanism | `v1.0.0` Approach | `v2.0.1` Native Approach | Benefit |
|---|---|---|---|
| **Tick Scheduling** | `WinForms.Timer` | `SetWaitableTimerEx` + **150 ms Timer Coalescing** | Aligns wakeups with OS kernel ticks to preserve CPU C-States |
| **Theme Detection** | Polled Registry every 12s | `RegNotifyChangeKeyValue` event handle | Instant Light/Dark switch with 0% polling |
| **Network/VPN Changes** | Managed `NetworkChange` + periodic refresh | `NotifyIpInterfaceChange` event handle | Native kernel notification on Wi-Fi / VPN switch |
| **Fullscreen Hiding** | Polled every 2s | `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` | Hides within milliseconds of launching games/videos |
| **Top 3 RAM Apps** | `.NET Process.GetProcesses()` (allocates managed objects & opens handles) | `NtQuerySystemInformation(SystemProcessInformation)` + reusable byte buffer (`read_unaligned`) | Single kernel syscall, ~10× faster, zero handle churn |
| **Dirty-Frame Skip** | String concatenation render key | Zero-allocation FNV-1a hash over stack/reusable buffers | Zero heap allocations on steady-state ticks |
| **Re-entrancy Hardening (`v2.0.1`)** | N/A | Message fast-path filter + `try_borrow_mut()` + deferred `WM_OPEN_MENU` | Immune to Win32 synchronous callback re-entrancy (`SetWindowPos`, `TrackPopupMenuEx`) |

---

## 5. Complete Measured Benchmark Comparison

All numbers below were measured directly on the same physical machine (**Windows 11 Pro Build 26300, Intel i5-13420H, 16 GB RAM, RTX 4050 Laptop GPU, 1920×1080 @ 125% DPI**):

| Metric | `v1.0.0` (C# / .NET 4.x + WinForms + GDI+) | `v2.0-proto` (Rust + Direct2D SW / WARP) | **`v2.0.1` Idle Steady-State** *(Rust + DirectWrite + SDF)* | **`v2.0.1` Post-Reboot & Post-Interaction** *(Auto-started + Active)* | Improvement (`v1.0 → v2.0.1`) |
|---|---:|---:|---:|---:|---:|
| **Working Set (RAM)** | `49.07 MB` | `7.38 MB` | **`2.81 MB`** | `30.55 MB` *(incl. shared shell DLLs)* | **-94.3% idle** |
| **Private Bytes (Exclusive RAM)** | `35.86 MB` | `10.74 MB` | **`6.34 MB`** | **`9.94 MB`** | **-72% to -82%** |
| **OS Threads** | `12` | `12` | **`6`** | **`7`** | **-42% to -50%** |
| **OS Handles** | `447` | `212` | **`173`** | `382` | **-15% to -61%** |
| **Loaded DLLs** | `92` | `43` | **`36`** | `67` *(0 heavy runtime/GPU DLLs)* | **-27% to -61%** |
| **Idle CPU (4s sample)** | `~0.043%` | `~0.033%` | **`0.000%` (`0 ms`)** | **`0.000%` (`0 ms`)** | **Sub-quantum (~0%)** |
| **Crash Events Since Reboot** | — | — | `0` | **`0`** | Verified under stress test |
| **Standalone Native EXE** | `50 KB` *(needs .NET 4.8)* | `325 KB` | **`329 KB`** | **`329 KB`** | Zero runtime dependencies |
| **dGPU Wakeups in D3** | `0` | `0` | **`0`** | **`0`** | Guaranteed via `CfgMgr32` |

---

## 6. Post-Reboot Verification Checklist (`v2.0.1`)

- ✅ **Auto-start after full Windows reboot:** Verified live (`BarVitals.exe` launched automatically on login via `HKCU\...\Run`, no UAC prompt).
- ✅ **Zero crashes & zero freezes:** `0` Application Error / WER events since reboot; passed rapid Z-order demotion (`SetWindowPos`), foreground focus switches (`EVENT_SYSTEM_FOREGROUND`), full hover/tooltip traversal, and right-click context menu stress tests.
- ✅ **Zero heavy runtime/graphics DLLs:** Verified `0` instances of `clr`, `mscor*`, `d2d1`, `D3D10Warp`, `d3d11`, `dxgi`, or `gdiplus` loaded in process.
- ✅ **CI/CD Verified:** All GitHub Actions builds on `windows-latest` passed cleanly with prebuilt `BarVitals.exe` and `SHA256` checksums published on GitHub Releases.
