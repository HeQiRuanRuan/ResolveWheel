//! Click-through windows and their top-down, premultiplied BGRA upload buffer.
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::PCWSTR,
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

pub unsafe fn create(name: PCWSTR, title: PCWSTR, proc: WNDPROC, style: u32) -> Option<HWND> {
    let instance = GetModuleHandleW(null());
    if proc.is_some() {
        RegisterClassW(&WNDCLASSW {
            hInstance: instance,
            lpszClassName: name,
            lpfnWndProc: proc,
            ..zeroed()
        });
    }
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | style,
        name,
        title,
        WS_POPUP | WS_DISABLED,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    (!hwnd.is_null()).then_some(hwnd)
}

#[derive(Default)]
pub struct Buffer {
    dc: HDC,
    bitmap: HBITMAP,
    pixels: *mut u32,
    width: i32,
    height: i32,
}

impl Buffer {
    fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let mut buf = Self {
                dc: CreateCompatibleDC(null_mut()),
                width,
                height,
                ..Self::default()
            };
            if buf.dc.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                },
                ..zeroed()
            };
            let mut raw = null_mut();
            buf.bitmap = CreateDIBSection(buf.dc, &info, DIB_RGB_COLORS, &mut raw, null_mut(), 0);
            if raw.is_null() || buf.bitmap.is_null() || SelectObject(buf.dc, buf.bitmap).is_null() {
                return None;
            }
            buf.pixels = raw.cast();
            Some(buf)
        }
    }

    pub fn update(
        &mut self,
        hwnd: HWND,
        pos: POINT,
        width: i32,
        height: i32,
        draw: impl FnOnce(&mut [u32]),
    ) -> bool {
        if width <= 0 || height <= 0 || width.checked_mul(height).is_none() {
            return false;
        }
        // The caption can disappear or move above the wheel without a new DIB.
        if self.width != width || self.height < height {
            let Some(next) = Self::new(width, height) else {
                return false;
            };
            *self = next;
        }
        unsafe {
            draw(std::slice::from_raw_parts_mut(
                self.pixels,
                (width * height) as usize,
            ));
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &pos,
                &SIZE {
                    cx: width,
                    cy: height,
                },
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            // Destroy our private DC first to deselect the DIB.
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}
