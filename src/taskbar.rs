use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, ShellExecuteW, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, EnumChildWindows, FindWindowExW, FindWindowW,
    GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenuEx, GWLP_HWNDPARENT, GWL_STYLE,
    GW_HWNDPREV, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MONITORINFOF_PRIMARY, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LAYOUTRTL, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
};

use crate::config::{read_taskbar_left_aligned, to_wide, AppConfig, BarPosition, MonitorMode};
use crate::render::{ActiveTile, TileKind};

pub const CMD_TASKMGR: u32 = 1001;
pub const CMD_RESMON: u32 = 1002;
pub const CMD_NETWORK: u32 = 1003;
pub const CMD_STORAGE: u32 = 1004;
pub const CMD_SHOW_TEMP: u32 = 1005;
pub const CMD_SHOW_DISK: u32 = 1006;
pub const CMD_COMPACT: u32 = 1007;
pub const CMD_GLASS: u32 = 1008;
pub const CMD_AUTOSTART: u32 = 1009;
pub const CMD_SNOOZE: u32 = 1010;
pub const CMD_EXIT: u32 = 1011;

pub const CMD_POS_AUTO: u32 = 1020;
pub const CMD_POS_LEFT: u32 = 1021;
pub const CMD_POS_RIGHT: u32 = 1022;

pub const CMD_MON_PRIMARY: u32 = 1030;
pub const CMD_MON_FOLLOW: u32 = 1031;
pub const CMD_MON_SPECIFIC_BASE: u32 = 1100;

#[derive(Clone)]
pub struct TaskbarInfo {
    pub hwnd: HWND,
    pub monitor: HMONITOR,
    pub rect: RECT,
    pub monitor_rect: RECT,
    pub is_primary: bool,
    pub device_name: String,
}

#[derive(Clone, Copy)]
pub enum ResolvedPlacement {
    /// Anchor bar's left edge at `anchor_x` with available width `room_dip`.
    LeftAligned { anchor_x: i32, room_dip: i32 },
    /// Anchor bar's right edge at `anchor_x` (`px_left = anchor_x - px_w`) with available width `room_dip`.
    RightAligned { anchor_x: i32, room_dip: i32 },
}

impl ResolvedPlacement {
    pub fn room_dip(self) -> i32 {
        match self {
            Self::LeftAligned { room_dip, .. } | Self::RightAligned { room_dip, .. } => room_dip,
        }
    }

    pub fn compute_px_left(self, px_w: i32) -> i32 {
        match self {
            Self::LeftAligned { anchor_x, .. } => anchor_x,
            Self::RightAligned { anchor_x, .. } => anchor_x - px_w,
        }
    }
}

fn inspect_taskbar_hwnd(hwnd: HWND, default_primary: bool) -> Option<TaskbarInfo> {
    if hwnd.is_invalid() {
        return None;
    }
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let ok = GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut MONITORINFO).as_bool();
        let (monitor_rect, is_primary, device_name) = if ok {
            let end = mi
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.szDevice.len());
            let name = String::from_utf16_lossy(&mi.szDevice[..end]);
            let prim = (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0 || default_primary;
            (mi.monitorInfo.rcMonitor, prim, name)
        } else {
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
                default_primary,
                if default_primary {
                    "\\\\.\\DISPLAY1".to_string()
                } else {
                    String::new()
                },
            )
        };
        Some(TaskbarInfo {
            hwnd,
            monitor: hmon,
            rect,
            monitor_rect,
            is_primary,
            device_name,
        })
    }
}

/// Enumerates the primary Windows taskbar (`Shell_TrayWnd`) plus all secondary monitor
/// taskbars (`Shell_SecondaryTrayWnd`), sorted with the primary display first and
/// secondary displays ordered left-to-right.
pub fn enumerate_taskbars() -> Vec<TaskbarInfo> {
    let mut list = Vec::with_capacity(4);
    unsafe {
        let primary_cls = to_wide("Shell_TrayWnd");
        if let Ok(primary) = FindWindowW(PCWSTR(primary_cls.as_ptr()), PCWSTR::null()) {
            if let Some(info) = inspect_taskbar_hwnd(primary, true) {
                list.push(info);
            }
        }

        let sec_cls = to_wide("Shell_SecondaryTrayWnd");
        let mut prev = HWND::default();
        for _ in 0..16 {
            let next = match FindWindowExW(
                HWND::default(),
                prev,
                PCWSTR(sec_cls.as_ptr()),
                PCWSTR::null(),
            ) {
                Ok(h) if !h.is_invalid() => h,
                _ => break,
            };
            if let Some(info) = inspect_taskbar_hwnd(next, false) {
                if !list.iter().any(|existing| existing.hwnd == info.hwnd) {
                    list.push(info);
                }
            }
            prev = next;
        }
    }

    list.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.monitor_rect.left.cmp(&b.monitor_rect.left))
            .then_with(|| a.monitor_rect.top.cmp(&b.monitor_rect.top))
    });
    list
}

fn is_shell_chrome_class(name: &str) -> bool {
    matches!(
        name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "Windows.UI.Input.InputSite.WindowClass"
            | "Windows.UI.Composition.DesktopWindowContentBridge"
            | "NotifyIconOverflowWindow"
            | "XamlExplorerHostIslandWindow"
            | "Xaml_WindowedPopupClass"
            | "MultitaskingViewFrame"
            | "Shell_InputSwitchTopLevelWindow"
            | "Shell_LightDismissOverlay"
            | "ForegroundStaging"
            | "ApplicationManager_DesktopShellWindow"
            | "TaskSwitcherWnd"
            | "TaskListThumbnailWnd"
            | "EdgeUiInputTopWndClass"
            | "NativeHWNDHost"
            | "DesktopBackgroundClass"
            | "Dwm"
            | "BarVitalsMainWnd"
            | "BarVitalsTipWnd"
    )
}

/// Selects the taskbar that BarVitals should attach to based on the configured MonitorMode.
pub fn select_target_taskbar(
    cfg: &AppConfig,
    self_hwnd: HWND,
    last_tray: HWND,
) -> Option<TaskbarInfo> {
    let taskbars = enumerate_taskbars();
    if taskbars.is_empty() {
        return None;
    }

    match cfg.monitor_mode {
        MonitorMode::Primary => taskbars
            .iter()
            .find(|t| t.is_primary)
            .or_else(|| taskbars.first())
            .cloned(),
        MonitorMode::Specific => {
            if !cfg.monitor_device.is_empty() {
                if let Some(tb) = taskbars
                    .iter()
                    .find(|t| t.device_name.eq_ignore_ascii_case(&cfg.monitor_device))
                {
                    return Some(tb.clone());
                }
            }
            taskbars
                .iter()
                .find(|t| t.is_primary)
                .or_else(|| taskbars.first())
                .cloned()
        }
        MonitorMode::FollowActive => {
            if taskbars.len() == 1 {
                return Some(taskbars[0].clone());
            }
            unsafe {
                let fg = GetForegroundWindow();
                if !fg.is_invalid()
                    && fg != self_hwnd
                    && IsWindowVisible(fg).as_bool()
                    && !IsIconic(fg).as_bool()
                {
                    let mut cls = [0u16; 64];
                    let len = GetClassNameW(fg, &mut cls) as usize;
                    let name = String::from_utf16_lossy(&cls[..len]);
                    if !is_shell_chrome_class(&name) {
                        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
                        if let Some(tb) = taskbars
                            .iter()
                            .find(|t| t.monitor == fg_mon && IsWindowVisible(t.hwnd).as_bool())
                        {
                            return Some(tb.clone());
                        }
                    }
                }
            }
            // Keep current display when user clicks desktop/taskbar so bar does not jump unexpectedly
            if !last_tray.is_invalid() {
                if let Some(tb) = taskbars.iter().find(|t| t.hwnd == last_tray) {
                    return Some(tb.clone());
                }
            }
            taskbars
                .iter()
                .find(|t| t.is_primary)
                .or_else(|| taskbars.first())
                .cloned()
        }
    }
}

pub fn bind_owner(hwnd: HWND, tray: HWND, bound_tray: &mut HWND) {
    if hwnd.is_invalid() || tray.is_invalid() {
        return;
    }
    unsafe {
        let cur = GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT);
        if *bound_tray == tray && cur == tray.0 as isize {
            return;
        }
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, tray.0 as isize);
        *bound_tray = tray;
    }
}

pub fn monitor_bounds_for(hwnd: HWND) -> RECT {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

struct TrayLayoutProbe {
    bar: RECT,
    start: Option<RECT>,
    start_hwnd: HWND,
    rebar: Option<RECT>,
    notify: Option<RECT>,
}

fn rect_valid_inside(r: &RECT, bar: &RECT) -> bool {
    r.right > r.left
        && r.bottom > r.top
        && r.left >= bar.left - 8
        && r.right <= bar.right + 8
}

unsafe extern "system" fn enum_tray_children(h: HWND, lparam: LPARAM) -> BOOL {
    let st = &mut *(lparam.0 as *mut TrayLayoutProbe);
    let mut cls = [0u16; 64];
    let len = GetClassNameW(h, &mut cls) as usize;
    if len == 0 {
        return BOOL(1);
    }
    let name = String::from_utf16_lossy(&cls[..len]);
    let mut r = RECT::default();
    if GetWindowRect(h, &mut r).is_err() || !rect_valid_inside(&r, &st.bar) {
        return BOOL(1);
    }

    match name.as_str() {
        "Start" => {
            st.start = Some(r);
            st.start_hwnd = h;
        }
        "ReBarWindow32" | "MSTaskSwWClass" | "MSTaskListWClass" => {
            // Keep the widest valid task-list/rebar span
            let replace = match st.rebar {
                Some(prev) => (r.right - r.left) > (prev.right - prev.left),
                None => true,
            };
            if replace {
                st.rebar = Some(r);
            }
        }
        "TrayNotifyWnd" | "ClockButton" => {
            let replace = match st.notify {
                Some(prev) => (r.right - r.left) > (prev.right - prev.left),
                None => true,
            };
            if replace {
                st.notify = Some(r);
            }
        }
        _ => {}
    }
    BOOL(1)
}

/// Measures available empty taskbar zones (Left side and Right side near clock/system tray)
/// and resolves the best placement for centered, left-aligned, RTL, and secondary taskbars.
pub fn resolve_placement(
    tb: &TaskbarInfo,
    scale: f32,
    pos_pref: BarPosition,
    cached_start: &mut HWND,
) -> ResolvedPlacement {
    let bar = tb.rect;
    let bar_w = (bar.right - bar.left).max(1);
    let bar_mid = bar.left + bar_w / 2;
    let pad = (8.0 * scale).round() as i32;
    let gap = (10.0 * scale).round() as i32;

    let mut probe = TrayLayoutProbe {
        bar,
        start: None,
        start_hwnd: HWND::default(),
        rebar: None,
        notify: None,
    };

    unsafe {
        let _ = EnumChildWindows(
            tb.hwnd,
            Some(enum_tray_children),
            LPARAM(&mut probe as *mut TrayLayoutProbe as isize),
        );
    }

    if !probe.start_hwnd.is_invalid() {
        *cached_start = probe.start_hwnd;
    } else if !cached_start.is_invalid() && unsafe { IsWindow(*cached_start).as_bool() } {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(*cached_start, &mut r).is_ok() } && rect_valid_inside(&r, &bar) {
            probe.start = Some(r);
        }
    }

    // Determine occupied icons span [icons_left, icons_right]
    let left_aligned_pref = read_taskbar_left_aligned();
    let (icons_left, icons_right) = match (probe.start, probe.rebar) {
        (Some(s), Some(rb)) => (s.left.min(rb.left), s.right.max(rb.right)),
        (Some(s), None) => {
            // Secondary taskbars with few icons: leave conservative clearance after Start
            let est_right = (s.right + (64.0 * scale).round() as i32).min(bar.right);
            (s.left, est_right)
        }
        (None, Some(rb)) => {
            let est_left = (rb.left - (56.0 * scale).round() as i32).max(bar.left);
            (est_left, rb.right)
        }
        (None, None) => {
            if left_aligned_pref {
                (bar.left, bar.left + bar_w / 2)
            } else {
                (bar.left + bar_w / 3, bar.right - bar_w / 3)
            }
        }
    };

    // Detect system tray / clock position (supports both LTR right-side tray and RTL left-side tray)
    let notify_on_left = probe.notify.map(|n| n.right <= bar_mid).unwrap_or(false);
    let notify_on_right = probe.notify.map(|n| n.left >= bar_mid).unwrap_or(false);

    // 1. Left Zone
    let left_start = if notify_on_left {
        probe.notify.unwrap().right + pad
    } else {
        bar.left + pad
    };
    let left_end = icons_left - gap;
    let left_room_dip = (((left_end - left_start) as f32) / scale).floor() as i32;

    // 2. Right Zone (Near Clock / System Tray)
    let right_start = icons_right + gap;
    let right_end = if notify_on_right {
        probe.notify.unwrap().left - pad
    } else if !tb.is_primary {
        // Windows 11 secondary taskbars draw a compact clock on the far right inside XAML
        bar.right - (96.0 * scale).round() as i32
    } else {
        bar.right - pad
    };
    let right_room_dip = (((right_end - right_start) as f32) / scale).floor() as i32;

    let left_choice = ResolvedPlacement::LeftAligned {
        anchor_x: left_start,
        room_dip: left_room_dip.max(0),
    };
    let right_choice = ResolvedPlacement::RightAligned {
        anchor_x: right_end,
        room_dip: right_room_dip.max(0),
    };

    match pos_pref {
        BarPosition::Left => left_choice,
        BarPosition::Right => right_choice,
        BarPosition::Auto => {
            // Centered taskbar: use Left Zone whenever it fits at least the compact pair (154 DIP).
            // Left-aligned taskbar or crowded left side (< 154 DIP): automatically fall back to
            // the Right Zone adjacent to the system tray / clock!
            if left_room_dip >= 154 {
                left_choice
            } else if right_room_dip >= 154 {
                right_choice
            } else if right_room_dip > left_room_dip {
                right_choice
            } else {
                left_choice
            }
        }
    }
}

pub fn is_true_fullscreen(tray: HWND, tray_monitor: HMONITOR, screen: &RECT) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid()
            || fg == tray
            || !IsWindowVisible(fg).as_bool()
            || IsIconic(fg).as_bool()
        {
            return false;
        }

        let fg_on_same_monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == tray_monitor;
        if !fg_on_same_monitor {
            return false;
        }

        let mut cls = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls) as usize;
        let name = String::from_utf16_lossy(&cls[..len]);
        if is_shell_chrome_class(&name) {
            return false;
        }

        // Never treat explorer.exe shell chrome / touchpad gesture overlays as fullscreen apps
        // (allow CabinetWClass only so F11 File Explorer still behaves normally).
        let mut tray_pid: u32 = 0;
        let mut fg_pid: u32 = 0;
        GetWindowThreadProcessId(tray, Some(&mut tray_pid));
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if tray_pid != 0 && fg_pid == tray_pid && name != "CabinetWClass" {
            return false;
        }

        // Only honor D3D fullscreen / presentation mode (NOT QUNS_BUSY, which fires transiently
        // during Windows 11 touchpad gestures, Show Desktop, and Virtual Desktop switches).
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE {
                return true;
            }
        }

        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() {
            return false;
        }
        let covers_all = fg_rect.left <= screen.left
            && fg_rect.top <= screen.top
            && fg_rect.right >= screen.right
            && fg_rect.bottom >= screen.bottom;
        if !covers_all {
            return false;
        }

        // If Shell_TrayWnd is still above fg in Z-order, the taskbar is NOT obscured by fg
        // (e.g. borderless desktop/shell overlays or gesture windows).
        if is_above_window(tray, fg) {
            return false;
        }

        let style = GetWindowLongPtrW(fg, GWL_STYLE);
        let has_caption = (style & 0x00C0_0000) == 0x00C0_0000;
        !has_caption
    }
}

pub fn is_above_window(hwnd: HWND, target: HWND) -> bool {
    if hwnd.is_invalid() || target.is_invalid() {
        return false;
    }
    unsafe {
        let mut cur = GetWindow(target, GW_HWNDPREV).unwrap_or_default();
        for _ in 0..64 {
            if cur.is_invalid() {
                break;
            }
            if cur == hwnd {
                return true;
            }
            cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        }
    }
    false
}

fn push_tile(out: &mut [ActiveTile; 5], count: &mut usize, x: &mut f32, kind: TileKind, w: f32) {
    if *count > 0 {
        *x += 2.0;
    }
    out[*count] = ActiveTile { kind, x: *x, w };
    *count += 1;
    *x += w;
}

pub fn compute_layout(
    room_dip: i32,
    cfg: &AppConfig,
    has_temp_sensor: bool,
    out: &mut [ActiveTile; 5],
) -> (usize, i32) {
    if room_dip < 154 {
        return (0, 0);
    }

    let mut count = 0usize;
    let mut x = 0.0f32;

    push_tile(out, &mut count, &mut x, TileKind::Cpu, 76.0);
    push_tile(out, &mut count, &mut x, TileKind::Ram, 76.0);

    if !cfg.compact {
        let room = room_dip as f32;
        if cfg.show_temp && has_temp_sensor && (x + 2.0 + 84.0) <= room {
            push_tile(out, &mut count, &mut x, TileKind::Temp, 84.0);
        }
        if (x + 2.0 + 92.0) <= room {
            push_tile(out, &mut count, &mut x, TileKind::Net, 92.0);
        }
        if cfg.show_disk && (x + 2.0 + 84.0) <= room {
            push_tile(out, &mut count, &mut x, TileKind::Disk, 84.0);
        }
    }

    (count, x.ceil() as i32)
}

pub struct MenuResult {
    pub cmd: u32,
    pub selected_device: Option<String>,
}

pub fn show_context_menu(hwnd: HWND, pt: POINT, cfg: &AppConfig) -> MenuResult {
    let ar = cfg.arabic_ui;
    let drv_b = cfg.sys_drive_label_str();
    let drv = std::str::from_utf8(&drv_b).unwrap_or("C:");
    let taskbars = enumerate_taskbars();

    unsafe {
        let hmenu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => {
                return MenuResult {
                    cmd: 0,
                    selected_device: None,
                }
            }
        };

        let add = |menu, id: u32, text: &str, checked: Option<bool>| {
            let w = to_wide(text);
            let mut flags = MF_STRING;
            if let Some(ch) = checked {
                flags |= if ch { MF_CHECKED } else { MF_UNCHECKED };
            }
            let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
        };

        add(
            hmenu,
            CMD_TASKMGR,
            if ar { "فتح إدارة المهام" } else { "Open Task Manager" },
            None,
        );
        add(
            hmenu,
            CMD_RESMON,
            if ar { "مراقب الموارد" } else { "Resource Monitor" },
            None,
        );
        add(
            hmenu,
            CMD_NETWORK,
            if ar { "إعدادات الشبكة" } else { "Network Settings" },
            None,
        );
        add(
            hmenu,
            CMD_STORAGE,
            if ar { "إعدادات التخزين" } else { "Storage Settings" },
            None,
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

        add(
            hmenu,
            CMD_SHOW_TEMP,
            if ar {
                "عرض الحرارة (CPU / GPU)"
            } else {
                "Show Temperatures (CPU / GPU)"
            },
            Some(cfg.show_temp),
        );
        let disk_txt = if ar {
            format!("عرض مساحة القرص {}", drv)
        } else {
            format!("Show System Drive ({})", drv)
        };
        add(hmenu, CMD_SHOW_DISK, &disk_txt, Some(cfg.show_disk));
        add(
            hmenu,
            CMD_COMPACT,
            if ar {
                "وضع مختصر (CPU و RAM فقط)"
            } else {
                "Compact Mode (CPU & RAM only)"
            },
            Some(cfg.compact),
        );
        add(
            hmenu,
            CMD_GLASS,
            if ar {
                "خلفية زجاجية خفيفة"
            } else {
                "Subtle Glass Pill Background"
            },
            Some(cfg.glass_pill),
        );

        // Position submenu (Auto / Left / Right near clock)
        if let Ok(pos_menu) = CreatePopupMenu() {
            add(
                pos_menu,
                CMD_POS_AUTO,
                if ar {
                    "تلقائي (يتكيّف مع محاذاة الشريط)"
                } else {
                    "Auto (Adapts to Taskbar Alignment)"
                },
                Some(cfg.position == BarPosition::Auto),
            );
            add(
                pos_menu,
                CMD_POS_LEFT,
                if ar { "اليسار" } else { "Left Side" },
                Some(cfg.position == BarPosition::Left),
            );
            add(
                pos_menu,
                CMD_POS_RIGHT,
                if ar {
                    "اليمين (بجوار الساعة)"
                } else {
                    "Right Side (Near Clock)"
                },
                Some(cfg.position == BarPosition::Right),
            );
            let pos_title = to_wide(if ar { "موضع الشريط" } else { "Taskbar Position" });
            let _ = AppendMenuW(
                hmenu,
                MF_POPUP,
                pos_menu.0 as usize,
                PCWSTR(pos_title.as_ptr()),
            );
        }

        // Display / Multi-monitor submenu
        if let Ok(mon_menu) = CreatePopupMenu() {
            add(
                mon_menu,
                CMD_MON_PRIMARY,
                if ar {
                    "الشاشة الرئيسية"
                } else {
                    "Primary Display"
                },
                Some(cfg.monitor_mode == MonitorMode::Primary),
            );
            add(
                mon_menu,
                CMD_MON_FOLLOW,
                if ar {
                    "متابعة النافذة النشطة"
                } else {
                    "Follow Active Window"
                },
                Some(cfg.monitor_mode == MonitorMode::FollowActive),
            );
            if !taskbars.is_empty() {
                let _ = AppendMenuW(mon_menu, MF_SEPARATOR, 0, PCWSTR::null());
                for (i, tb) in taskbars.iter().enumerate() {
                    let mw = tb.monitor_rect.right - tb.monitor_rect.left;
                    let mh = tb.monitor_rect.bottom - tb.monitor_rect.top;
                    let label = if ar {
                        if tb.is_primary {
                            format!("الشاشة {} (رئيسية • {}×{})", i + 1, mw, mh)
                        } else {
                            format!("الشاشة {} ({}×{})", i + 1, mw, mh)
                        }
                    } else if tb.is_primary {
                        format!("Display {} (Primary • {}×{})", i + 1, mw, mh)
                    } else {
                        format!("Display {} ({}×{})", i + 1, mw, mh)
                    };
                    let checked = cfg.monitor_mode == MonitorMode::Specific
                        && cfg.monitor_device.eq_ignore_ascii_case(&tb.device_name);
                    add(mon_menu, CMD_MON_SPECIFIC_BASE + i as u32, &label, Some(checked));
                }
            }
            let mon_title = to_wide(if ar { "الشاشة" } else { "Display" });
            let _ = AppendMenuW(
                hmenu,
                MF_POPUP,
                mon_menu.0 as usize,
                PCWSTR(mon_title.as_ptr()),
            );
        }

        add(
            hmenu,
            CMD_AUTOSTART,
            if ar {
                "تشغيل تلقائي عند بدء ويندوز"
            } else {
                "Start Automatically with Windows"
            },
            Some(cfg.auto_start),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        add(
            hmenu,
            CMD_SNOOZE,
            if ar { "إخفاء لمدة دقيقة" } else { "Hide for 1 Minute" },
            None,
        );
        add(hmenu, CMD_EXIT, if ar { "خروج" } else { "Exit" }, None);

        let _ = SetForegroundWindow(hwnd);
        let mut flags = (TPM_RETURNCMD
            | TPM_NONOTIFY
            | TPM_RIGHTBUTTON
            | TPM_BOTTOMALIGN
            | TPM_LEFTALIGN)
            .0;
        if ar {
            flags |= TPM_LAYOUTRTL.0;
        }
        let cmd = TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, hwnd, None).0 as u32;
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        // DestroyMenu recursively destroys all attached popup submenus
        let _ = DestroyMenu(hmenu);

        let selected_device = if cmd >= CMD_MON_SPECIFIC_BASE {
            let idx = (cmd - CMD_MON_SPECIFIC_BASE) as usize;
            taskbars.get(idx).map(|tb| tb.device_name.clone())
        } else {
            None
        };

        MenuResult {
            cmd,
            selected_device,
        }
    }
}

pub fn handle_tile_click(kind: TileKind) {
    match kind {
        TileKind::Cpu | TileKind::Ram | TileKind::Temp => shell_open("taskmgr.exe", None),
        TileKind::Net => shell_open("ms-settings:network-status", None),
        TileKind::Disk => {
            shell_open("explorer.exe", Some("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"))
        }
    }
}

pub fn shell_open(target: &str, args: Option<&str>) {
    let verb = to_wide("open");
    let file = to_wide(target);
    let params = args.map(to_wide);
    unsafe {
        let p_ptr = params
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let _ = ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            p_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
