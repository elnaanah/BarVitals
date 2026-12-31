use std::fmt::Write as FmtWrite;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::canvas::{Canvas, Rgba, TextEngine};
use crate::config::to_wide;
use crate::gpu::GpuState;
use crate::telemetry::{format_rate_into, Metrics};
use crate::thermal::ThermalState;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TileKind {
    Cpu = 0,
    Ram = 1,
    Temp = 2,
    Net = 3,
    Disk = 4,
    Gpu = 5,
}

#[derive(Clone, Copy)]
pub struct ActiveTile {
    pub kind: TileKind,
    pub x: f32,
    pub w: f32,
}

impl Default for ActiveTile {
    fn default() -> Self {
        Self {
            kind: TileKind::Cpu,
            x: 0.0,
            w: 0.0,
        }
    }
}

pub struct RenderState<'a> {
    pub metrics: &'a Metrics,
    pub thermal: ThermalState,
    pub gpu: GpuState,
    pub tiles: &'a [ActiveTile],
    pub hovered_tile: i32,
    pub pressed_tile: i32,
    pub light_theme: bool,
    pub glass_pill: bool,
    pub scale: f32,
    pub px_left: i32,
    pub px_top: i32,
    pub px_width: i32,
    pub px_height: i32,
    pub sys_drive_label: [u8; 2],
}

pub struct BarRenderer {
    pub text: TextEngine,
    pub ui_font_name: String,

    f_val: IDWriteTextFormat,
    f_lbl: IDWriteTextFormat,
    f_net: IDWriteTextFormat,
    f_temp_val: IDWriteTextFormat,

    canvas: Canvas,
    last_hash: u64,

    // Reusable formatting buffers (zero heap allocations per tick)
    s_cpu: String,
    s_ram: String,
    s_cput: String,
    s_gput: String,
    s_gpu: String,
    s_down: String,
    s_up: String,
    s_disk: String,
    s_disk_lbl: String,
}

impl BarRenderer {
    pub fn new() -> windows::core::Result<Self> {
        let text = TextEngine::new()?;
        let val_font = text.pick_font_family(&[
            "Segoe UI Variable Text",
            "Segoe UI Variable",
            "Segoe UI",
        ]);
        let small_font = text.pick_font_family(&[
            "Segoe UI Variable Small",
            "Segoe UI Variable Text",
            "Segoe UI",
        ]);

        let locale = to_wide("en-US");
        let make_fmt = |family: &str, size: f32, bold: bool| -> windows::core::Result<IDWriteTextFormat> {
            let fw = to_wide(family);
            let weight = if bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            unsafe {
                let fmt = text.dwrite.CreateTextFormat(
                    PCWSTR(fw.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    PCWSTR(locale.as_ptr()),
                )?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(fmt)
            }
        };

        let f_val = make_fmt(&val_font, 12.0, true)?;
        let f_lbl = make_fmt(&small_font, 9.5, false)?;
        let f_net = make_fmt(&val_font, 11.2, false)?;
        let f_temp_val = make_fmt(&val_font, 11.2, true)?;

        Ok(Self {
            text,
            ui_font_name: val_font,
            f_val,
            f_lbl,
            f_net,
            f_temp_val,
            canvas: Canvas::new(),
            last_hash: 0,
            s_cpu: String::with_capacity(8),
            s_ram: String::with_capacity(8),
            s_cput: String::with_capacity(8),
            s_gput: String::with_capacity(8),
            s_gpu: String::with_capacity(8),
            s_down: String::with_capacity(16),
            s_up: String::with_capacity(16),
            s_disk: String::with_capacity(16),
            s_disk_lbl: String::with_capacity(12),
        })
    }

    pub fn render(&mut self, hwnd: HWND, st: &RenderState, force: bool) {
        if st.px_width <= 0 || st.px_height <= 0 || st.tiles.is_empty() {
            return;
        }

        let has_temp = st.tiles.iter().any(|t| t.kind == TileKind::Temp);
        let has_net = st.tiles.iter().any(|t| t.kind == TileKind::Net);
        let has_disk = st.tiles.iter().any(|t| t.kind == TileKind::Disk);

        self.s_cpu.clear();
        let _ = write!(self.s_cpu, "{:.0}%", st.metrics.cpu_pct);
        self.s_ram.clear();
        let _ = write!(self.s_ram, "{:.0}%", st.metrics.ram_pct);

        self.s_gpu.clear();
        if st.tiles.iter().any(|t| t.kind == TileKind::Gpu) {
            if st.gpu.sleeping {
                self.s_gpu.push('\u{2014}');
            } else if st.gpu.valid {
                let _ = write!(self.s_gpu, "{:.0}%", st.gpu.pct);
            } else {
                self.s_gpu.push_str("--");
            }
        }

        self.s_cput.clear();
        self.s_gput.clear();
        if has_temp {
            if st.thermal.cpu_valid {
                let _ = write!(self.s_cput, "{:.0}\u{00B0}", st.thermal.cpu_c.round());
            } else {
                self.s_cput.push_str("--");
            }
            if st.thermal.gpu_sleeping {
                self.s_gput.push('\u{2014}');
            } else if st.thermal.gpu_valid {
                let _ = write!(self.s_gput, "{:.0}\u{00B0}", st.thermal.gpu_c.round());
            } else {
                self.s_gput.push_str("--");
            }
        }

        self.s_down.clear();
        self.s_up.clear();
        if has_net {
            format_rate_into(st.metrics.down_bps, &mut self.s_down);
            format_rate_into(st.metrics.up_bps, &mut self.s_up);
        }

        self.s_disk.clear();
        self.s_disk_lbl.clear();
        if has_disk {
            let lbl = std::str::from_utf8(&st.sys_drive_label).unwrap_or("C:");
            let _ = write!(self.s_disk_lbl, "SSD {}", lbl);
            if st.metrics.disk_free_gb >= 100.0 {
                let _ = write!(self.s_disk, "{:.0} GB", st.metrics.disk_free_gb);
            } else {
                let _ = write!(self.s_disk, "{:.1} GB", st.metrics.disk_free_gb);
            }
        }

        let mut h: u64 = 0xcbf29ce484222325;
        fnv_str(&mut h, &self.s_cpu);
        fnv_str(&mut h, &self.s_ram);
        fnv_str(&mut h, &self.s_cput);
        fnv_str(&mut h, &self.s_gput);
        fnv_str(&mut h, &self.s_gpu);
        fnv_u32(&mut h, st.gpu.pct as u32);
        fnv_str(&mut h, &self.s_down);
        fnv_str(&mut h, &self.s_up);
        fnv_str(&mut h, &self.s_disk);
        fnv_u32(&mut h, st.metrics.disk_used_pct as u32);
        fnv_u32(&mut h, st.hovered_tile as u32);
        fnv_u32(&mut h, st.pressed_tile as u32);
        fnv_u32(
            &mut h,
            (st.light_theme as u32)
                | ((st.glass_pill as u32) << 1)
                | ((st.tiles.len() as u32) << 4),
        );
        fnv_u32(&mut h, st.px_left as u32);
        fnv_u32(&mut h, st.px_top as u32);
        fnv_u32(&mut h, st.px_width as u32);
        fnv_u32(&mut h, st.px_height as u32);
        fnv_u32(&mut h, (st.scale * 100.0) as u32);

        if !force && h == self.last_hash {
            return;
        }
        self.last_hash = h;

        let scale = if st.scale > 0.1 { st.scale } else { 1.0 };
        if !self.canvas.ensure(st.px_width, st.px_height, scale) {
            return;
        }

        let dip_w = (st.px_width as f32) / scale;
        let dip_h = (st.px_height as f32) / scale;
        let light = st.light_theme;

        self.canvas.fill_hit_alpha();

        if st.glass_pill {
            self.canvas.fill_rounded_rect(
                0.5,
                0.5,
                dip_w - 1.0,
                dip_h - 1.0,
                5.0,
                if light {
                    Rgba::new(110, 255, 255, 255)
                } else {
                    Rgba::new(18, 255, 255, 255)
                },
            );
            self.canvas.stroke_rounded_rect(
                0.5,
                0.5,
                dip_w - 1.0,
                dip_h - 1.0,
                5.0,
                1.0,
                if light {
                    Rgba::new(20, 0, 0, 0)
                } else {
                    Rgba::new(24, 255, 255, 255)
                },
            );
        }

        if st.hovered_tile >= 0 && (st.hovered_tile as usize) < st.tiles.len() {
            let pressed = st.pressed_tile == st.hovered_tile;
            let tr = st.tiles[st.hovered_tile as usize];
            let plate_fill = if light {
                if pressed {
                    Rgba::new(115, 245, 247, 250)
                } else {
                    Rgba::new(158, 255, 255, 255)
                }
            } else if pressed {
                Rgba::new(14, 255, 255, 255)
            } else {
                Rgba::new(24, 255, 255, 255)
            };
            let plate_border = if light {
                if pressed {
                    Rgba::new(26, 0, 0, 0)
                } else {
                    Rgba::new(20, 0, 0, 0)
                }
            } else if pressed {
                Rgba::new(16, 255, 255, 255)
            } else {
                Rgba::new(24, 255, 255, 255)
            };
            self.canvas
                .fill_rounded_rect(tr.x + 0.5, 0.5, tr.w - 1.0, dip_h - 1.0, 4.0, plate_fill);
            self.canvas.stroke_rounded_rect(
                tr.x + 0.5,
                0.5,
                tr.w - 1.0,
                dip_h - 1.0,
                4.0,
                1.0,
                plate_border,
            );
        }

        let c_ink = if light {
            Rgba::new(235, 20, 20, 20)
        } else {
            Rgba::new(248, 255, 255, 255)
        };
        let c_muted = if light {
            Rgba::new(162, 24, 24, 24)
        } else {
            Rgba::new(176, 255, 255, 255)
        };
        let c_track = if light {
            Rgba::new(32, 0, 0, 0)
        } else {
            Rgba::new(40, 255, 255, 255)
        };
        let c_cpu = if light {
            Rgba::new(235, 0, 103, 192)
        } else {
            Rgba::new(255, 96, 205, 255)
        };
        let c_ram = if light {
            Rgba::new(235, 15, 123, 108)
        } else {
            Rgba::new(255, 76, 194, 176)
        };
        let c_down = if light {
            Rgba::new(235, 16, 124, 16)
        } else {
            Rgba::new(255, 108, 203, 95)
        };
        let c_up = if light {
            Rgba::new(235, 0, 103, 192)
        } else {
            Rgba::new(255, 96, 205, 255)
        };
        let c_gpu = if light {
            Rgba::new(235, 170, 46, 140)
        } else {
            Rgba::new(255, 236, 130, 214)
        };
        let c_disk = if light {
            Rgba::new(235, 91, 95, 199)
        } else {
            Rgba::new(255, 166, 169, 255)
        };

        for tile in st.tiles {
            match tile.kind {
                TileKind::Cpu => {
                    let accent = accent_for_usage(st.metrics.cpu_pct, c_cpu, light);
                    draw_ring_tile(
                        &mut self.canvas,
                        &mut self.text,
                        &self.f_lbl,
                        &self.f_val,
                        tile.x + 7.0,
                        dip_h,
                        "CPU",
                        &self.s_cpu,
                        st.metrics.cpu_pct,
                        accent,
                        c_track,
                        c_muted,
                        c_ink,
                    );
                }
                TileKind::Ram => {
                    let accent = accent_for_usage(st.metrics.ram_pct, c_ram, light);
                    draw_ring_tile(
                        &mut self.canvas,
                        &mut self.text,
                        &self.f_lbl,
                        &self.f_val,
                        tile.x + 7.0,
                        dip_h,
                        "RAM",
                        &self.s_ram,
                        st.metrics.ram_pct,
                        accent,
                        c_track,
                        c_muted,
                        c_ink,
                    );
                }
                TileKind::Gpu => {
                    let pct = if st.gpu.valid && !st.gpu.sleeping { st.gpu.pct } else { 0.0 };
                    let accent = accent_for_usage(pct, c_gpu, light);
                    draw_ring_tile(
                        &mut self.canvas,
                        &mut self.text,
                        &self.f_lbl,
                        &self.f_val,
                        tile.x + 7.0,
                        dip_h,
                        "GPU",
                        &self.s_gpu,
                        pct,
                        accent,
                        c_track,
                        c_muted,
                        c_ink,
                    );
                }
                TileKind::Temp => {
                    draw_temp_tile(
                        &mut self.canvas,
                        &mut self.text,
                        &self.f_lbl,
                        &self.f_temp_val,
                        tile.x + 7.0,
                        dip_h,
                        &self.s_cput,
                        &self.s_gput,
                        st.thermal,
                        light,
                        c_muted,
                        c_ink,
                    );
                }
                TileKind::Net => {
                    let nx = tile.x + 9.0;
                    let top_y = (dip_h - 29.0) * 0.5;
                    draw_arrow(&mut self.canvas, nx + 2.0, top_y + 7.5, true, c_down);
                    self.text.draw_text(
                        &mut self.canvas,
                        &self.f_net,
                        &self.s_down,
                        nx + 9.0,
                        top_y - 0.5,
                        78.0,
                        16.0,
                        c_ink,
                    );
                    draw_arrow(&mut self.canvas, nx + 2.0, top_y + 22.0, false, c_up);
                    self.text.draw_text(
                        &mut self.canvas,
                        &self.f_net,
                        &self.s_up,
                        nx + 9.0,
                        top_y + 14.0,
                        78.0,
                        16.0,
                        c_ink,
                    );
                }
                TileKind::Disk => {
                    let accent = accent_for_usage(st.metrics.disk_used_pct, c_disk, light);
                    draw_ring_tile(
                        &mut self.canvas,
                        &mut self.text,
                        &self.f_lbl,
                        &self.f_val,
                        tile.x + 7.0,
                        dip_h,
                        &self.s_disk_lbl,
                        &self.s_disk,
                        st.metrics.disk_used_pct,
                        accent,
                        c_track,
                        c_muted,
                        c_ink,
                    );
                }
            }
        }

        self.canvas.present(hwnd, st.px_left, st.px_top);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ring_tile(
    canvas: &mut Canvas,
    text: &mut TextEngine,
    f_lbl: &IDWriteTextFormat,
    f_val: &IDWriteTextFormat,
    x: f32,
    dip_h: f32,
    label: &str,
    value: &str,
    pct: f64,
    accent: Rgba,
    track: Rgba,
    muted: Rgba,
    ink: Rgba,
) {
    let r = 10.0f32;
    let cx = x + r;
    let cy = dip_h * 0.5;
    canvas.stroke_circle(cx, cy, r, 2.2, track);
    let sweep = (pct.clamp(0.0, 100.0) * 3.6) as f32;
    canvas.stroke_arc_top(cx, cy, r, 2.3, sweep, accent);

    let tx = x + 25.0;
    let top_y = (dip_h - 28.0) * 0.5;
    text.draw_text(canvas, f_lbl, label, tx, top_y, 56.0, 14.0, muted);
    text.draw_text(canvas, f_val, value, tx, top_y + 11.5, 56.0, 16.0, ink);
}

#[allow(clippy::too_many_arguments)]
fn draw_temp_tile(
    canvas: &mut Canvas,
    text: &mut TextEngine,
    f_lbl: &IDWriteTextFormat,
    f_val: &IDWriteTextFormat,
    x: f32,
    dip_h: f32,
    cpu_str: &str,
    gpu_str: &str,
    th: ThermalState,
    light: bool,
    muted: Rgba,
    ink: Rgba,
) {
    let mut peak = 0.0f64;
    let mut peak_is_gpu = false;
    if th.cpu_valid {
        peak = th.cpu_c;
    }
    if th.gpu_valid && !th.gpu_sleeping && th.gpu_c > peak {
        peak = th.gpu_c;
        peak_is_gpu = true;
    }
    let therm_col = accent_for_temp(if peak > 0.0 { peak } else { 45.0 }, peak_is_gpu, light);

    let icon_cx = x + 5.5;
    let icon_top = (dip_h - 20.0) * 0.5;
    draw_thermometer(
        canvas,
        icon_cx,
        icon_top,
        if peak > 0.0 { peak } else { 45.0 },
        therm_col,
        light,
    );

    let tx = x + 16.0;
    let top_y = (dip_h - 29.0) * 0.5;

    text.draw_text(canvas, f_lbl, "CPU", tx, top_y + 2.0, 26.0, 14.0, muted);
    let cpu_col = if th.cpu_valid && th.cpu_c >= 72.0 {
        accent_for_temp(th.cpu_c, false, light)
    } else {
        ink
    };
    text.draw_text(canvas, f_val, cpu_str, tx + 24.0, top_y, 38.0, 16.0, cpu_col);

    text.draw_text(canvas, f_lbl, "GPU", tx, top_y + 16.5, 26.0, 14.0, muted);
    let gpu_col = if th.gpu_sleeping || !th.gpu_valid {
        muted
    } else if th.gpu_c >= 70.0 {
        accent_for_temp(th.gpu_c, true, light)
    } else {
        ink
    };
    text.draw_text(
        canvas,
        f_val,
        gpu_str,
        tx + 24.0,
        top_y + 14.5,
        38.0,
        16.0,
        gpu_col,
    );
}

fn draw_thermometer(canvas: &mut Canvas, cx: f32, top_y: f32, temp_c: f64, fill_col: Rgba, light: bool) {
    let outline = if light {
        Rgba::new(148, 24, 24, 24)
    } else {
        Rgba::new(168, 255, 255, 255)
    };
    let fill_frac = ((temp_c - 25.0) / 70.0).clamp(0.18, 1.0) as f32;

    canvas.stroke_rounded_rect(cx - 2.2, top_y + 0.5, 4.4, 12.5, 2.2, 1.3, outline);
    canvas.stroke_circle(cx, top_y + 15.2, 4.0, 1.3, outline);

    let col_top = top_y + 12.5 - (fill_frac * 9.5);
    canvas.stroke_line(cx, col_top, cx, top_y + 14.8, 2.0, fill_col);
    canvas.fill_circle(cx, top_y + 15.2, 2.5, fill_col);
}

fn draw_arrow(canvas: &mut Canvas, cx: f32, cy: f32, down: bool, color: Rgba) {
    let d = if down { 1.0f32 } else { -1.0f32 };
    canvas.stroke_line(cx, cy - d * 3.8, cx, cy + d * 3.8, 1.5, color);
    canvas.stroke_line(cx - 2.8, cy + d * 0.9, cx, cy + d * 3.8, 1.5, color);
    canvas.stroke_line(cx + 2.8, cy + d * 0.9, cx, cy + d * 3.8, 1.5, color);
}

fn accent_for_usage(pct: f64, normal: Rgba, light: bool) -> Rgba {
    if pct >= 90.0 {
        if light {
            Rgba::new(240, 196, 43, 28)
        } else {
            Rgba::new(255, 255, 118, 118)
        }
    } else if pct >= 75.0 {
        if light {
            Rgba::new(240, 196, 108, 0)
        } else {
            Rgba::new(255, 255, 192, 67)
        }
    } else {
        normal
    }
}

fn accent_for_temp(temp_c: f64, is_gpu: bool, light: bool) -> Rgba {
    let hot = if is_gpu { 82.0 } else { 85.0 };
    let warm = if is_gpu { 70.0 } else { 72.0 };
    if temp_c >= hot {
        if light {
            Rgba::new(245, 196, 43, 28)
        } else {
            Rgba::new(255, 255, 118, 118)
        }
    } else if temp_c >= warm {
        if light {
            Rgba::new(245, 196, 108, 0)
        } else {
            Rgba::new(255, 255, 192, 67)
        }
    } else if light {
        Rgba::new(235, 0, 103, 192)
    } else {
        Rgba::new(255, 96, 205, 255)
    }
}

#[inline]
fn fnv_u32(h: &mut u64, v: u32) {
    for b in v.to_le_bytes() {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

#[inline]
fn fnv_str(h: &mut u64, s: &str) {
    for b in s.as_bytes() {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
    *h ^= 0xFF;
    *h = h.wrapping_mul(0x100000001b3);
}
