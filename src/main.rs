#![windows_subsystem = "windows"]

mod canvas;
mod config;
mod render;
mod taskbar;
mod telemetry;
mod gpu;
mod thermal;
mod tooltip;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, RECT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateMutexW, CreateWaitableTimerExW, GetCurrentProcess,
    SetPriorityClass, SetProcessInformation, SetProcessWorkingSetSize, SetWaitableTimerEx,
    BELOW_NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetParent,
    GetSystemMetrics, GetWindowRect, IsWindow, IsWindowVisible, LoadCursorW, LoadImageW,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetWindowPos, ShowWindow, TranslateMessage, EVENT_SYSTEM_DESKTOPSWITCH,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, HICON,
    HWND_TOP, IDC_ARROW, IMAGE_ICON, LR_DEFAULTCOLOR, MA_NOACTIVATE, MSG, MWMO_INPUTAVAILABLE,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PM_REMOVE, QS_ALLINPUT,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WINDOWPOS,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCDESTROY, WM_POWERBROADCAST, WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SHOWWINDOW,
    WM_WINDOWPOSCHANGING, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_POPUP, WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use config::{
    set_auto_start, to_wide, write_app_bool, write_app_dword, write_app_string, AppConfig,
    BarPosition, MonitorMode, ThemeWatcher,
};
use render::{ActiveTile, BarRenderer, RenderState};
use taskbar::{
    compute_layout, handle_tile_click, is_first_child, is_window_rtl, monitor_bounds_for,
    resolve_placement, select_target_taskbar, shell_open, show_context_menu, MenuResult,
    CMD_AUTOSTART, CMD_COMPACT, CMD_EXIT, CMD_GLASS, CMD_MON_FOLLOW, CMD_MON_PRIMARY,
    CMD_MON_SPECIFIC_BASE, CMD_NETWORK, CMD_POS_AUTO, CMD_POS_LEFT, CMD_POS_RIGHT, CMD_RESMON,
    CMD_SHOW_DISK, CMD_SHOW_GPU, CMD_SHOW_TEMP, CMD_SNOOZE, CMD_STORAGE, CMD_TASKMGR,
};
use telemetry::{NetWatcher, Telemetry};
use gpu::GpuMonitor;
use thermal::ThermalMonitor;
use tooltip::TooltipWindow;

const HOST_CLASS: &str = "BarVitalsHostWnd";
const MAIN_CLASS: &str = "BarVitalsMainWnd";
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED_AFTERPARENT: u32 = 0x02E3;
const WM_FOREGROUND_CHANGED: u32 = WM_APP + 1;
const WM_OPEN_MENU: u32 = WM_APP + 2;
const IDLE_INTERVAL_MS: i32 = 2000;
const HOVER_INTERVAL_MS: i32 = 1000;
const BAR_DIP_HEIGHT: f32 = 40.0;

static FG_EVENT_QUEUED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static APP: RefCell<Option<Box<AppState>>> = const { RefCell::new(None) };
    static HOST_HWND: RefCell<HWND> = RefCell::new(HWND::default());
    static ALLOW_HIDE: Cell<bool> = const { Cell::new(false) };
    static EXPECTED_RECT: Cell<(i32, i32, i32, i32)> = const { Cell::new((0, 0, 0, 0)) };
}

fn schedule_reconcile() {
    if !FG_EVENT_QUEUED.swap(true, Ordering::AcqRel) {
        HOST_HWND.with(|h| {
            let hwnd = *h.borrow();
            if !hwnd.is_invalid() {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_FOREGROUND_CHANGED, WPARAM(0), LPARAM(0));
                }
            } else {
                FG_EVENT_QUEUED.store(false, Ordering::Release);
            }
        });
    }
}

struct AppState {
    hinst: HINSTANCE,
    bar_hwnd: HWND,
    wm_taskbar_created: u32,
    timer: HANDLE,
    current_timer_ms: i32,

    cfg: AppConfig,
    telemetry: Telemetry,
    thermal: ThermalMonitor,
    gpu: GpuMonitor,
    renderer: BarRenderer,
    tooltip: TooltipWindow,

    bound_tray: HWND,
    cached_start: HWND,
    cached_notify: HWND,
    cached_screen: RECT,

    tiles: [ActiveTile; 6],
    tile_count: usize,
    total_dip_w: i32,

    scale: f32,
    // Screen coordinates (used for positioning the floating tooltip above the taskbar)
    px_left: i32,
    px_top: i32,
    // Parent-client coordinates inside Shell_TrayWnd / Shell_SecondaryTrayWnd
    rel_left: i32,
    rel_top: i32,
    px_w: i32,
    px_h: i32,

    visible: bool,
    tracking_mouse: bool,
    hovered_tile: i32,
    pressed_tile: i32,
    hover_since: Option<Instant>,
    menu_open: bool,

    sample_ticks: u64,
    trimmed_once: bool,
    paused_for_session: bool,
    snooze_until: Option<Instant>,
}

impl AppState {
    fn set_timer_interval(&mut self, due_ms: i64, period_ms: i32) {
        if self.paused_for_session {
            return;
        }
        let tolerable = if period_ms >= IDLE_INTERVAL_MS { 150 } else { 50 };
        let due_100ns: i64 = -(due_ms.max(10) * 10_000);
        unsafe {
            let _ = SetWaitableTimerEx(
                self.timer,
                &due_100ns,
                period_ms,
                None,
                None,
                None,
                tolerable,
            );
        }
        self.current_timer_ms = period_ms;
    }

    fn cancel_timer(&mut self) {
        unsafe {
            let _ = CancelWaitableTimer(self.timer);
        }
        self.current_timer_ms = 0;
    }

    fn destroy_bar_window(&mut self) {
        self.tooltip.hide();
        self.tracking_mouse = false;
        self.hovered_tile = -1;
        self.pressed_tile = -1;
        self.hover_since = None;
        if !self.bar_hwnd.is_invalid() {
            let old = self.bar_hwnd;
            self.bar_hwnd = HWND::default();
            self.bound_tray = HWND::default();
            self.visible = false;
            ALLOW_HIDE.with(|c| c.set(true));
            unsafe {
                if IsWindow(old).as_bool() {
                    let _ = DestroyWindow(old);
                }
            }
            ALLOW_HIDE.with(|c| c.set(false));
        } else {
            self.bound_tray = HWND::default();
            self.visible = false;
        }
    }

    /// Ensures `bar_hwnd` exists as a native `WS_CHILD | WS_EX_LAYERED` window directly inside
    /// `tray` (`Shell_TrayWnd` or `Shell_SecondaryTrayWnd`). Because it is part of the taskbar's
    /// own DWM visual tree, it never flickers, fades, or disappears during 4-finger Show Desktop
    /// swipes, Virtual Desktop transitions, or app minimize/restore animations.
    fn ensure_bar_window(&mut self, tray: HWND) -> bool {
        if tray.is_invalid() {
            return false;
        }
        unsafe {
            if !self.bar_hwnd.is_invalid() && IsWindow(self.bar_hwnd).as_bool() {
                if self.bound_tray == tray && GetParent(self.bar_hwnd).ok() == Some(tray) {
                    return true;
                }
                self.destroy_bar_window();
            } else {
                self.bar_hwnd = HWND::default();
                self.bound_tray = HWND::default();
                self.visible = false;
            }

            let cls_w = to_wide(MAIN_CLASS);
            let title_w = to_wide("BarVitals");
            match CreateWindowExW(
                WS_EX_LAYERED,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_CHILD | WS_CLIPSIBLINGS,
                self.rel_left,
                self.rel_top,
                self.px_w.max(1),
                self.px_h.max(1),
                tray,
                None,
                self.hinst,
                None,
            ) {
                Ok(h) => {
                    self.bar_hwnd = h;
                    self.bound_tray = tray;
                    self.visible = false;
                    true
                }
                Err(_) => false,
            }
        }
    }

    fn hide_bar(&mut self) {
        self.tooltip.hide();
        if !self.bar_hwnd.is_invalid()
            && (self.visible || unsafe { IsWindowVisible(self.bar_hwnd).as_bool() })
        {
            ALLOW_HIDE.with(|c| c.set(true));
            unsafe {
                let _ = ShowWindow(self.bar_hwnd, SW_HIDE);
            }
            ALLOW_HIDE.with(|c| c.set(false));
        }
        self.visible = false;
    }

    /// Re-detect GPUs (display change / resume) and rebind the discrete-GPU usage monitor.
    fn rediscover_gpus(&mut self) {
        self.thermal.rediscover_gpu();
        self.gpu.set_adapter(self.thermal.discrete_gpu());
        self.cfg.dgpu_present = self.gpu.is_present();
    }

    fn hit_test(&self, px_x: i32) -> i32 {
        let s = if self.scale > 0.1 { self.scale } else { 1.0 };
        let dip_x = (px_x as f32) / s;
        for i in 0..self.tile_count {
            let t = self.tiles[i];
            if dip_x >= t.x && dip_x <= t.x + t.w {
                return i as i32;
            }
        }
        -1
    }

    fn render_now(&mut self, force: bool) {
        if self.bar_hwnd.is_invalid() || self.px_w <= 0 || self.px_h <= 0 || self.tile_count == 0 {
            return;
        }
        let st = RenderState {
            metrics: &self.telemetry.metrics,
            thermal: self.thermal.state,
            gpu: self.gpu.state,
            tiles: &self.tiles[..self.tile_count],
            hovered_tile: self.hovered_tile,
            pressed_tile: self.pressed_tile,
            light_theme: self.cfg.light_theme,
            glass_pill: self.cfg.glass_pill,
            scale: self.scale,
            px_left: self.rel_left,
            px_top: self.rel_top,
            px_width: self.px_w,
            px_height: self.px_h,
            sys_drive_label: self.cfg.sys_drive_label_str(),
        };
        self.renderer.render(self.bar_hwnd, &st, force);
    }

    fn place_and_render(&mut self, force: bool) {
        if let Some(until) = self.snooze_until {
            if Instant::now() < until {
                self.hide_bar();
                return;
            }
            self.snooze_until = None;
        }

        let tb = match select_target_taskbar(&self.cfg, self.bar_hwnd, self.bound_tray) {
            Some(t) => t,
            None => {
                self.hide_bar();
                return;
            }
        };
        let tray = tb.hwnd;
        let bar = tb.rect;
        let tray_ok = !tray.is_invalid() && unsafe { IsWindowVisible(tray).as_bool() };
        if !tray_ok {
            self.hide_bar();
            return;
        }

        if tray != self.bound_tray {
            self.cached_start = HWND::default();
            self.cached_notify = HWND::default();
        }

        let dpi = unsafe { GetDpiForWindow(tray) };
        self.scale = if dpi > 0 { (dpi as f32) / 96.0 } else { 1.0 };

        let screen = tb.monitor_rect;
        self.cached_screen = screen;

        let bar_w = bar.right - bar.left;
        let bar_h = bar.bottom - bar.top;
        let collapsed = bar_w < (200.0 * self.scale) as i32
            || bar_h < (32.0 * self.scale) as i32
            || bar.top >= screen.bottom - (24.0 * self.scale) as i32;
        if collapsed {
            self.hide_bar();
            return;
        }

        let placement = resolve_placement(
            &tb,
            self.scale,
            self.cfg.position,
            &mut self.cached_start,
            &mut self.cached_notify,
        );
        let room_dip = placement.room_dip();
        let has_temp_sensor = self.thermal.state.cpu_valid || self.thermal.state.gpu_found;

        let (cnt, tot_dip) =
            compute_layout(room_dip, &self.cfg, has_temp_sensor, self.gpu.is_present(), &mut self.tiles);
        self.tile_count = cnt;
        self.total_dip_w = tot_dip;

        if self.tile_count == 0 || self.total_dip_w <= 0 {
            self.hide_bar();
            return;
        }

        if self.hovered_tile >= self.tile_count as i32 {
            self.hovered_tile = -1;
            self.tooltip.hide();
        }
        if self.pressed_tile >= self.tile_count as i32 {
            self.pressed_tile = -1;
        }

        let old_rel_left = self.rel_left;
        let old_rel_top = self.rel_top;
        let old_w = self.px_w;
        let old_h = self.px_h;

        self.px_w = ((self.total_dip_w as f32) * self.scale).round() as i32;
        self.px_h = (bar_h - (6.0 * self.scale).round() as i32)
            .min((BAR_DIP_HEIGHT * self.scale).round() as i32);
        self.px_left = placement.compute_px_left(self.px_w);
        self.px_top = bar.top + (bar_h - self.px_h) / 2;

        let tray_rtl = is_window_rtl(tray);
        self.rel_left = if tray_rtl {
            bar.right - (self.px_left + self.px_w)
        } else {
            self.px_left - bar.left
        };
        self.rel_top = self.px_top - bar.top;

        let geom_changed = old_rel_left != self.rel_left
            || old_rel_top != self.rel_top
            || old_w != self.px_w
            || old_h != self.px_h;

        EXPECTED_RECT.with(|c| c.set((self.rel_left, self.rel_top, self.px_w, self.px_h)));

        if !self.ensure_bar_window(tray) {
            return;
        }

        let os_visible = unsafe { IsWindowVisible(self.bar_hwnd).as_bool() };
        let actually_visible = self.visible && os_visible;

        // Also detect if explorer.exe / DWM externally moved or resized our child window
        let mut os_drifted = false;
        if actually_visible {
            let mut cur = RECT::default();
            if unsafe { GetWindowRect(self.bar_hwnd, &mut cur).is_ok() } {
                if (cur.left - self.px_left).abs() > 1
                    || (cur.top - self.px_top).abs() > 1
                    || ((cur.right - cur.left) - self.px_w).abs() > 1
                    || ((cur.bottom - cur.top) - self.px_h).abs() > 1
                {
                    os_drifted = true;
                }
            }
        }

        self.render_now(force || !actually_visible || geom_changed || os_drifted);

        unsafe {
            if !actually_visible {
                let _ = ShowWindow(self.bar_hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.bar_hwnd,
                    HWND_TOP,
                    self.rel_left,
                    self.rel_top,
                    self.px_w,
                    self.px_h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.visible = true;
            } else if os_drifted || geom_changed || (!self.menu_open && !is_first_child(self.bar_hwnd, tray)) {
                let _ = SetWindowPos(
                    self.bar_hwnd,
                    HWND_TOP,
                    self.rel_left,
                    self.rel_top,
                    self.px_w,
                    self.px_h,
                    SWP_NOACTIVATE,
                );
            }
        }
    }

    fn update_tooltip_if_ready(&mut self) {
        if self.hovered_tile < 0
            || (self.hovered_tile as usize) >= self.tile_count
            || self.menu_open
            || !self.visible
        {
            self.tooltip.hide();
            return;
        }
        if let Some(since) = self.hover_since {
            if since.elapsed() >= Duration::from_millis(380) {
                self.telemetry.refresh_top_apps_if_needed();
                let anchor_x = self.px_left
                    + (self.tiles[self.hovered_tile as usize].x * self.scale).round() as i32;
                let screen = if self.cached_screen.right > self.cached_screen.left {
                    self.cached_screen
                } else {
                    monitor_bounds_for(self.bar_hwnd)
                };
                self.tooltip.show_or_update(
                    &mut self.renderer.text,
                    &self.telemetry.metrics,
                    self.thermal.state,
                    self.gpu.state,
                    &self.gpu.name,
                    self.cfg.light_theme,
                    self.scale,
                    anchor_x,
                    self.px_top,
                    &screen,
                );
            }
        }
    }

    fn on_timer_tick(&mut self) {
        if self.paused_for_session {
            return;
        }
        if let Some(until) = self.snooze_until {
            if Instant::now() < until {
                return;
            }
            self.snooze_until = None;
        }

        let desired_ms = if self.hovered_tile >= 0 {
            HOVER_INTERVAL_MS
        } else {
            IDLE_INTERVAL_MS
        };
        if self.current_timer_ms != desired_ms {
            self.set_timer_interval(desired_ms as i64, desired_ms);
        }

        self.sample_ticks = self.sample_ticks.wrapping_add(1);
        if self.sample_ticks % 15 == 0 {
            self.telemetry.refresh_disks(self.cfg.sys_drive_letter());
        }
        if self.sample_ticks % 45 == 0 {
            self.telemetry.net_dirty = true;
        }

        self.telemetry.sample_core();

        let need_temp = (self.cfg.show_temp && !self.cfg.compact) || self.hovered_tile >= 0;
        if need_temp && (self.sample_ticks % 2 == 0) {
            self.thermal.sample();
        }

        // Discrete GPU: one kernel call per 3D engine node (~0.3 ms), only while the tile
        // is actually shown (not hidden and not in Compact Mode) or a tooltip is open,
        // and never while the dGPU is in D3 (zero wake-ups).
        if self.gpu.is_present() {
            let need_gpu = (self.cfg.show_gpu && !self.cfg.compact) || self.hovered_tile >= 0;
            if need_gpu {
                let awake = self.thermal.is_gpu_awake_d0();
                self.gpu.sample(awake, self.hovered_tile >= 0);
            } else {
                self.gpu.reset();
            }
        }

        self.place_and_render(false);
        self.update_tooltip_if_ready();

        if !self.trimmed_once && self.sample_ticks >= 2 {
            self.trimmed_once = true;
            trim_working_set();
        }
    }

    fn on_mouse_move(&mut self, px_x: i32) {
        if !self.tracking_mouse && !self.bar_hwnd.is_invalid() {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.bar_hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_mouse = true;
        }

        let t = self.hit_test(px_x);
        if t != self.hovered_tile {
            let entering = self.hovered_tile < 0 && t >= 0;
            self.hovered_tile = t;
            if t >= 0 {
                if entering {
                    self.hover_since = Some(Instant::now());
                    // If the GPU tile isn't actively polled, take a baseline sample now so
                    // the hover card already has a valid % + VRAM figure when it opens 400 ms later.
                    if self.gpu.is_present() && (!self.cfg.show_gpu || self.cfg.compact) {
                        let awake = self.thermal.is_gpu_awake_d0();
                        self.gpu.sample(awake, true);
                    }
                    // Wake fast after 400ms to display tooltip smoothly, then 1s hover cadence
                    self.set_timer_interval(400, HOVER_INTERVAL_MS);
                } else if self.tooltip.is_visible() {
                    self.update_tooltip_if_ready();
                }
            } else {
                self.hover_since = None;
                self.tooltip.hide();
                self.set_timer_interval(IDLE_INTERVAL_MS as i64, IDLE_INTERVAL_MS);
            }
            self.render_now(false);
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_mouse = false;
        self.hover_since = None;
        self.tooltip.hide();
        if self.hovered_tile != -1 || self.pressed_tile != -1 {
            self.hovered_tile = -1;
            self.pressed_tile = -1;
            if !self.paused_for_session {
                self.set_timer_interval(IDLE_INTERVAL_MS as i64, IDLE_INTERVAL_MS);
            }
            self.render_now(false);
        }
    }

    fn apply_menu_command(&mut self, res: MenuResult) {
        match res.cmd {
            CMD_TASKMGR => shell_open("taskmgr.exe", None),
            CMD_RESMON => shell_open("resmon.exe", None),
            CMD_NETWORK => shell_open("ms-settings:network-status", None),
            CMD_STORAGE => shell_open("ms-settings:storagesense", None),
            CMD_SHOW_TEMP => {
                self.cfg.show_temp = !self.cfg.show_temp;
                write_app_bool("ShowTemp", self.cfg.show_temp);
                if self.cfg.show_temp {
                    self.thermal.sample();
                }
                self.place_and_render(true);
            }
            CMD_SHOW_GPU => {
                self.cfg.show_gpu = !self.cfg.show_gpu;
                write_app_bool("ShowGpu", self.cfg.show_gpu);
                if self.cfg.show_gpu && self.gpu.is_present() {
                    let awake = self.thermal.is_gpu_awake_d0();
                    self.gpu.sample(awake, false);
                    // Take the second sample quickly so the tile shows a value right away.
                    self.set_timer_interval(700, IDLE_INTERVAL_MS);
                }
                self.place_and_render(true);
            }
            CMD_SHOW_DISK => {
                self.cfg.show_disk = !self.cfg.show_disk;
                write_app_bool("ShowDisk", self.cfg.show_disk);
                self.place_and_render(true);
            }
            CMD_COMPACT => {
                self.cfg.compact = !self.cfg.compact;
                write_app_bool("Compact", self.cfg.compact);
                self.place_and_render(true);
            }
            CMD_GLASS => {
                self.cfg.glass_pill = !self.cfg.glass_pill;
                write_app_bool("GlassPill", self.cfg.glass_pill);
                self.render_now(true);
            }
            CMD_POS_AUTO => {
                self.cfg.position = BarPosition::Auto;
                write_app_dword("Position", BarPosition::Auto as u32);
                self.place_and_render(true);
            }
            CMD_POS_LEFT => {
                self.cfg.position = BarPosition::Left;
                write_app_dword("Position", BarPosition::Left as u32);
                self.place_and_render(true);
            }
            CMD_POS_RIGHT => {
                self.cfg.position = BarPosition::Right;
                write_app_dword("Position", BarPosition::Right as u32);
                self.place_and_render(true);
            }
            CMD_MON_PRIMARY => {
                self.cfg.monitor_mode = MonitorMode::Primary;
                write_app_dword("MonitorMode", MonitorMode::Primary as u32);
                self.cached_start = HWND::default();
                self.cached_notify = HWND::default();
                self.place_and_render(true);
            }
            CMD_MON_FOLLOW => {
                self.cfg.monitor_mode = MonitorMode::FollowActive;
                write_app_dword("MonitorMode", MonitorMode::FollowActive as u32);
                self.cached_start = HWND::default();
                self.cached_notify = HWND::default();
                self.place_and_render(true);
            }
            cmd if cmd >= CMD_MON_SPECIFIC_BASE => {
                if let Some(dev) = res.selected_device {
                    self.cfg.monitor_mode = MonitorMode::Specific;
                    self.cfg.monitor_device = dev.clone();
                    write_app_dword("MonitorMode", MonitorMode::Specific as u32);
                    write_app_string("MonitorDevice", &dev);
                    self.cached_start = HWND::default();
                    self.cached_notify = HWND::default();
                    self.place_and_render(true);
                }
            }
            CMD_AUTOSTART => {
                self.cfg.auto_start = !self.cfg.auto_start;
                set_auto_start(self.cfg.auto_start);
            }
            CMD_SNOOZE => {
                self.snooze_until = Some(Instant::now() + Duration::from_secs(60));
                self.hide_bar();
            }
            CMD_EXIT => unsafe { PostQuitMessage(0) },
            _ => {}
        }
    }
}

/// Runs the context menu completely OUTSIDE any RefCell borrow of APP so nested modal
/// Win32 messages dispatched by TrackPopupMenuEx can never re-entrantly panic.
fn run_context_menu_unborrowed(hwnd: HWND) {
    let menu_cfg = APP.with(|cell| {
        let mut borrow = match cell.try_borrow_mut() {
            Ok(b) => b,
            Err(_) => return None,
        };
        let app = borrow.as_mut()?;
        if app.menu_open {
            return None;
        }
        app.tooltip.hide();
        app.menu_open = true;
        Some(app.cfg.clone_for_menu())
    });

    let cfg_snap = match menu_cfg {
        Some(c) => c,
        None => return,
    };

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let res = show_context_menu(hwnd, pt, &cfg_snap);

    APP.with(|cell| {
        if let Ok(mut borrow) = cell.try_borrow_mut() {
            if let Some(app) = borrow.as_mut() {
                app.menu_open = false;
                if res.cmd != 0 {
                    app.apply_menu_command(res);
                }
            }
        }
    });
}

unsafe extern "system" fn fg_event_hook(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    // Coalesce burst shell events into 1 posted reconcile on the hidden host window
    schedule_reconcile();
}

/// Window procedure for the embedded `WS_CHILD | WS_EX_LAYERED` bar inside `Shell_TrayWnd`.
unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if msg == WM_WINDOWPOSCHANGING {
        // Keep our embedded child window pinned at EXPECTED_RECT and HWND_TOP above
        // DesktopWindowContentBridge, blocking any external move, resize, or hide.
        if !ALLOW_HIDE.with(|c| c.get()) {
            let wp = &mut *(lparam.0 as *mut WINDOWPOS);
            wp.flags.0 &= !SWP_HIDEWINDOW.0;
            if (wp.flags.0 & SWP_NOZORDER.0) == 0 {
                wp.hwndInsertAfter = HWND_TOP;
            }
            let (ex, ey, ew, eh) = EXPECTED_RECT.with(|c| c.get());
            if ew > 0 && eh > 0 {
                if (wp.flags.0 & SWP_NOMOVE.0) == 0 {
                    wp.x = ex;
                    wp.y = ey;
                }
                if (wp.flags.0 & SWP_NOSIZE.0) == 0 {
                    wp.cx = ew;
                    wp.cy = eh;
                }
            }
        }
        return LRESULT(0);
    }
    if msg == WM_SHOWWINDOW {
        if wparam.0 == 0 && !ALLOW_HIDE.with(|c| c.get()) {
            schedule_reconcile();
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_RBUTTONUP {
        // Open the context menu on the top-level host window outside any child callback
        HOST_HWND.with(|h| {
            let host = *h.borrow();
            if !host.is_invalid() {
                let _ = PostMessageW(host, WM_OPEN_MENU, WPARAM(0), LPARAM(0));
            }
        });
        return LRESULT(0);
    }
    if msg == WM_DPICHANGED_AFTERPARENT {
        schedule_reconcile();
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        // If explorer.exe restarts and destroys Shell_TrayWnd, clear our child handle cleanly
        // without exiting; TaskbarCreated on host_hwnd will seamlessly re-embed BarVitals.
        APP.with(|cell| {
            if let Ok(mut borrow) = cell.try_borrow_mut() {
                if let Some(app) = borrow.as_mut() {
                    if app.bar_hwnd == hwnd {
                        app.bar_hwnd = HWND::default();
                        app.bound_tray = HWND::default();
                        app.visible = false;
                        app.tracking_mouse = false;
                    }
                }
            }
        });
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let is_bar_msg = matches!(
        msg,
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MBUTTONUP
    );
    if !is_bar_msg {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let handled = APP.with(|cell| {
        let mut borrow = match cell.try_borrow_mut() {
            Ok(b) => b,
            Err(_) => return false,
        };
        let app = match borrow.as_mut() {
            Some(a) => a,
            None => return false,
        };
        match msg {
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                app.on_mouse_move(x);
                true
            }
            WM_MOUSELEAVE => {
                app.on_mouse_leave();
                true
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let t = app.hit_test(x);
                if t != app.pressed_tile {
                    app.pressed_tile = t;
                    app.tooltip.hide();
                    app.render_now(false);
                }
                true
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let was = app.pressed_tile;
                if app.pressed_tile != -1 {
                    app.pressed_tile = -1;
                    app.render_now(false);
                }
                if was >= 0 && was == app.hit_test(x) && (was as usize) < app.tile_count {
                    handle_tile_click(app.tiles[was as usize].kind);
                }
                true
            }
            WM_MBUTTONUP => {
                shell_open("resmon.exe", None);
                true
            }
            _ => false,
        }
    });

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

/// Window procedure for the hidden top-level host window that survives explorer.exe restarts,
/// receives top-level broadcasts (TaskbarCreated, display/session/power), and owns context menus.
unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_OPEN_MENU {
        run_context_menu_unborrowed(hwnd);
        return LRESULT(0);
    }
    if msg == WM_FOREGROUND_CHANGED {
        FG_EVENT_QUEUED.store(false, Ordering::Release);
    }

    let is_known_msg = matches!(
        msg,
        WM_FOREGROUND_CHANGED
            | WM_DISPLAYCHANGE
            | WM_DPICHANGED
            | WM_SETTINGCHANGE
            | WM_WTSSESSION_CHANGE
            | WM_POWERBROADCAST
    );

    let handled = APP.with(|cell| {
        let mut borrow = match cell.try_borrow_mut() {
            Ok(b) => b,
            Err(_) => return false,
        };
        let app = match borrow.as_mut() {
            Some(a) => a,
            None => return false,
        };

        if app.wm_taskbar_created != 0 && msg == app.wm_taskbar_created {
            app.destroy_bar_window();
            app.cached_start = HWND::default();
            app.cached_notify = HWND::default();
            app.cached_screen = RECT::default();
            app.place_and_render(true);
            return true;
        }

        if !is_known_msg {
            return false;
        }

        match msg {
            WM_FOREGROUND_CHANGED => {
                if !app.paused_for_session && app.snooze_until.is_none() && !app.menu_open {
                    app.place_and_render(false);
                    // Re-check shortly in case XAML (Start Menu / Quick Settings) raises
                    // DesktopWindowContentBridge slightly after the foreground switch.
                    let period = if app.hovered_tile >= 0 {
                        HOVER_INTERVAL_MS
                    } else {
                        IDLE_INTERVAL_MS
                    };
                    app.set_timer_interval(180, period);
                }
                true
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                app.cached_start = HWND::default();
                app.cached_notify = HWND::default();
                app.cached_screen = RECT::default();
                app.rediscover_gpus();
                app.place_and_render(true);
                true
            }
            WM_SETTINGCHANGE => {
                app.cfg.light_theme = config::read_light_theme();
                app.cached_start = HWND::default();
                app.cached_notify = HWND::default();
                app.place_and_render(true);
                true
            }
            WM_WTSSESSION_CHANGE => {
                let reason = wparam.0 as u32;
                if reason == WTS_SESSION_LOCK || reason == WTS_CONSOLE_DISCONNECT {
                    app.paused_for_session = true;
                    app.tooltip.hide();
                    app.cancel_timer();
                    app.gpu.reset();
                } else if reason == WTS_SESSION_UNLOCK || reason == WTS_CONSOLE_CONNECT {
                    app.paused_for_session = false;
                    app.telemetry.reset_net_baseline();
                    app.gpu.reset();
                    app.set_timer_interval(250, IDLE_INTERVAL_MS);
                }
                true
            }
            WM_POWERBROADCAST => {
                let ev = wparam.0 as u32;
                if ev == PBT_APMSUSPEND {
                    app.paused_for_session = true;
                    app.tooltip.hide();
                    app.cancel_timer();
                    app.gpu.reset();
                } else if ev == PBT_APMRESUMEAUTOMATIC || ev == PBT_APMRESUMESUSPEND {
                    app.paused_for_session = false;
                    app.telemetry.net_dirty = true;
                    app.telemetry.reset_net_baseline();
                    app.rediscover_gpus();
                    app.set_timer_interval(500, IDLE_INTERVAL_MS);
                }
                true
            }
            _ => false,
        }
    });

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn enable_efficiency_mode() {
    unsafe {
        let proc = GetCurrentProcess();
        let _ = SetPriorityClass(proc, BELOW_NORMAL_PRIORITY_CLASS);
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetProcessInformation(
            proc,
            ProcessPowerThrottling,
            &state as *const _ as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

fn main() {
    unsafe {
        // Single-instance guard (compatible with v1.0 mutex name)
        let mutex_name = to_wide("Local\\BarVitals.SingleInstance");
        let mutex = match CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) {
            Ok(h) => h,
            Err(_) => return,
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return;
        }

        enable_efficiency_mode();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null())
            .map(|h| HINSTANCE(h.0))
            .unwrap_or_default();

        let host_cls_w = to_wide(HOST_CLASS);
        let cls_w = to_wide(MAIN_CLASS);
        let hicon_big = LoadImageW(
            hinst,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default();
        let hicon_sm = LoadImageW(
            hinst,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default();

        let host_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinst,
            hIcon: hicon_big,
            hIconSm: hicon_sm,
            lpszClassName: PCWSTR(host_cls_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&host_wc);

        let bar_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(bar_wnd_proc),
            hInstance: hinst,
            hIcon: hicon_big,
            hIconSm: hicon_sm,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(cls_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&bar_wc);

        let title_w = to_wide("BarVitals");
        let host_hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR(host_cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            None,
            hinst,
            None,
        ) {
            Ok(h) => h,
            Err(_) => {
                CoUninitialize();
                let _ = CloseHandle(mutex);
                return;
            }
        };

        HOST_HWND.with(|slot| *slot.borrow_mut() = host_hwnd);

        let _ = WTSRegisterSessionNotification(host_hwnd, NOTIFY_FOR_THIS_SESSION);

        let timer = match CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS.0) {
            Ok(t) => t,
            Err(_) => {
                let _ = DestroyWindow(host_hwnd);
                CoUninitialize();
                let _ = CloseHandle(mutex);
                return;
            }
        };

        let renderer = match BarRenderer::new() {
            Ok(r) => r,
            Err(_) => {
                let _ = CloseHandle(timer);
                let _ = DestroyWindow(host_hwnd);
                CoUninitialize();
                let _ = CloseHandle(mutex);
                return;
            }
        };

        let tooltip = match TooltipWindow::new(
            hinst,
            &renderer.text,
            &renderer.ui_font_name,
        ) {
            Ok(t) => t,
            Err(_) => {
                let _ = CloseHandle(timer);
                let _ = DestroyWindow(host_hwnd);
                CoUninitialize();
                let _ = CloseHandle(mutex);
                return;
            }
        };

        let tb_msg_w = to_wide("TaskbarCreated");
        let wm_taskbar_created = RegisterWindowMessageW(PCWSTR(tb_msg_w.as_ptr()));

        let cfg = AppConfig::load();
        let mut telemetry = Telemetry::new();
        let mut thermal = ThermalMonitor::new();
        let mut gpu = GpuMonitor::new();
        gpu.set_adapter(thermal.discrete_gpu());
        let mut cfg = cfg;
        cfg.dgpu_present = gpu.is_present();
        telemetry.refresh_disks(cfg.sys_drive_letter());
        telemetry.sample_core();
        thermal.sample();
        if cfg.show_gpu && gpu.is_present() {
            let awake = thermal.is_gpu_awake_d0();
            gpu.sample(awake, false);
        }

        let mut app = Box::new(AppState {
            hinst,
            bar_hwnd: HWND::default(),
            wm_taskbar_created,
            timer,
            current_timer_ms: 0,
            cfg,
            telemetry,
            thermal,
            gpu,
            renderer,
            tooltip,
            bound_tray: HWND::default(),
            cached_start: HWND::default(),
            cached_notify: HWND::default(),
            cached_screen: RECT::default(),
            tiles: [ActiveTile::default(); 6],
            tile_count: 0,
            total_dip_w: 0,
            scale: 1.0,
            px_left: 0,
            px_top: 0,
            rel_left: 0,
            rel_top: 0,
            px_w: 0,
            px_h: 0,
            visible: false,
            tracking_mouse: false,
            hovered_tile: -1,
            pressed_tile: -1,
            hover_since: None,
            menu_open: false,
            sample_ticks: 0,
            trimmed_once: false,
            paused_for_session: false,
            snooze_until: None,
        });

        app.place_and_render(true);
        app.set_timer_interval(50, IDLE_INTERVAL_MS);

        APP.with(|cell| *cell.borrow_mut() = Some(app));

        // Event-driven watchers (zero polling overhead)
        let theme_watcher = ThemeWatcher::new();
        let net_watcher = NetWatcher::new();
        let fg_hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(fg_event_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        let min_hook = SetWinEventHook(
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZEEND,
            None,
            Some(fg_event_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        let desk_hook = SetWinEventHook(
            EVENT_SYSTEM_DESKTOPSWITCH,
            EVENT_SYSTEM_DESKTOPSWITCH,
            None,
            Some(fg_event_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );

        let mut wait_handles: Vec<HANDLE> = Vec::with_capacity(3);
        wait_handles.push(timer);
        let theme_idx = theme_watcher.as_ref().map(|w| {
            let idx = wait_handles.len() as u32;
            wait_handles.push(w.event);
            idx
        });
        let net_idx = net_watcher.as_ref().map(|w| {
            let idx = wait_handles.len() as u32;
            wait_handles.push(w.event);
            idx
        });

        let mut msg = MSG::default();
        'main_loop: loop {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'main_loop;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let wait_res = MsgWaitForMultipleObjectsEx(
                Some(&wait_handles),
                0xFFFF_FFFF, // INFINITE
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );

            if wait_res.0 == 0 {
                // Coalesced waitable timer fired
                APP.with(|cell| {
                    if let Ok(mut borrow) = cell.try_borrow_mut() {
                        if let Some(app) = borrow.as_mut() {
                            app.on_timer_tick();
                        }
                    }
                });
            } else if Some(wait_res.0) == theme_idx {
                if let Some(ref w) = theme_watcher {
                    w.rearm();
                }
                APP.with(|cell| {
                    if let Ok(mut borrow) = cell.try_borrow_mut() {
                        if let Some(app) = borrow.as_mut() {
                            app.cfg.light_theme = config::read_light_theme();
                            app.render_now(true);
                        }
                    }
                });
            } else if Some(wait_res.0) == net_idx {
                APP.with(|cell| {
                    if let Ok(mut borrow) = cell.try_borrow_mut() {
                        if let Some(app) = borrow.as_mut() {
                            app.telemetry.net_dirty = true;
                        }
                    }
                });
            } else if wait_res.0 == 0xFFFF_FFFF {
                std::thread::sleep(Duration::from_millis(250));
            }
        }

        if !desk_hook.is_invalid() {
            let _ = UnhookWinEvent(desk_hook);
        }
        if !min_hook.is_invalid() {
            let _ = UnhookWinEvent(min_hook);
        }
        if !fg_hook.is_invalid() {
            let _ = UnhookWinEvent(fg_hook);
        }
        drop(net_watcher);
        drop(theme_watcher);
        APP.with(|cell| {
            if let Some(mut app) = cell.borrow_mut().take() {
                app.destroy_bar_window();
            }
        });
        let _ = WTSUnRegisterSessionNotification(host_hwnd);
        let _ = DestroyWindow(host_hwnd);
        let _ = CloseHandle(timer);
        CoUninitialize();
        let _ = CloseHandle(mutex);
    }
}
