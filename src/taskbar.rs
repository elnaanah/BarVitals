use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, ShellExecuteW, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, EnumChildWindows, FindWindowW, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow,
    IsWindowVisible, PostMessageW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenuEx,
    GWLP_HWNDPARENT, GWL_STYLE, GW_HWNDPREV, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LAYOUTRTL, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_NULL,
};

use crate::config::{to_wide, AppConfig};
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

pub fn find_tray() -> HWND {
    let cls = to_wide("Shell_TrayWnd");
    unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()).unwrap_or_default() }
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

struct StartSearch {
    start_left: i32,
    rebar_left: i32,
    found_start: HWND,
}

unsafe extern "system" fn enum_tray_children(h: HWND, lparam: LPARAM) -> BOOL {
    let st = &mut *(lparam.0 as *mut StartSearch);
    let mut cls = [0u16; 64];
    let len = GetClassNameW(h, &mut cls) as usize;
    if len == 0 {
        return BOOL(1);
    }
    let name = String::from_utf16_lossy(&cls[..len]);
    if name == "Start" {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && r.right > r.left {
            st.start_left = r.left;
            st.found_start = h;
            return BOOL(0);
        }
    } else if name == "ReBarWindow32" {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && r.right > r.left {
            st.rebar_left = r.left;
        }
    }
    BOOL(1)
}

pub fn measure_start_left(tray: HWND, bar: &RECT, scale: f32, cached_start: &mut HWND) -> i32 {
    unsafe {
        if !cached_start.is_invalid() && IsWindow(*cached_start).as_bool() {
            let mut r = RECT::default();
            if GetWindowRect(*cached_start, &mut r).is_ok() && r.right > r.left && r.left > bar.left
            {
                return r.left;
            }
        }

        let mut search = StartSearch {
            start_left: -1,
            rebar_left: -1,
            found_start: HWND::default(),
        };
        let _ = EnumChildWindows(
            tray,
            Some(enum_tray_children),
            LPARAM(&mut search as *mut StartSearch as isize),
        );
        if !search.found_start.is_invalid() {
            *cached_start = search.found_start;
        }
        if search.start_left > bar.left {
            return search.start_left;
        }
        if search.rebar_left > bar.left {
            return (search.rebar_left - (56.0 * scale).round() as i32).max(bar.left);
        }
        bar.left + (bar.right - bar.left) / 3
    }
}

pub fn is_true_fullscreen(tray: HWND, screen: &RECT) -> bool {
    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
            {
                return true;
            }
        }

        let fg = GetForegroundWindow();
        if fg.is_invalid()
            || fg == tray
            || !IsWindowVisible(fg).as_bool()
            || IsIconic(fg).as_bool()
        {
            return false;
        }

        let mut cls = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls) as usize;
        let name = String::from_utf16_lossy(&cls[..len]);
        if matches!(
            name.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "NotifyIconOverflowWindow"
                | "XamlExplorerHostIslandWindow"
                | "MultitaskingViewFrame"
                | "Shell_InputSwitchTopLevelWindow"
                | "ForegroundStaging"
        ) {
            return false;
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

pub fn show_context_menu(hwnd: HWND, pt: POINT, cfg: &AppConfig) -> u32 {
    let ar = cfg.arabic_ui;
    let drv_b = cfg.sys_drive_label_str();
    let drv = std::str::from_utf8(&drv_b).unwrap_or("C:");

    unsafe {
        let hmenu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return 0,
        };

        let add = |id: u32, text: &str, checked: Option<bool>| {
            let w = to_wide(text);
            let mut flags = MF_STRING;
            if let Some(ch) = checked {
                flags |= if ch { MF_CHECKED } else { MF_UNCHECKED };
            }
            let _ = AppendMenuW(hmenu, flags, id as usize, PCWSTR(w.as_ptr()));
        };

        add(
            CMD_TASKMGR,
            if ar { "فتح إدارة المهام" } else { "Open Task Manager" },
            None,
        );
        add(
            CMD_RESMON,
            if ar { "مراقب الموارد" } else { "Resource Monitor" },
            None,
        );
        add(
            CMD_NETWORK,
            if ar { "إعدادات الشبكة" } else { "Network Settings" },
            None,
        );
        add(
            CMD_STORAGE,
            if ar { "إعدادات التخزين" } else { "Storage Settings" },
            None,
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

        add(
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
        add(CMD_SHOW_DISK, &disk_txt, Some(cfg.show_disk));
        add(
            CMD_COMPACT,
            if ar {
                "وضع مختصر (CPU و RAM فقط)"
            } else {
                "Compact Mode (CPU & RAM only)"
            },
            Some(cfg.compact),
        );
        add(
            CMD_GLASS,
            if ar {
                "خلفية زجاجية خفيفة"
            } else {
                "Subtle Glass Pill Background"
            },
            Some(cfg.glass_pill),
        );
        add(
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
            CMD_SNOOZE,
            if ar { "إخفاء لمدة دقيقة" } else { "Hide for 1 Minute" },
            None,
        );
        add(CMD_EXIT, if ar { "خروج" } else { "Exit" }, None);

        let _ = SetForegroundWindow(hwnd);
        let mut flags = (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN).0;
        if ar {
            flags |= TPM_LAYOUTRTL.0;
        }
        let cmd = TrackPopupMenuEx(hmenu, flags, pt.x, pt.y, hwnd, None).0 as u32;
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);
        cmd
    }
}

pub fn handle_tile_click(kind: TileKind) {
    match kind {
        TileKind::Cpu | TileKind::Ram | TileKind::Temp => shell_open("taskmgr.exe", None),
        TileKind::Net => shell_open("ms-settings:network-status", None),
        TileKind::Disk => shell_open("explorer.exe", Some("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")),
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
