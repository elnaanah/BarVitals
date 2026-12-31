use std::cell::RefCell;
use std::ffi::c_void;
use windows::core::{implement, IUnknown, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteInlineObject,
    IDWritePixelSnapping_Impl, IDWriteTextFormat, IDWriteTextRenderer, IDWriteTextRenderer_Impl,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_MATRIX,
    DWRITE_MEASURING_MODE, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_STRIKETHROUGH,
    DWRITE_TEXTURE_CLEARTYPE_3x1, DWRITE_UNDERLINE,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

use crate::config::to_wide;

#[derive(Clone, Copy)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    #[inline]
    pub const fn new(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// Zero-WARP, Zero-D3D11 premultiplied 32bpp BGRA canvas backed by a persistent Win32 DIBSection.
/// Draws mathematically exact sub-pixel SDF vector geometry in pure Rust and renders Windows 11
/// typography via DirectWrite's 3x supersampled alpha texture (no d2d1.dll, no D3D10Warp.dll!).
pub struct Canvas {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            mem_dc: HDC::default(),
            dib: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
            scale: 1.0,
        }
    }

    pub fn ensure(&mut self, w: i32, h: i32, scale: f32) -> bool {
        self.scale = if scale > 0.1 { scale } else { 1.0 };
        if w <= 0 || h <= 0 {
            return false;
        }
        if self.width == w && self.height == h && !self.mem_dc.is_invalid() && !self.bits.is_null() {
            return true;
        }
        self.dispose();
        unsafe {
            let screen_dc = GetDC(HWND::default());
            let mem_dc = CreateCompatibleDC(screen_dc);
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;

            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = match CreateDIBSection(
                screen_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            ) {
                Ok(b) => b,
                Err(_) => {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(HWND::default(), screen_dc);
                    return false;
                }
            };
            let old_obj = SelectObject(mem_dc, HGDIOBJ(dib.0));
            let _ = ReleaseDC(HWND::default(), screen_dc);

            self.mem_dc = mem_dc;
            self.dib = dib;
            self.old_obj = old_obj;
            self.bits = bits as *mut u32;
            self.width = w;
            self.height = h;
            true
        }
    }

    pub fn clear(&mut self) {
        if self.bits.is_null() || self.width <= 0 || self.height <= 0 {
            return;
        }
        let len = (self.width as usize) * (self.height as usize);
        unsafe {
            std::ptr::write_bytes(self.bits, 0, len);
        }
    }

    /// Fill 1/255 alpha so layered window smoothly captures pointer hit-testing
    pub fn fill_hit_alpha(&mut self) {
        if self.bits.is_null() || self.width <= 0 || self.height <= 0 {
            return;
        }
        let len = (self.width as usize) * (self.height as usize);
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits, len) };
        px.fill(0x0101_0101);
    }

    #[inline]
    fn pixels_mut(&mut self) -> &mut [u32] {
        let len = (self.width as usize) * (self.height as usize);
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    /// Source-over blend of premultiplied BGRA color with extra coverage [0..1]
    #[inline]
    pub fn blend_pixel(&mut self, px: i32, py: i32, c: Rgba, cov: f32) {
        if px < 0 || py < 0 || px >= self.width || py >= self.height || cov <= 0.001 {
            return;
        }
        let sa = ((c.a as f32) * cov.min(1.0) + 0.5) as u32;
        if sa == 0 {
            return;
        }
        let idx = (py as usize) * (self.width as usize) + (px as usize);
        let dst = unsafe { *self.bits.add(idx) };
        let sr = (c.r as u32 * sa + 127) / 255;
        let sg = (c.g as u32 * sa + 127) / 255;
        let sb = (c.b as u32 * sa + 127) / 255;

        let out = if sa >= 255 {
            (255u32 << 24) | (sr << 16) | (sg << 8) | sb
        } else {
            let inv = 255 - sa;
            let da = (dst >> 24) & 0xFF;
            let dr = (dst >> 16) & 0xFF;
            let dg = (dst >> 8) & 0xFF;
            let db = dst & 0xFF;
            let oa = sa + (da * inv + 127) / 255;
            let or = sr + (dr * inv + 127) / 255;
            let og = sg + (dg * inv + 127) / 255;
            let ob = sb + (db * inv + 127) / 255;
            (oa.min(255) << 24) | (or.min(255) << 16) | (og.min(255) << 8) | ob.min(255)
        };
        unsafe {
            *self.bits.add(idx) = out;
        }
    }

    pub fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        let s = self.scale;
        let px0 = ((x * s).floor() as i32 - 1).max(0);
        let py0 = ((y * s).floor() as i32 - 1).max(0);
        let px1 = (((x + w) * s).ceil() as i32 + 1).min(self.width);
        let py1 = (((y + h) * s).ceil() as i32 + 1).min(self.height);

        let cx = (x + w * 0.5) * s;
        let cy = (y + h * 0.5) * s;
        let hx = (w * 0.5) * s;
        let hy = (h * 0.5) * s;
        let rr = (r * s).min(hx).min(hy);
        let bx = hx - rr;
        let by = hy - rr;

        for py in py0..py1 {
            let dy = ((py as f32 + 0.5) - cy).abs() - by;
            for px in px0..px1 {
                let dx = ((px as f32 + 0.5) - cx).abs() - bx;
                let sd = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - rr;
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        thickness: f32,
        c: Rgba,
    ) {
        let s = self.scale;
        let half_t = thickness * 0.5 * s;
        let pad = half_t.ceil() as i32 + 2;
        let px0 = ((x * s).floor() as i32 - pad).max(0);
        let py0 = ((y * s).floor() as i32 - pad).max(0);
        let px1 = (((x + w) * s).ceil() as i32 + pad).min(self.width);
        let py1 = (((y + h) * s).ceil() as i32 + pad).min(self.height);

        let cx = (x + w * 0.5) * s;
        let cy = (y + h * 0.5) * s;
        let hx = (w * 0.5) * s;
        let hy = (h * 0.5) * s;
        let rr = (r * s).min(hx).min(hy);
        let bx = hx - rr;
        let by = hy - rr;

        for py in py0..py1 {
            let dy = ((py as f32 + 0.5) - cy).abs() - by;
            for px in px0..px1 {
                let dx = ((px as f32 + 0.5) - cx).abs() - bx;
                let sd = (dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - rr).abs() - half_t;
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx_dip: f32, cy_dip: f32, r_dip: f32, c: Rgba) {
        let s = self.scale;
        let cx = cx_dip * s;
        let cy = cy_dip * s;
        let r = r_dip * s;
        let px0 = ((cx - r).floor() as i32 - 1).max(0);
        let py0 = ((cy - r).floor() as i32 - 1).max(0);
        let px1 = ((cx + r).ceil() as i32 + 1).min(self.width);
        let py1 = ((cy + r).ceil() as i32 + 1).min(self.height);

        for py in py0..py1 {
            let dy = (py as f32 + 0.5) - cy;
            for px in px0..px1 {
                let dx = (px as f32 + 0.5) - cx;
                let sd = dx.hypot(dy) - r;
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    pub fn stroke_circle(&mut self, cx_dip: f32, cy_dip: f32, r_dip: f32, thickness: f32, c: Rgba) {
        let s = self.scale;
        let cx = cx_dip * s;
        let cy = cy_dip * s;
        let r = r_dip * s;
        let half_t = thickness * 0.5 * s;
        let outer = r + half_t + 1.5;
        let px0 = ((cx - outer).floor() as i32).max(0);
        let py0 = ((cy - outer).floor() as i32).max(0);
        let px1 = ((cx + outer).ceil() as i32).min(self.width);
        let py1 = ((cy + outer).ceil() as i32).min(self.height);

        for py in py0..py1 {
            let dy = (py as f32 + 0.5) - cy;
            for px in px0..px1 {
                let dx = (px as f32 + 0.5) - cx;
                let sd = (dx.hypot(dy) - r).abs() - half_t;
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    /// Circular arc starting at 12 o'clock (-90 deg) clockwise by `sweep_deg`, with round endcaps.
    pub fn stroke_arc_top(
        &mut self,
        cx_dip: f32,
        cy_dip: f32,
        r_dip: f32,
        thickness: f32,
        sweep_deg: f32,
        c: Rgba,
    ) {
        if sweep_deg <= 0.5 {
            return;
        }
        if sweep_deg >= 359.0 {
            self.stroke_circle(cx_dip, cy_dip, r_dip, thickness, c);
            return;
        }

        let s = self.scale;
        let cx = cx_dip * s;
        let cy = cy_dip * s;
        let r = r_dip * s;
        let half_t = thickness * 0.5 * s;
        let outer = r + half_t + 1.5;
        let px0 = ((cx - outer).floor() as i32).max(0);
        let py0 = ((cy - outer).floor() as i32).max(0);
        let px1 = ((cx + outer).ceil() as i32).min(self.width);
        let py1 = ((cy + outer).ceil() as i32).min(self.height);

        let sweep_rad = sweep_deg.to_radians();
        let start_x = cx;
        let start_y = cy - r;
        let end_ang = -std::f32::consts::FRAC_PI_2 + sweep_rad;
        let end_x = cx + r * end_ang.cos();
        let end_y = cy + r * end_ang.sin();

        for py in py0..py1 {
            let fy = py as f32 + 0.5;
            let dy = fy - cy;
            for px in px0..px1 {
                let fx = px as f32 + 0.5;
                let dx = fx - cx;
                let dist_center = dx.hypot(dy);
                // Quick radial reject
                if (dist_center - r).abs() > half_t + 1.5 {
                    continue;
                }
                // Clockwise angle from 12 o'clock [0, 2*PI)
                let mut ang = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
                if ang < 0.0 {
                    ang += std::f32::consts::TAU;
                }
                let sd = if ang <= sweep_rad {
                    (dist_center - r).abs() - half_t
                } else {
                    let d1 = (fx - start_x).hypot(fy - start_y);
                    let d2 = (fx - end_x).hypot(fy - end_y);
                    d1.min(d2) - half_t
                };
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    pub fn stroke_line(
        &mut self,
        x0_dip: f32,
        y0_dip: f32,
        x1_dip: f32,
        y1_dip: f32,
        thickness: f32,
        c: Rgba,
    ) {
        let s = self.scale;
        let x0 = x0_dip * s;
        let y0 = y0_dip * s;
        let x1 = x1_dip * s;
        let y1 = y1_dip * s;
        let half_t = thickness * 0.5 * s;
        let pad = half_t + 1.5;

        let px0 = (x0.min(x1) - pad).floor().max(0.0) as i32;
        let py0 = (y0.min(y1) - pad).floor().max(0.0) as i32;
        let px1 = ((x0.max(x1) + pad).ceil() as i32).min(self.width);
        let py1 = ((y0.max(y1) + pad).ceil() as i32).min(self.height);

        let vx = x1 - x0;
        let vy = y1 - y0;
        let len_sq = vx * vx + vy * vy;

        for py in py0..py1 {
            let fy = py as f32 + 0.5;
            for px in px0..px1 {
                let fx = px as f32 + 0.5;
                let t = if len_sq > 1e-6 {
                    (((fx - x0) * vx + (fy - y0) * vy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let proj_x = x0 + t * vx;
                let proj_y = y0 + t * vy;
                let sd = (fx - proj_x).hypot(fy - proj_y) - half_t;
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32) {
        if self.mem_dc.is_invalid() || self.width <= 0 || self.height <= 0 {
            return;
        }
        unsafe {
            let screen_dc = GetDC(HWND::default());
            let pt_dst = POINT { x, y };
            let sz = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&sz),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ReleaseDC(HWND::default(), screen_dc);
        }
    }

    pub fn dispose(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                    self.old_obj = HGDIOBJ::default();
                }
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.dib.0));
                self.dib = HBITMAP::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.dispose();
    }
}

// --- DirectWrite-Only Glyph Rasterizer (Zero D2D1, Zero D3D10Warp, Zero D3D11) ---

struct DrawCtx {
    canvas: *mut Canvas,
    color: Rgba,
}

#[implement(IDWriteTextRenderer)]
struct DWriteCanvasRenderer {
    dwrite: IDWriteFactory,
    alpha_buf: RefCell<Vec<u8>>,
}

impl IDWritePixelSnapping_Impl for DWriteCanvasRenderer_Impl {
    fn IsPixelSnappingDisabled(&self, _ctx: *const c_void) -> windows::core::Result<BOOL> {
        Ok(BOOL(0))
    }

    fn GetCurrentTransform(
        &self,
        _ctx: *const c_void,
        transform: *mut DWRITE_MATRIX,
    ) -> windows::core::Result<()> {
        unsafe {
            if !transform.is_null() {
                *transform = DWRITE_MATRIX {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    dx: 0.0,
                    dy: 0.0,
                };
            }
        }
        Ok(())
    }

    fn GetPixelsPerDip(&self, ctx: *const c_void) -> windows::core::Result<f32> {
        unsafe {
            if ctx.is_null() {
                return Ok(1.0);
            }
            let dc = &*(ctx as *const DrawCtx);
            Ok((*dc.canvas).scale)
        }
    }
}

impl IDWriteTextRenderer_Impl for DWriteCanvasRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        ctx: *const c_void,
        baselineoriginx: f32,
        baselineoriginy: f32,
        measuringmode: DWRITE_MEASURING_MODE,
        glyphrun: *const DWRITE_GLYPH_RUN,
        _glyphrundescription: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _clientdrawingeffect: Option<&IUnknown>,
    ) -> windows::core::Result<()> {
        if ctx.is_null() || glyphrun.is_null() {
            return Ok(());
        }
        unsafe {
            let dc = &*(ctx as *const DrawCtx);
            let canvas = &mut *dc.canvas;
            let analysis = match self.dwrite.CreateGlyphRunAnalysis(
                glyphrun,
                canvas.scale,
                None,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                measuringmode,
                baselineoriginx,
                baselineoriginy,
            ) {
                Ok(a) => a,
                Err(_) => return Ok(()),
            };

            let bounds = match analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_CLEARTYPE_3x1) {
                Ok(b) => b,
                Err(_) => return Ok(()),
            };
            let tw = bounds.right - bounds.left;
            let th = bounds.bottom - bounds.top;
            if tw <= 0 || th <= 0 {
                return Ok(());
            }

            let needed = (tw as usize) * (th as usize) * 3;
            let mut buf = self.alpha_buf.borrow_mut();
            if buf.len() < needed {
                buf.resize(needed, 0);
            }
            if analysis
                .CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1, &bounds, &mut buf[..needed])
                .is_err()
            {
                return Ok(());
            }

            let c = dc.color;
            let cw = canvas.width;
            let ch = canvas.height;
            let pixels = canvas.pixels_mut();

            for row in 0..th {
                let py = bounds.top + row;
                if py < 0 || py >= ch {
                    continue;
                }
                let src_row = (row as usize) * (tw as usize) * 3;
                let dst_row = (py as usize) * (cw as usize);
                for col in 0..tw {
                    let px = bounds.left + col;
                    if px < 0 || px >= cw {
                        continue;
                    }
                    let si = src_row + (col as usize) * 3;
                    // 3x horizontally supersampled grayscale coverage
                    let cov = (buf[si] as u32 + buf[si + 1] as u32 + buf[si + 2] as u32 + 1) / 3;
                    if cov == 0 {
                        continue;
                    }
                    let sa = (c.a as u32 * cov + 127) / 255;
                    if sa == 0 {
                        continue;
                    }
                    let sr = (c.r as u32 * sa + 127) / 255;
                    let sg = (c.g as u32 * sa + 127) / 255;
                    let sb = (c.b as u32 * sa + 127) / 255;

                    let di = dst_row + (px as usize);
                    let dst = pixels[di];
                    let inv = 255 - sa;
                    let da = (dst >> 24) & 0xFF;
                    let dr = (dst >> 16) & 0xFF;
                    let dg = (dst >> 8) & 0xFF;
                    let db = dst & 0xFF;
                    let oa = sa + (da * inv + 127) / 255;
                    let or = sr + (dr * inv + 127) / 255;
                    let og = sg + (dg * inv + 127) / 255;
                    let ob = sb + (db * inv + 127) / 255;
                    pixels[di] =
                        (oa.min(255) << 24) | (or.min(255) << 16) | (og.min(255) << 8) | ob.min(255);
                }
            }
        }
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _ctx: *const c_void,
        _x: f32,
        _y: f32,
        _underline: *const DWRITE_UNDERLINE,
        _effect: Option<&IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _ctx: *const c_void,
        _x: f32,
        _y: f32,
        _strikethrough: *const DWRITE_STRIKETHROUGH,
        _effect: Option<&IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _ctx: *const c_void,
        _x: f32,
        _y: f32,
        _inlineobject: Option<&IDWriteInlineObject>,
        _issideways: BOOL,
        _isrighttoleft: BOOL,
        _effect: Option<&IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

pub struct TextEngine {
    pub dwrite: IDWriteFactory,
    renderer: IDWriteTextRenderer,
    w_buf: Vec<u16>,
}

impl TextEngine {
    pub fn new() -> windows::core::Result<Self> {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let renderer: IDWriteTextRenderer = DWriteCanvasRenderer {
            dwrite: dwrite.clone(),
            alpha_buf: RefCell::new(Vec::with_capacity(4096)),
        }
        .into();
        Ok(Self {
            dwrite,
            renderer,
            w_buf: Vec::with_capacity(128),
        })
    }

    pub fn pick_font_family(&self, candidates: &[&str]) -> String {
        unsafe {
            let mut coll: Option<IDWriteFontCollection> = None;
            if self.dwrite.GetSystemFontCollection(&mut coll, false).is_ok() {
                if let Some(c) = coll {
                    for &name in candidates {
                        let w = to_wide(name);
                        let mut idx = 0u32;
                        let mut exists = BOOL(0);
                        if c.FindFamilyName(PCWSTR(w.as_ptr()), &mut idx, &mut exists)
                            .is_ok()
                            && exists.as_bool()
                        {
                            return name.to_string();
                        }
                    }
                }
            }
        }
        "Segoe UI".to_string()
    }

    pub fn draw_text(
        &mut self,
        canvas: &mut Canvas,
        fmt: &IDWriteTextFormat,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        max_h: f32,
        color: Rgba,
    ) {
        self.w_buf.clear();
        self.w_buf.extend(text.encode_utf16());
        if self.w_buf.is_empty() {
            return;
        }
        unsafe {
            if let Ok(layout) = self
                .dwrite
                .CreateTextLayout(&self.w_buf, fmt, max_w, max_h)
            {
                let mut ctx = DrawCtx {
                    canvas: canvas as *mut Canvas,
                    color,
                };
                let _ = layout.Draw(
                    Some(&mut ctx as *mut DrawCtx as *const c_void),
                    &self.renderer,
                    x,
                    y,
                );
            }
        }
    }
}
