//! Brief, click-through feedback confined to the active Resolve workspace.
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::IsWindowEnabled,
            WindowsAndMessaging::*,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds(i32, i32, i32, i32);

fn position(origin: POINT, width: i32, height: i32, dpi: i32) -> Option<Bounds> {
    if !(48..=960).contains(&dpi) {
        return None;
    }
    let scale = |dip| (dip * dpi + 48) / 96;
    let w = scale(368).min(width - scale(24));
    let h = scale(40);
    let top = height - scale(48) - h;
    (w >= scale(160) && top >= 0).then_some(Bounds(
        origin.x + (width - w) / 2,
        origin.y + top,
        w,
        h,
    ))
}

fn bounds(owner: HWND) -> Option<Bounds> {
    unsafe {
        if owner.is_null()
            || GetForegroundWindow() != owner
            || IsWindowVisible(owner) == 0
            || IsIconic(owner) != 0
            || IsWindowEnabled(owner) == 0
        {
            return None;
        }
        let (origin, rect) = crate::platform::client_area(owner)?;
        position(
            origin,
            rect.right,
            rect.bottom,
            GetDpiForWindow(owner) as i32,
        )
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as _,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
        WM_PAINT => {
            let mut paint = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut r = zeroed();
            let mut text = [0u16; 45];
            let len = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
            if !dc.is_null() && GetClientRect(hwnd, &mut r) != 0 {
                let brush = GetStockObject(DC_BRUSH);
                SetDCBrushColor(dc, 0x272422);
                FillRect(dc, &r, brush);
                SetDCBrushColor(dc, 0xbcd064);
                FrameRect(dc, &r, brush);
                let font = CreateFontW(
                    -(r.bottom * 15 / 40),
                    0,
                    0,
                    0,
                    FW_MEDIUM as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.into(),
                    0,
                    0,
                    ANTIALIASED_QUALITY.into(),
                    0,
                    w!("Microsoft YaHei UI"),
                );
                let old = SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0xf5f4ef);
                InflateRect(&mut r, -r.bottom / 5, 0);
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    len,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                DeleteObject(font);
            }
            EndPaint(hwnd, &paint);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub struct Notice {
    hwnd: HWND,
    visible: Option<(HWND, Bounds, Instant)>,
}
impl Notice {
    pub fn new() -> Option<Self> {
        unsafe {
            let hwnd = crate::layer::create(w!("ResolveWheel.Notice"), w!(""), Some(proc), 0)?;
            let notice = Self {
                hwnd,
                visible: None,
            };
            (SetLayeredWindowAttributes(hwnd, 0, 248, LWA_ALPHA) != 0).then_some(notice)
        }
    }

    pub fn show(&mut self, owner: HWND, message: &str) {
        self.tick(null_mut());
        let Some(area @ Bounds(x, y, width, height)) = bounds(owner) else {
            return;
        };
        if message.trim().is_empty() || !crate::platform::workspace(owner) {
            return;
        }
        let short: String = message.chars().take(22).collect();
        let text = crate::render::wide(&short);
        unsafe {
            if SetWindowTextW(self.hwnd, text.as_ptr()) == 0 {
                return;
            }
            // Insert once. The launcher can retain its spot above Resolve on
            // subsequent ticks without this window trying to claim it back.
            let mut flags = SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let mut after = GetWindow(owner, GW_HWNDPREV);
            if after == self.hwnd {
                flags |= SWP_NOZORDER;
            } else if after.is_null()
                || GetWindowLongW(after, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
            {
                after = HWND_TOP;
            }
            if GetForegroundWindow() == owner
                && SetWindowPos(self.hwnd, after, x, y, width, height, flags) != 0
            {
                self.visible = Some((owner, area, Instant::now()));
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }

    pub fn tick(&mut self, active: HWND) {
        if let Some((owner, area, since)) = self.visible {
            if active != owner
                || since.elapsed() >= Duration::from_secs(2)
                || bounds(owner) != Some(area)
            {
                self.visible = None;
                unsafe {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
            }
        }
    }
}
impl Drop for Notice {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centered_and_clear_of_bottom_bar() {
        let origin = POINT { x: -1920, y: 10 };
        assert_eq!(
            position(origin, 1920, 1080, 96),
            Some(Bounds(-1144, 1002, 368, 40))
        );
        assert_eq!(
            position(origin, 600, 700, 192),
            Some(Bounds(-1896, 534, 552, 80))
        );
        assert_eq!(position(origin, 200, 180, 192), None);
        assert_eq!(position(origin, 900, 70, 96), None);
        assert_eq!(position(origin, 900, 600, 0), None);
        assert_eq!(bounds(null_mut()), None);
    }
}
