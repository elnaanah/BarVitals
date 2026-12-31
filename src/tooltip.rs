use std::ffi::c_void;
use std::fmt::Write as FmtWrite;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_DISALLOW_PEEK, DWMWA_EXCLUDED_FROM_PEEK,
    DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetWindowPos, ShowWindow,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::canvas::{Canvas, Rgba, TextEngine};
use crate::config::to_wide;
use crate::telemetry::{format_bytes_into, uptime_string, Metrics};
use crate::gpu::GpuState;
use crate::thermal::ThermalState;

const TIP_CLASS: &str = "BarVitalsTipWnd";

unsafe extern "system" fn tip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub struct TooltipWindow {
    hwnd: HWND,
    fmt: IDWriteTextFormat,
    canvas: Canvas,
    visible: bool,
    last_text: String,
    last_theme: bool,
    last_scale: f32,
    last_anchor_x: i32,
}

impl TooltipWindow {
    pub fn new(
        hinst: HINSTANCE,
        text: &TextEngine,
        ui_font: &str,
    ) -> windows::core::Result<Self> {
        let cls_w = to_wide(TIP_CLASS);
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tip_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls_w.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                None,
                hinst,
                None,
            )?;

            let on: u32 = 1;
            let sz = std::mem::size_of::<u32>() as u32;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &on as *const u32 as *const c_void,
                sz,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_DISALLOW_PEEK,
                &on as *const u32 as *const c_void,
                sz,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_EXCLUDED_FROM_PEEK,
                &on as *const u32 as *const c_void,
                sz,
            );

            let fw = to_wide(ui_font);
            let loc = to_wide("en-US");
            let fmt = text.dwrite.CreateTextFormat(
                PCWSTR(fw.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0,
                PCWSTR(loc.as_ptr()),
            )?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;

            Ok(Self {
                hwnd,
                fmt,
                canvas: Canvas::new(),
                visible: false,
                last_text: String::new(),
                last_theme: false,
                last_scale: 0.0,
                last_anchor_x: i32::MIN,
            })
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_or_update(
        &mut self,
        text: &mut TextEngine,
        metrics: &Metrics,
        thermal: ThermalState,
        gpu: GpuState,
        gpu_name: &str,
        light_theme: bool,
        scale: f32,
        anchor_x: i32,
        bar_top: i32,
        screen: &RECT,
    ) {
        let mut rows: Vec<(&'static str, String)> = Vec::with_capacity(5);

        let free_gb = (metrics.ram_total_gb - metrics.ram_used_gb).max(0.0);
        rows.push((
            "RAM",
            format!(
                "{:.1} / {:.1} GB  ({:.1} GB free)",
                metrics.ram_used_gb, metrics.ram_total_gb, free_gb
            ),
        ));

        if gpu.present && !gpu_name.is_empty() {
            let mut g = String::with_capacity(72);
            g.push_str(gpu_name);
            if gpu.sleeping {
                g.push_str("  \u{2022}  Sleeping (D3)");
            } else {
                if gpu.valid {
                    let _ = write!(g, "  \u{2022}  {:.0}%", gpu.pct);
                }
                if gpu.vram_valid {
                    let _ = write!(
                        g,
                        "  \u{2022}  VRAM {:.1} / {:.1} GB",
                        gpu.vram_used as f64 / 1_073_741_824.0,
                        gpu.vram_total as f64 / 1_073_741_824.0
                    );
                }
                if thermal.gpu_valid {
                    let _ = write!(g, "  \u{2022}  {:.0}\u{00B0}C", thermal.gpu_c.round());
                }
            }
            rows.push(("GPU", g));
        }

        if !metrics.top_apps.is_empty() {
            rows.push(("Top", metrics.top_apps.clone()));
        }

        if !metrics.other_disks.is_empty() {
            let mut s = String::with_capacity(64);
            for (i, d) in metrics.other_disks.iter().enumerate() {
                if i > 0 {
                    s.push_str("  \u{2022}  ");
                }
                let _ = write!(
                    s,
                    "{}: {:.1} / {:.1} GB free",
                    d.letter as char, d.free_gb, d.total_gb
                );
            }
            rows.push(("Disks", s));
        }

        let mut sess = String::with_capacity(80);
        sess.push_str("\u{2193} ");
        format_bytes_into(metrics.session_rx, &mut sess);
        sess.push_str("  \u{2191} ");
        format_bytes_into(metrics.session_tx, &mut sess);
        sess.push_str("  \u{2022}  Up ");
        uptime_string(&mut sess);
        if metrics.vpn_active {
            sess.push_str("  \u{2022}  VPN");
        }
        rows.push(("Session", sess));

        let mut combined = String::with_capacity(256);
        for (k, v) in &rows {
            combined.push_str(k);
            combined.push('\t');
            combined.push_str(v);
            combined.push('\n');
        }

        if self.visible
            && combined == self.last_text
            && self.last_theme == light_theme
            && (self.last_scale - scale).abs() < 0.001
            && self.last_anchor_x == anchor_x
        {
            return;
        }
        self.last_text = combined;
        self.last_theme = light_theme;
        self.last_scale = scale;
        self.last_anchor_x = anchor_x;

        let s = if scale > 0.1 { scale } else { 1.0 };
        let pad_x = 12.0f32;
        let pad_y = 9.0f32;
        let label_col = 56.0f32;
        let row_gap = 4.0f32;
        let row_h = 16.0f32;

        let mut max_val_w = 140.0f32;
        unsafe {
            for (_, val) in &rows {
                let w_val: Vec<u16> = val.encode_utf16().collect();
                if let Ok(layout) = text.dwrite.CreateTextLayout(&w_val, &self.fmt, 1200.0, 40.0) {
                    let mut tm = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut tm).is_ok()
                        && tm.widthIncludingTrailingWhitespace > max_val_w
                    {
                        max_val_w = tm.widthIncludingTrailingWhitespace;
                    }
                }
            }
        }

        let dip_w = (pad_x * 2.0 + label_col + max_val_w + 4.0).ceil();
        let dip_h = (pad_y * 2.0
            + (rows.len() as f32) * row_h
            + ((rows.len().saturating_sub(1)) as f32) * row_gap)
            .ceil();

        let px_w = (dip_w * s).round() as i32;
        let px_h = (dip_h * s).round() as i32;
        if !self.canvas.ensure(px_w, px_h, s) {
            return;
        }

        let c_bg = if light_theme {
            Rgba::new(250, 249, 249, 249)
        } else {
            Rgba::new(250, 38, 38, 38)
        };
        let c_border = if light_theme {
            Rgba::new(235, 206, 206, 206)
        } else {
            Rgba::new(235, 76, 76, 76)
        };
        let c_fg = if light_theme {
            Rgba::new(255, 24, 24, 24)
        } else {
            Rgba::new(255, 244, 244, 244)
        };
        let c_muted = if light_theme {
            Rgba::new(255, 108, 108, 108)
        } else {
            Rgba::new(255, 166, 166, 166)
        };

        self.canvas.clear();
        self.canvas
            .fill_rounded_rect(0.5, 0.5, dip_w - 1.0, dip_h - 1.0, 6.0, c_bg);
        self.canvas
            .stroke_rounded_rect(0.5, 0.5, dip_w - 1.0, dip_h - 1.0, 6.0, 1.0, c_border);

        let mut y = pad_y;
        for (lbl, val) in &rows {
            text.draw_text(
                &mut self.canvas,
                &self.fmt,
                lbl,
                pad_x,
                y,
                label_col,
                row_h + 2.0,
                c_muted,
            );
            text.draw_text(
                &mut self.canvas,
                &self.fmt,
                val,
                pad_x + label_col,
                y,
                dip_w - pad_x - label_col + 4.0,
                row_h + 2.0,
                c_fg,
            );
            y += row_h + row_gap;
        }

        let gap_px = (8.0 * s).round() as i32;
        let mut x = anchor_x;
        let max_x = screen.right - px_w - gap_px;
        let min_x = screen.left + gap_px;
        if x > max_x {
            x = max_x;
        }
        if x < min_x {
            x = min_x;
        }
        let tip_y = (bar_top - px_h - gap_px).max(screen.top + gap_px);

        self.canvas.present(self.hwnd, x, tip_y);
        unsafe {
            if !self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.visible = true;
            }
        }
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}
