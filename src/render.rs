// Paint premultiplied BGRA straight into the transparent Win32 overlay.
#[cfg(any(debug_assertions, test))]
use crate::gesture::Pos;
mod labels;
#[cfg(test)]
mod perf;
use crate::{
    gesture::Gesture,
    model::{page_name, Action, Config},
};
use labels::{Sector, HUB};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::{
    core::w,
    Win32::{Foundation::*, Graphics::GdiPlus::*, UI::WindowsAndMessaging::*},
};

// The detail strip has up to three 18 px lines and 14 px padding.
pub const MAX_CAPTION: i32 = 3 * 18 + 14;

pub struct Overlay {
    hwnd: HWND,
    token: usize,
    frames: Frames,
    buffer: crate::layer::Buffer,
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
impl Overlay {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let hwnd = crate::layer::create(
                w!("ResolveWheel.Surface"),
                w!("ResolveWheel"),
                Some(overlay_proc),
                WS_EX_TOPMOST,
            )
            .ok_or("创建轮盘窗口失败")?;
            let mut token = 0;
            let cfg = GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..zeroed()
            };
            if GdiplusStartup(&mut token, &cfg, null_mut()) != 0 {
                DestroyWindow(hwnd);
                return Err("图形初始化失败".into());
            }
            Result::Ok(Self {
                hwnd,
                token,
                frames: Frames::default(),
                buffer: Default::default(),
            })
        }
    }
    pub fn warm_up(&mut self, actions: &[Action], cfg: &Config) {
        self.frames
            .get(cfg.radius as i32, None, actions, "common", cfg);
    }
    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }
    #[cfg(test)]
    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) != 0 }
    }
    pub fn show(&mut self, g: &Gesture, actions: &[Action], page: &str, cfg: &Config) -> bool {
        let n = 2 * g.radius + 12;
        let Some(base) = self.frames.get(g.radius, g.slot, actions, page, cfg) else {
            return false;
        };
        let pos = POINT {
            x: g.center.x - n / 2,
            y: g.center.y - n / 2 - if g.caption_above { base.caption } else { 0 },
        };
        let mut ok = self
            .buffer
            .update(self.hwnd, pos, n, n + base.caption, |frame| {
                base.compose(frame, g, g.caption_above)
            });
        unsafe {
            if ok && IsWindowVisible(self.hwnd) == 0 {
                // A hidden launcher may supply STARTUPINFO.wShowWindow. Do not
                // let that override the first display or activate this surface.
                ok = SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) != 0;
            }
            ok
        }
    }
}

fn blend(bg: u32, fg: u32, amount: f32) -> u32 {
    let weight = (amount.clamp(0., 1.) * 256.).round() as u32;
    let part = |mask: u32| (((bg & mask) * (256 - weight) + (fg & mask) * weight) >> 8) & mask;
    0xff000000 | part(0x00ff00ff) | part(0x0000ff00)
}

// Draw a high-contrast, antialiased pointer from the actual hub, independent
// of which wedge has focus. Work only in the bearing's bounding rectangle.
fn compose(base: &[u32], frame: &mut [u32], g: &Gesture, surface: &Surface) {
    frame.copy_from_slice(base);
    for (offset, pixels) in &surface.changes {
        frame[*offset..*offset + pixels.len()].copy_from_slice(pixels);
    }
    if g.slot.is_none() {
        return;
    }
    let c = g.radius + 6;
    let n = 2 * c;
    let scale = (g.radius as f32 / 200.).max(0.8);
    let dx = (g.pointer.x - g.center.x) as f32;
    let dy = (g.pointer.y - g.center.y) as f32;
    let distance = dx.hypot(dy);
    if distance < 1. {
        return;
    }
    let (ux, uy) = (dx / distance, dy / distance);
    let len = distance.min(g.radius as f32 - 9. * scale);
    let (ex, ey) = (ux * len, uy * len);
    let pad = (8. * scale).ceil() as i32;
    let axis = |end: f32| ((end as i32).min(0) - pad)..=((end as i32).max(0) + pad);
    let bounds = axis(ex);
    let width = 7.5 * scale;
    let stem_width = 2.3 * scale + 0.51;
    let hub = g.radius as f32 * HUB - scale;
    for y in axis(ey) {
        let py = y as f32 + 0.5;
        // Clip each scanline to the same cross-product band. Include a guard
        // pixel on both sides for rounding. Horizontal guides need no division.
        // Only the circular tip can extend beyond the line's antialiased stroke.
        let band = if (py - ey).abs() > 7. * scale + 0.51 {
            stem_width
        } else {
            width
        };
        let mut left = *bounds.start();
        let mut right = *bounds.end();
        if uy.abs() > 0.01 {
            let mid = py * ux / uy - 0.5;
            let span = band / uy.abs() + 1.;
            left = left.max((mid - span) as i32);
            right = right.min((mid + span) as i32);
        }
        for x in left..=right {
            let px = x as f32 + 0.5;
            let t = px * ux + py * uy;
            let cross = (px * uy - py * ux).abs();
            if cross > band || (px * px + py * py).sqrt() < hub {
                continue;
            }
            let tip = ((px - ex).powi(2) + (py - ey).powi(2)).sqrt();
            let stem = if (0.0..=len).contains(&t) && tip > 4.0 * scale {
                cross
            } else {
                f32::INFINITY
            };
            let line = (stem - 1.05 * scale).min((tip - 4.7 * scale).abs() - 1.05 * scale);
            let edge = line - 1.25 * scale;
            if edge >= 0.5 {
                continue;
            }
            let i = ((y + c) * n + x + c) as usize;
            // Avoid both dark and light lettering, regardless of theme.
            if surface.protected[i / 64] & (1 << (i % 64)) != 0 {
                continue;
            }
            let under = blend(frame[i], 0x080f12, 0.5 - edge);
            frame[i] = blend(under, surface.accent, 0.5 - line);
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            GdiplusShutdown(self.token);
        }
    }
}

#[derive(Clone, Copy)]
struct Palette {
    outer: u32,
    inner: u32,
    hub: u32,
    accent: u32,
}
fn palette(theme: &str) -> Palette {
    let (outer, inner, hub, accent) = match theme {
        "mint" => (0xff293131, 0xff354844, 0xff192220, 0xff73e3ca),
        "blue" => (0xff292f37, 0xff354454, 0xff191f26, 0xff86beff),
        "violet" => (0xff302d38, 0xff453e56, 0xff211e29, 0xffb9a1ff),
        _ => (0xff302f30, 0xff47413c, 0xff201e1e, 0xffffbb70),
    };
    Palette {
        outer,
        inner,
        hub,
        accent,
    }
}

// Cache only what is visible. Actions (including text and trusted scripts) are
// always resolved and rechecked by the input path, never retained here.
#[derive(Default)]
struct Frames {
    radius: i32,
    logical: u32,
    accent: u32,
    page: &'static str,
    preview: bool,
    slots: Vec<(String, String, bool)>,
    blocks: Vec<labels::Block>,
    scratch: Vec<u32>,
    recent: std::collections::VecDeque<(Option<usize>, Surface)>,
}
impl Frames {
    fn get(
        &mut self,
        radius: i32,
        sel: Option<usize>,
        actions: &[Action],
        page: &str,
        cfg: &Config,
    ) -> Option<&Surface> {
        if actions.len() != 24 || radius < 1 || sel.is_some_and(|i| i >= 24) {
            return None;
        }
        let title = page_name(page);
        let accent = palette(&cfg.theme).accent;
        if self.radius != radius
            || self.logical != cfg.radius
            || self.accent != accent
            || self.page != title
            || self.preview != cfg.preview
            || !self
                .slots
                .iter()
                .map(|(s, k, e)| (s.as_str(), k.as_str(), *e))
                .eq(actions
                    .iter()
                    .map(|a| (a.label.as_str(), a.key.as_str(), a.enabled())))
        {
            *self = Self {
                radius,
                logical: cfg.radius,
                accent,
                page: title,
                preview: cfg.preview,
                slots: actions
                    .iter()
                    .map(|a| (a.label.clone(), a.key.clone(), a.enabled()))
                    .collect(),
                ..Self::default()
            };
        }
        if let Some(i) = self.recent.iter().position(|(slot, _)| *slot == sel) {
            let hit = self.recent.remove(i)?;
            self.recent.push_front(hit);
        } else {
            let mut base = Surface::default();
            if !base.paint(sel, actions, cfg, self) {
                return None;
            }
            // Retain one full square and only the changed runs per selection.
            // Large monitors can keep fewer recently used selections.
            let n = (2 * radius + 12) as usize;
            let (square, strip) = self.scratch.split_at(n * n);
            base.strip
                .extend_from_slice(&strip[..n * base.caption as usize]);
            if let Some((_, first)) = self.recent.front() {
                base.pixels = first.pixels.clone();
                base.record_changes(square);
            } else {
                base.pixels = Rc::new(square.to_vec());
            }
            let mut bytes = n * n * 4 + base.bytes();
            for (_, previous) in &self.recent {
                bytes += previous.bytes();
            }
            while bytes > 24 * 1024 * 1024 && !self.recent.is_empty() {
                bytes -= self.recent.pop_back()?.1.bytes();
            }
            self.recent.push_front((sel, base));
        }
        self.recent.front().map(|(_, frame)| frame)
    }
}

#[derive(Default)]
struct Surface {
    pixels: Rc<Vec<u32>>,
    changes: Vec<(usize, Box<[u32]>)>,
    strip: Vec<u32>,
    protected: Vec<u64>,
    accent: u32,
    caption: i32,
}
impl Surface {
    fn record_changes(&mut self, square: &[u32]) {
        // Coalesce adjacent changed blocks. This also handles a final short block.
        let mut start = None;
        for (i, (a, b)) in square.chunks(32).zip(self.pixels.chunks(32)).enumerate() {
            if a != b {
                start.get_or_insert(i * 32);
            } else if let Some(from) = start.take() {
                self.changes.push((from, square[from..i * 32].into()));
            }
        }
        if let Some(from) = start {
            self.changes.push((from, square[from..].into()));
        }
    }
    fn bytes(&self) -> usize {
        let changed: usize = self.changes.iter().map(|(_, v)| v.len()).sum();
        (changed + self.strip.capacity()) * 4
            + self.protected.capacity() * 8
            + self.changes.capacity() * std::mem::size_of::<(usize, Box<[u32]>)>()
    }
    fn compose(&self, frame: &mut [u32], g: &Gesture, above: bool) {
        let n = (g.radius * 2 + 12) as usize;
        let square = n * n;
        let extra = n * self.caption as usize;
        let offset = if above { extra } else { 0 };
        let caption = if above { 0 } else { square };
        frame[caption..caption + extra].copy_from_slice(&self.strip);
        compose(
            &self.pixels[..square],
            &mut frame[offset..offset + square],
            g,
            self,
        );
    }
}

struct Paint<'a> {
    g: *mut GpGraphics,
    c: f32,
    scale: f32,
    brush: *mut GpSolidFill,
    pen: *mut GpPen,
    family: *mut GpFontFamily,
    metric: *mut GpFont,
    fmt: *mut GpStringFormat,
    protected: &'a mut [u64],
}
impl Paint<'_> {
    unsafe fn brush(&self, color: u32) -> *mut GpBrush {
        GdipSetSolidFillColor(self.brush, color);
        self.brush.cast()
    }
    unsafe fn disk(&self, r: f32, color: u32) {
        GdipFillEllipse(
            self.g,
            self.brush(color),
            self.c - r,
            self.c - r,
            r * 2.,
            r * 2.,
        );
    }
    unsafe fn ems(&self, s: &str) -> f32 {
        let text = wide(s);
        let mut bounds = zeroed::<RectF>();
        let area = RectF {
            X: 0.,
            Y: 0.,
            Width: 16384.,
            Height: 512.,
        };
        if GdipMeasureString(
            self.g,
            text.as_ptr(),
            -1,
            self.metric,
            &area,
            self.fmt,
            &mut bounds,
            null_mut(),
            null_mut(),
        ) != 0
        {
            return s.chars().count() as f32;
        }
        bounds.Width / 100.
    }
    // Positions use logical coordinates relative to the centre. Reserve the
    // entire line for the guide, including spaces and dark text on light fill.
    unsafe fn text(&mut self, x: f32, y: f32, s: &str, size: f32, bold: bool, color: u32) {
        let (x, y, px) = (x * self.scale, y * self.scale, size * self.scale);
        let mut font = null_mut();
        if GdipCreateFont(self.family, px, i32::from(bold), UnitPixel, &mut font) != 0 {
            return;
        }
        let half = self.ems(s) * px / 2. + 3. * self.scale;
        let h = px * 0.65 + self.scale;
        // Mark the protected pixel centres once, instead of rechecking all
        // 24 labels at every pixel of every pointer move.
        let n = 2 * self.c as usize;
        let range = |start: f32, extent: f32| {
            let lo = (start - 0.5).ceil() as i32;
            let hi = (start + extent - 0.5).floor() as i32 + 1;
            let clip = |i: i32| (i + self.c as i32).clamp(0, n as i32) as usize;
            clip(lo)..clip(hi)
        };
        let cols = range(x - half, 2. * half);
        for row in range(y - h, 2. * h) {
            for i in row * n + cols.start..row * n + cols.end {
                self.protected[i / 64] |= 1 << (i % 64);
            }
        }
        let rect = RectF {
            X: x,
            Y: self.c + y - 1.5 * px,
            Width: self.c * 2.,
            Height: 3. * px,
        };
        GdipDrawString(
            self.g,
            wide(s).as_ptr(),
            -1,
            font,
            &rect,
            self.fmt,
            self.brush(color),
        );
        GdipDeleteFont(font);
    }
    // Annular wedges with a constant-width gutter. Each rounded corner is a
    // quadratic Bezier expressed with the cubic controls accepted by GDI+.
    unsafe fn wedge(&self, sector: &Sector, r: f32, color: u32, selected: bool, accent: u32) {
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != 0 {
            return;
        }
        let gap = r * 0.010;
        let corner = r * 0.031;
        let (lo, hi) = (sector.inside + gap, sector.outside - gap);
        let angle = sector.angle - std::f32::consts::FRAC_PI_2;
        let left = angle - sector.half;
        let right = angle + sector.half;
        let point = |a: f32, d: f32| (self.c + d * a.cos(), self.c + d * a.sin());
        let round = |from: (f32, f32), via: (f32, f32), to: (f32, f32)| {
            GdipAddPathBezier(
                path,
                from.0,
                from.1,
                (from.0 + 2. * via.0) / 3.,
                (from.1 + 2. * via.1) / 3.,
                (to.0 + 2. * via.0) / 3.,
                (to.1 + 2. * via.1) / 3.,
                to.0,
                to.1,
            );
        };
        let arc = |rad: f32, a: f32, b: f32| {
            GdipAddPathArc(
                path,
                self.c - rad,
                self.c - rad,
                rad * 2.,
                rad * 2.,
                a.to_degrees(),
                (b - a).to_degrees(),
            );
        };
        let (a, b) = (left + gap / hi, right - gap / hi);
        let (u, v) = (left + gap / lo, right - gap / lo);
        arc(hi, a + corner / hi, b - corner / hi);
        round(
            point(b - corner / hi, hi),
            point(b, hi),
            point(b, hi - corner),
        );
        round(
            point(v, lo + corner),
            point(v, lo),
            point(v - corner / lo, lo),
        );
        arc(lo, v - corner / lo, u + corner / lo);
        round(
            point(u + corner / lo, lo),
            point(u, lo),
            point(u, lo + corner),
        );
        round(
            point(a, hi - corner),
            point(a, hi),
            point(a + corner / hi, hi),
        );
        GdipClosePathFigure(path);
        let mut rect: RectF = zeroed();
        let mut grad = null_mut();
        GdipGetPathWorldBounds(path, &mut rect, null(), null());
        let light = blend(color, 0xffffff, if selected { 0.17 } else { 0.033 });
        if GdipCreateLineBrushFromRect(
            &rect,
            light,
            blend(color, 0, 0.07),
            LinearGradientModeForwardDiagonal,
            WrapModeTile,
            &mut grad,
        ) == 0
        {
            GdipFillPath(self.g, grad.cast(), path);
            GdipDeleteBrush(grad.cast());
        } else {
            GdipFillPath(self.g, self.brush(color), path);
        }
        GdipSetPenColor(self.pen, if selected { light } else { 0x22fff6ec });
        GdipDrawPath(self.g, self.pen, path);
        GdipDeletePath(path);
        if selected {
            let rad = r * HUB - 1.;
            GdipSetPenColor(self.pen, accent);
            GdipSetPenWidth(self.pen, 2. * self.scale);
            GdipDrawArc(
                self.g,
                self.pen,
                self.c - rad,
                self.c - rad,
                rad * 2.,
                rad * 2.,
                left.to_degrees() + 1.,
                (right - left).to_degrees() - 2.,
            );
            GdipSetPenWidth(self.pen, self.scale);
            let (x, y) = point(angle, sector.outside);
            let dot = (r * 0.012).clamp(2., 5.);
            GdipFillEllipse(
                self.g,
                self.brush(accent),
                x - dot,
                y - dot,
                dot * 2.,
                dot * 2.,
            );
        }
    }

    // Name first. When only the key fits, keep it at the centre and put
    // the complete name in a separate non-interactive strip.
    unsafe fn hub(&mut self, r: f32, name: &str, key: &str, accent: u32) -> bool {
        let width = r * 0.285;
        let min = 11.;
        let max = (0.061 * r).clamp(12., 17.);
        let one = (width / self.ems(name)).min(max);
        let key_size = (width / self.ems(key)).min((r * 0.05).clamp(11., 14.));
        let key_ok = !key.is_empty() && key_size >= 10.;
        let white = 0xfff8f6f3;
        let mut missing = !key.is_empty() && !key_ok;
        if one >= min {
            self.text(
                0.,
                if key_ok { -r * 0.045 } else { 0. },
                name,
                one,
                true,
                white,
            );
        } else {
            let two = labels::split(name, 2);
            let longest = two.iter().map(|line| self.ems(line)).fold(0., f32::max);
            let size = (width / longest).min((r * 0.052).clamp(11., 15.));
            if size >= min && two.len() == 2 && (!key_ok || r >= 190.) {
                let y = if key_ok { -size * 1.17 } else { -size * 0.6 };
                for (j, line) in two.iter().enumerate() {
                    self.text(0., y + size * 1.2 * j as f32, line, size, true, white);
                }
                if key_ok {
                    self.text(0., size * 1.4, key, key_size, false, accent)
                }
                return missing;
            }
            missing = true;
            if key_ok {
                self.text(0., 0., key, key_size, true, accent)
            } else {
                self.text(0., 0., "•••", 12., true, accent)
            }
            return missing;
        }
        if key_ok {
            self.text(0., r * 0.054, key, key_size, false, accent)
        }
        missing
    }

    unsafe fn caption(&mut self, name: &str, key: &str, r: f32, colors: Palette) -> i32 {
        let text = if key.is_empty() {
            name.to_owned()
        } else {
            format!("{name}   ·   {key}")
        };
        let w = r * 1.86;
        let mut size = 14.;
        let mut lines = vec![text.as_str()];
        for count in 1..=3 {
            lines = labels::split(&text, count);
            let longest = lines.iter().map(|line| self.ems(line)).fold(0., f32::max);
            size = (w / longest).min(14.);
            if size >= 11. {
                break;
            }
        }
        let height = (lines.len() as f32 * 18. + 14.) * self.scale;
        let y = self.c * 2.;
        let x = 4. * self.scale;
        let width = y - 2. * x;
        GdipFillRectangle(self.g, self.brush(colors.hub), x, y, width, height);
        GdipFillRectangle(
            self.g,
            self.brush(colors.accent),
            x,
            y,
            3. * self.scale,
            height,
        );
        for (j, line) in lines.iter().enumerate() {
            self.text(
                0.,
                self.c / self.scale + 16. + 18. * j as f32,
                line,
                size,
                true,
                0xfff7f6f4,
            );
        }
        height.ceil() as i32
    }
}

impl Surface {
    fn paint(
        &mut self,
        sel: Option<usize>,
        actions: &[Action],
        cfg: &Config,
        frames: &mut Frames,
    ) -> bool {
        let radius = frames.radius;
        let blocks = &mut frames.blocks;
        let pixels = &mut frames.scratch;
        let size = 2 * radius + 12;
        let logical = cfg.radius as f32;
        let r = radius as f32;
        let scale = r / logical;
        let colors = palette(&cfg.theme);
        self.accent = colors.accent;
        self.protected = vec![0; ((size * size) as usize).div_ceil(64)];
        let height = size + (MAX_CAPTION as f32 * scale).ceil() as i32;
        pixels.resize((size * height) as usize, 0);
        pixels.fill(0);
        unsafe {
            let mut bitmap = null_mut();
            if GdipCreateBitmapFromScan0(
                size,
                height,
                size * 4,
                0x000E200B,
                pixels.as_mut_ptr().cast(),
                &mut bitmap,
            ) != 0
            {
                return false;
            }
            let mut g = null_mut();
            if GdipGetImageGraphicsContext(bitmap.cast(), &mut g) != 0 {
                GdipDisposeImage(bitmap.cast());
                return false;
            }
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
            let mut family = null_mut();
            let mut fmt = null_mut();
            let mut brush = null_mut();
            let mut pen = null_mut();
            let mut metric = null_mut();
            for font in [
                w!("Microsoft YaHei UI"),
                w!("Microsoft YaHei"),
                w!("Segoe UI"),
            ] {
                if GdipCreateFontFamilyFromName(font, null_mut(), &mut family) == 0 {
                    break;
                }
            }
            let ok = !family.is_null()
                && GdipStringFormatGetGenericTypographic(&mut fmt) == 0
                && GdipCreateSolidFill(0xff18191b, &mut brush) == 0
                && GdipCreatePen1(0xffffffff, scale, UnitPixel, &mut pen) == 0
                && GdipCreateFont(family, 100., 1, UnitPixel, &mut metric) == 0;
            if ok {
                GdipSetStringFormatFlags(fmt, StringFormatFlagsNoWrap | StringFormatFlagsNoClip);
                GdipSetStringFormatAlign(fmt, StringAlignmentCenter);
                GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
                let mut p = Paint {
                    g,
                    c: size as f32 / 2.,
                    scale,
                    brush,
                    pen,
                    family,
                    metric,
                    fmt,
                    protected: &mut self.protected,
                };
                p.disk(r + 4., 0x49000000);
                p.disk(r + 2., blend(colors.outer, 0xffffff, 0.17));
                p.disk(r + 1., 0xff141416);
                p.disk(r * HUB, blend(colors.hub, 0xffffff, 0.21));
                p.disk(r * HUB - scale, colors.hub);
                for (i, a) in actions.iter().enumerate() {
                    let active = sel == Some(i);
                    let bg = if i < 8 { colors.inner } else { colors.outer };
                    let (fill, fg) = match (active, a.enabled()) {
                        (true, true) => (colors.accent, 0xff201b18),
                        (true, false) => (0xff70413f, 0xffffdfd5),
                        (false, true) => (bg, 0xfffaf7f4),
                        (false, false) => (bg, 0xffaaa7a5),
                    };
                    let mark = if a.enabled() {
                        colors.accent
                    } else {
                        0xffff9388
                    };
                    p.wedge(&Sector::new(i, r), r, fill, active, mark);
                    if i == blocks.len() {
                        blocks.push(labels::layout(&a.label, i, logical, |s| p.ems(s)));
                    }
                    let block = &blocks[i];
                    for (j, line) in block.lines.iter().enumerate() {
                        p.text(
                            block.x,
                            block.y + j as f32 * labels::leading(block.font),
                            line,
                            block.font,
                            true,
                            fg,
                        );
                    }
                }
                if let Some(i) = sel {
                    let a = &actions[i];
                    let accent = if a.enabled() {
                        colors.accent
                    } else {
                        0xffffa7a2
                    };
                    let name = a.label.trim();
                    let key = if name == a.key { "" } else { a.key.as_str() };
                    if p.hub(logical, name, key, accent) || blocks[i].clipped {
                        self.caption = p.caption(name, key, logical, colors);
                    }
                } else {
                    p.hub(
                        logical,
                        frames.page,
                        if cfg.preview { "试运行" } else { "取消" },
                        colors.accent,
                    );
                }
            }
            if !metric.is_null() {
                GdipDeleteFont(metric);
            }
            if !family.is_null() {
                GdipDeleteFontFamily(family);
            }
            if !pen.is_null() {
                GdipDeletePen(pen);
            }
            if !brush.is_null() {
                GdipDeleteBrush(brush.cast());
            }
            if !fmt.is_null() {
                GdipDeleteStringFormat(fmt);
            }
            GdipDeleteGraphics(g);
            GdipDisposeImage(bitmap.cast());
            ok
        }
    }
}
#[cfg(debug_assertions)]
pub fn snapshot() -> Result<(), String> {
    use crate::model::*;
    let _overlay = Overlay::new()?;
    let mut cfg = Config::default();
    let b = crate::sync::read_bindings().0;
    let m = catalog(&b, false);
    let mut frames = Frames::default();
    let mut frame = Vec::new();
    for (p, theme, r, pointer) in [
        ("edit", "amber", 200, Pos { x: -84, y: 54 }),
        ("color", "amber", 200, Pos { x: 171, y: 60 }),
        ("edit", "mint", 160, Pos { x: 80, y: 0 }),
        ("color", "blue", 260, Pos { x: -85, y: 200 }),
        ("edit", "violet", 300, Pos { x: 150, y: -150 }),
        ("edit", "amber", 260, Pos { x: -198, y: 78 }),
    ] {
        let size = (2 * r + 12) as usize;
        cfg.radius = r as u32;
        cfg.theme = theme.into();
        let mut g = Gesture {
            mode: crate::gesture::Mode::Tap,
            origin: Pos::default(),
            center: Pos::default(),
            pointer,
            radius: r,
            caption_above: false,
            threshold: 12.,
            slot: None,
        };
        g.update(pointer);
        let mut slots: Vec<_> = (0..24)
            .map(|i| resolve_slot(i, &cfg, &m, p, true))
            .collect();
        if theme == "violet" {
            slots[g.slot.unwrap()].label = "自定义长名称 · 时间线片段批量标记与颜色调整".into();
        }
        let start = std::time::Instant::now();
        let surface = frames.get(r, g.slot, &slots, p, &cfg).ok_or("绘制失败")?;
        frame.resize(size * (size + surface.caption as usize), 0);
        surface.compose(&mut frame, &g, false);
        println!("{p} {theme} {r} paint + guide {:?}", start.elapsed());
        let data: Vec<_> = frame.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
        let stem = if r == 200 {
            p.to_owned()
        } else {
            format!("{p}-{theme}-{r}")
        };
        std::fs::write(format!("target/{stem}.bgra"), data).map_err(|e| e.to_string())?;
    }
    Result::Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_themes_scale_and_full_alias_does_not_move_the_wheel() {
        use crate::model::*;
        let _overlay = Overlay::new().unwrap();
        let mut cfg = Config::default();
        let map = catalog(&crate::keymap::Bindings::new(), false);
        let mut actions: Vec<_> = (0..24)
            .map(|i| resolve_slot(i, &cfg, &map, "edit", false))
            .collect();
        actions[0] = resolve("chord:Ctrl+M", &cfg, &map, "edit", false);
        actions[0].label = "添加标记".into();
        let mut frames = Frames::default();
        for (theme, logical, physical) in [
            ("amber", 200, 200),
            ("mint", 160, 160),
            ("blue", 260, 390),
            ("violet", 300, 600),
        ] {
            cfg.theme = theme.into();
            cfg.radius = logical;
            let n = 2 * physical as usize + 12;
            let surface = frames
                .get(physical, Some(0), &actions, "edit", &cfg)
                .unwrap();
            assert_eq!(surface.caption, 0);
            let pixel = surface.pixels[(n / 2 - physical as usize / 4) * n + n / 2];
            let accent = palette(theme).accent;
            for channel in [0, 8, 16] {
                assert!(((pixel >> channel) & 255).abs_diff((accent >> channel) & 255) < 40);
            }
        }
        cfg.radius = 160;
        actions[0].label = "剪辑模板".repeat(8);
        let surface = frames.get(160, Some(0), &actions, "edit", &cfg).unwrap();
        assert!(surface.caption > 0);
        let extra = surface.caption as usize * 332;
        let mut above = vec![0; 332 * 332 + extra];
        let mut below = above.clone();
        let mut gesture = Gesture {
            origin: Pos::default(),
            center: Pos::default(),
            pointer: Pos::default(),
            slot: None,
            mode: crate::gesture::Mode::Tap,
            radius: 160,
            caption_above: false,
            threshold: 12.,
        };
        gesture.update(Pos { x: 0, y: -70 });
        surface.compose(&mut above, &gesture, true);
        surface.compose(&mut below, &gesture, false);
        assert_eq!(&above[extra..], &below[..332 * 332]);
        assert_eq!(&above[..extra], &below[332 * 332..]);
        assert!(above[..extra].contains(&palette(&cfg.theme).accent));
    }
    #[test]
    fn cache_matches_fresh_paint_across_layout_changes_and_eviction() {
        use crate::model::*;
        let _overlay = Overlay::new().unwrap();
        let mut cfg = Config::default();
        let map = catalog(&crate::keymap::Bindings::new(), false);
        let mut actions: Vec<_> = (0..24)
            .map(|i| resolve_slot(i, &cfg, &map, "edit", false))
            .collect();
        actions[0] = resolve("chord:Ctrl+M", &cfg, &map, "edit", false);
        let mut frames = Frames::default();
        let mut page = "edit";
        let mut radius = 200;
        for step in 0..=10 {
            match step {
                1 => actions[0].key = "F8".into(),
                2 => actions[0].label = "剪辑模板".repeat(8),
                3 => actions[0].target = Target::Disabled,
                4 => page = "color",
                5 => cfg.preview = true,
                6 => cfg.theme = "blue".into(),
                7 => radius = 250,
                8 => cfg.radius = 257,
                9 => radius = 800,
                10 => radius = 160,
                _ => (),
            }
            let n = 2 * radius as usize + 12;
            for slot in [None, Some(0), Some(12), Some(0), None] {
                let g = Gesture {
                    origin: Pos::default(),
                    center: Pos::default(),
                    pointer: match slot {
                        Some(0) => Pos {
                            x: 1,
                            y: -radius / 3,
                        },
                        Some(_) => Pos {
                            x: radius * 3 / 4,
                            y: 1,
                        },
                        None => Pos::default(),
                    },
                    radius,
                    slot,
                    mode: crate::gesture::Mode::Tap,
                    caption_above: step % 2 == 0,
                    threshold: 12.,
                };
                let draw = |cache: &mut Frames| {
                    let surface = cache.get(radius, slot, &actions, page, &cfg).unwrap();
                    let mut pixels = vec![0; n * (n + surface.caption as usize)];
                    surface.compose(&mut pixels, &g, g.caption_above);
                    pixels
                };
                assert!(
                    draw(&mut frames) == draw(&mut Frames::default()),
                    "step {step}, slot {slot:?}"
                );
            }
            if step == 9 {
                for i in 0..24 {
                    frames.get(radius, Some(i), &actions, page, &cfg).unwrap();
                }
                assert!(frames.recent.len() < 24);
                assert!(frames.get(radius, None, &actions, page, &cfg).is_some());
            }
        }
    }

    #[test]
    fn guide_tracks_within_a_slot_and_resets_on_cancel() {
        let mut g = Gesture {
            mode: crate::gesture::Mode::Drag,
            origin: Pos::default(),
            center: Pos::default(),
            pointer: Pos::default(),
            radius: 200,
            caption_above: false,
            threshold: 12.,
            slot: None,
        };
        let mut surface = Surface {
            accent: 0xffffbb70,
            protected: vec![0; (412usize * 412).div_ceil(64)],
            ..Surface::default()
        };
        for row in [205, 206] {
            for i in row * 412 + 206 + 47..row * 412 + 206 + 51 {
                surface.protected[i / 64] |= 1 << (i % 64);
            }
        }
        let mut base = vec![0xff232323_u32; 412 * 412];
        let center = 206 * 412 + 206;
        base[center + 49] = 0xffe4e4e4;
        let mut frame = base.clone();
        g.update(Pos { x: 150, y: 0 });
        compose(&base, &mut frame, &g, &surface);
        assert_eq!(g.slot, Some(12));
        assert_eq!(frame[center + 49], base[center + 49]);
        assert_eq!(frame[center + 60], surface.accent);
        g.update(Pos { x: 150, y: 21 });
        compose(&base, &mut frame, &g, &surface);
        assert_eq!(g.slot, Some(12));
        assert_eq!(frame[center + 60], base[center + 60]);
        assert_ne!(frame[center + 60 + 412 * 8], base[center + 60 + 412 * 8]);
        g.update(Pos::default());
        compose(&base, &mut frame, &g, &surface);
        assert_eq!(frame, base);
        for radius in [100, 160, 300, 600] {
            let n = (2 * radius + 12) as usize;
            let bg = vec![0xff202020; n * n];
            surface.protected = vec![0; (n * n).div_ceil(64)];
            frame.resize(n * n, 0);
            g.radius = radius;
            for dir in [(0, 1), (-1, 0), (0, -1), (1, 0)] {
                g.update(Pos {
                    x: dir.0 * radius * 5 / 4,
                    y: dir.1 * radius * 5 / 4,
                });
                compose(&bg, &mut frame, &g, &surface);
                assert_eq!(frame[n * n / 2 + n / 2], bg[n * n / 2 + n / 2]);
                assert_ne!(frame, bg);
                assert_eq!(frame[0], bg[0]);
            }
        }
    }
}
