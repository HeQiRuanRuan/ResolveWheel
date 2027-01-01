//! The bottom-bar settings shortcut is a transparent, non-activating surface.
//! The existing Resolve hook handles its two mouse events. No window is
//! attached to the Resolve input queue and the icon never takes keyboard focus.
use crate::platform::{foreground, window_pid, workspace};
use std::{
    mem::size_of,
    os::windows::process::CommandExt,
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::Threading::CREATE_NO_WINDOW,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dock {
    owner: HWND,
    pid: u32,
    x: i32,
    y: i32,
    side: i32,
}
impl Dock {
    fn locate(owner: HWND, pid: u32) -> Option<Self> {
        unsafe {
            if owner.is_null()
                || window_pid(owner) != pid
                || IsWindowVisible(owner) == 0
                || IsIconic(owner) != 0
                || !workspace(owner)
            {
                return None;
            }
            // WS_VISIBLE also covers other virtual desktops. Don't detach an
            // icon from its workspace when Windows hides it from composition.
            let mut cloaked = 0u32;
            if DwmGetWindowAttribute(
                owner,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            ) >= 0
                && cloaked != 0
            {
                return None;
            }
            let (origin, r) = crate::platform::client_area(owner)?;
            let dpi = GetDpiForWindow(owner) as i32;
            if !(48..=960).contains(&dpi) {
                return None;
            }
            let (x, y, side) = position(origin, r.bottom, dpi);
            if x + side > origin.x + r.right || y < origin.y {
                return None;
            }
            Some(Self {
                owner,
                pid,
                x,
                y,
                side,
            })
        }
    }
    fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.side).contains(&x) && (self.y..self.y + self.side).contains(&y)
    }
    fn over_owner(self, x: i32, y: i32) -> bool {
        unsafe {
            let under = WindowFromPoint(POINT { x, y });
            !under.is_null()
                && GetAncestor(under, GA_ROOT) == self.owner
                && window_pid(under) == self.pid
        }
    }
    fn can_interact(self) -> bool {
        foreground(self.pid) == Some(self.owner)
            && crate::focus::input_context(self.owner).is_some()
    }
    // A wheel can start while another program is in front. Enumerate only
    // until we find a workspace in the already verified Resolve process.
    fn find(pid: u32) -> Option<Self> {
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
            let (pid, result) = &mut *(data as *mut (u32, Option<Dock>));
            *result = Dock::locate(hwnd, *pid);
            result.is_none() as BOOL
        }
        let mut search = (pid, None::<Self>);
        unsafe {
            EnumWindows(Some(visit), std::ptr::addr_of_mut!(search) as LPARAM);
        }
        search.1
    }
}

// Keep the icon in the ordinary window stack immediately above Resolve.
// Windows then clips even a partly covered icon, including transparent
// portions of the window above it. Never change the host's own Z order.
fn place(hwnd: HWND, owner: HWND) -> bool {
    unsafe {
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE;
        let topmost = |w| GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
        if topmost(hwnd) && SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags) == 0 {
            return false;
        }
        let above = GetWindow(owner, GW_HWNDPREV);
        let visible = IsWindowVisible(hwnd) != 0;
        if above == hwnd && visible {
            return true;
        }
        // Inserting after a topmost HWND can promote a normal window.
        let after = if above.is_null() || above == hwnd || topmost(above) {
            HWND_TOP
        } else {
            above
        };
        let flags = flags
            | if visible { 0 } else { SWP_SHOWWINDOW }
            | if above == hwnd { SWP_NOZORDER } else { 0 };
        SetWindowPos(hwnd, after, 0, 0, 0, 0, flags) != 0 && !topmost(hwnd)
    }
}

fn position(origin: POINT, height: i32, dpi: i32) -> (i32, i32, i32) {
    let scale = |dip: i32| (dip * dpi + 48) / 96;
    let side = scale(24);
    (
        origin.x + scale(240) - side / 2,
        origin.y + height - scale(15) - side / 2,
        side,
    )
}

pub struct Launcher {
    hwnd: HWND,
    buffer: crate::layer::Buffer,
    visible: Option<Dock>,
    next_scan: Instant,
    interactive: bool,
    hovered: bool,
    pressed: bool,
    requested: Option<Instant>,
    launched: Option<Instant>,
}

impl Launcher {
    pub fn new() -> Option<Self> {
        let hwnd = unsafe { crate::layer::create(w!("STATIC"), w!(""), None, 0)? };
        Some(Self {
            hwnd,
            buffer: Default::default(),
            visible: None,
            next_scan: Instant::now(),
            interactive: false,
            hovered: false,
            pressed: false,
            requested: None,
            launched: None,
        })
    }
    fn hide(&mut self) {
        if self.visible.take().is_some() || unsafe { IsWindowVisible(self.hwnd) } != 0 {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.pressed = false;
        self.requested = None;
        self.interactive = false;
    }
    #[cfg(test)]
    pub fn visible(&self) -> bool {
        self.visible.is_some() && unsafe { IsWindowVisible(self.hwnd) } != 0
    }
    // Called from the hook. Only latch the click here, never start a process.
    pub fn click(&mut self, msg: u32, x: i32, y: i32) -> bool {
        if !self.interactive || !matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) {
            return false;
        }
        let was_pressed = std::mem::take(&mut self.pressed);
        let Some(dock) = self.visible else {
            return false;
        };
        if (msg == WM_LBUTTONUP && !was_pressed)
            || !dock.contains(x, y)
            || !dock.over_owner(x, y)
            || Dock::locate(dock.owner, dock.pid) != Some(dock)
            || !dock.can_interact()
        {
            return false;
        }
        if msg == WM_LBUTTONDOWN {
            self.pressed = true;
        } else {
            self.requested = Some(Instant::now());
        }
        true
    }
    fn locate(&mut self, active: HWND, pid: u32) -> Option<Dock> {
        if !active.is_null() {
            return Dock::locate(active, pid);
        }
        if let Some(d) = self.visible.and_then(|d| Dock::locate(d.owner, pid)) {
            return Some(d);
        }
        if Instant::now() < self.next_scan {
            return None;
        }
        self.next_scan = Instant::now() + Duration::from_millis(500);
        Dock::find(pid)
    }
    pub fn update(&mut self, active: HWND, pid: u32, project: bool, interactive: bool) {
        if !project {
            self.hide();
            return;
        }
        let Some(dock) = self.locate(active, pid) else {
            self.hide();
            return;
        };
        let changed = self.visible != Some(dock);
        self.interactive = interactive && active == dock.owner && dock.can_interact();
        if changed || !self.interactive {
            self.pressed = false;
            self.requested = None;
        }
        let mut p = POINT { x: 0, y: 0 };
        let hover = self.interactive
            && unsafe { GetCursorPos(&mut p) } != 0
            && dock.contains(p.x, p.y)
            && dock.over_owner(p.x, p.y);
        if changed || hover != self.hovered {
            let pos = POINT {
                x: dock.x,
                y: dock.y,
            };
            if !self
                .buffer
                .update(self.hwnd, pos, dock.side, dock.side, |pixels| {
                    icon(pixels, dock.side, hover)
                })
            {
                self.hide();
                return;
            }
            self.visible = Some(dock);
            self.hovered = hover;
        }
        if !place(self.hwnd, dock.owner) {
            self.hide();
            return;
        }
        if self
            .requested
            .take()
            .is_some_and(|t| t.elapsed() < Duration::from_millis(400))
            && self
                .launched
                .is_none_or(|t| t.elapsed() > Duration::from_secs(2))
            && self.interactive
            && dock.can_interact()
        {
            self.launched = Some(Instant::now());
            let result = std::env::current_exe().and_then(|exe| {
                Command::new(exe)
                    .arg("--settings")
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
            });
            if result.is_err() {
                crate::sync::log("无法打开轮盘设置");
            }
        }
    }
}
impl Drop for Launcher {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

// Supersample the miniature wheel in logical coordinates. The gaps are
// transparent so the bar behind the icon keeps Resolve's own theme.
fn icon(pixels: &mut [u32], n: i32, hover: bool) {
    let (r, g, b) = if hover {
        (106, 230, 211)
    } else {
        (205, 209, 211)
    };
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let mut coverage = 0_u32;
        for sy in 0..4 {
            for sx in 0..4 {
                let sample = |x: i32| (x as f32 + 0.5) * 6. / n as f32 - 12.;
                let x = sample(i as i32 % n * 4 + sx);
                let y = sample(i as i32 / n * 4 + sy);
                let radius = x.hypot(y);
                let angle = y.atan2(x);
                let outer = (6.1..9.).contains(&radius) && (angle * 4.).cos().abs() > 0.28;
                let inner = (2.4..4.9).contains(&radius) && (angle * 2.).cos().abs() > 0.28;
                if outer || inner {
                    coverage += 1;
                }
            }
        }
        let a = (coverage * 255 + 8) / 16;
        *pixel = (a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    #[test]
    fn geometry_and_alpha() {
        let origin = POINT { x: -1920, y: 16 };
        assert_eq!(position(origin, 1080, 96), (-1692, 1069, 24));
        assert_eq!(position(origin, 1080, 192), (-1464, 1042, 48));
        let mut base = vec![0; 24 * 24];
        icon(&mut base, 24, false);
        assert_eq!(base[0], 0);
        assert!(base.iter().any(|p| p >> 24 == 255));
        let mut hot = base.clone();
        icon(&mut hot, 24, true);
        assert_ne!(base, hot);
        for color in hot {
            assert!([0, 8, 16].iter().all(|s| (color >> s & 255) <= color >> 24));
        }
    }
    #[test]
    #[ignore = "exercises real desktop stacking with transparent test windows, without activating them"]
    fn background_dock_tracks_a_covered_workspace() {
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        unsafe {
            let front = GetForegroundWindow();
            let create = |title, x, y, width, height| {
                let h = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    title,
                    WS_POPUP,
                    x,
                    y,
                    width,
                    height,
                    null_mut(),
                    null_mut(),
                    GetModuleHandleW(null()),
                    null(),
                );
                assert!(!h.is_null());
                assert_ne!(SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA), 0);
                assert_ne!(
                    SetWindowPos(
                        h,
                        HWND_TOP,
                        x,
                        y,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW
                    ),
                    0
                );
                TestWindow(h)
            };
            let main = create(w!("DaVinci Resolve - test"), 20, 30, 800, 440);
            let pid = window_pid(main.0);
            let mut button = Launcher::new().unwrap();
            let owner = main.0;
            let dock = Dock::locate(owner, pid).unwrap();
            assert_ne!(front, owner);
            // Start with another normal window covering half the button.
            let cover = create(w!("test cover"), dock.x + dock.side / 2, dock.y, 80, 70);
            // HWND_TOP cannot always cross the real foreground window. Put
            // our test surfaces next to each other before checking the order.
            assert_ne!(
                SetWindowPos(
                    owner,
                    cover.0,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE
                ),
                0
            );
            button.update(null_mut(), pid, true, false);
            assert_eq!(button.visible, Some(dock));
            assert_eq!(GetWindow(owner, GW_HWNDPREV), button.hwnd);
            // Windows can insert hidden IME windows between our surfaces.
            let mut above = GetWindow(button.hwnd, GW_HWNDPREV);
            for _ in 0..16 {
                if above.is_null() || IsWindowVisible(above) != 0 {
                    break;
                }
                above = GetWindow(above, GW_HWNDPREV);
            }
            assert_eq!(above, cover.0);
            assert_eq!(
                GetWindowLongW(button.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                0
            );
            assert!(!button.click(WM_LBUTTONDOWN, dock.x + 2, dock.y + 2));
            // Moving the host also brings it up over the cover. Repair both
            // position and stacking without activating the host or the icon.
            assert_ne!(
                SetWindowPos(owner, HWND_TOP, 35, 55, 800, 440, SWP_NOACTIVATE),
                0
            );
            button.update(null_mut(), pid, true, false);
            let moved = button.visible.unwrap();
            assert_ne!(moved, dock);
            assert_eq!(GetWindow(owner, GW_HWNDPREV), button.hwnd);
            assert_ne!(IsWindowVisible(button.hwnd), 0);
            ShowWindow(owner, SW_SHOWMINNOACTIVE);
            assert_ne!(IsIconic(owner), 0);
            button.update(null_mut(), pid, true, false);
            assert_eq!(IsWindowVisible(button.hwnd), 0);
            ShowWindow(owner, SW_SHOWNOACTIVATE);
            button.next_scan = Instant::now();
            button.update(null_mut(), pid, true, false);
            assert_ne!(IsWindowVisible(button.hwnd), 0);
            drop(main);
            button.update(null_mut(), pid, true, false);
            assert_eq!(IsWindowVisible(button.hwnd), 0);
            assert_eq!(GetForegroundWindow(), front);
        }
    }
    #[test]
    #[ignore = "requires a Resolve workspace in front, briefly shows the settings icon"]
    fn live_launcher_does_not_activate() {
        let owner = unsafe { GetForegroundWindow() };
        assert!(workspace(owner));
        let pid = window_pid(owner);
        let mut button = Launcher::new().unwrap();
        button.update(owner, pid, true, true);
        let d = button.visible.expect("unobstructed Resolve bottom bar");
        assert_ne!(unsafe { IsWindowVisible(button.hwnd) }, 0);
        assert_eq!(foreground(pid), Some(owner));
        let (x, y) = (d.x + d.side / 2, d.y + d.side / 2);
        assert!(!button.click(WM_LBUTTONUP, x, y));
        assert!(!button.click(WM_LBUTTONDOWN, x + d.side, y));
        assert!(!button.click(WM_RBUTTONDOWN, x, y));
        assert!(button.click(WM_LBUTTONDOWN, x, y));
        assert!(button.click(WM_LBUTTONUP, x, y));
        assert!(button.requested.is_some());
        // An open wheel cancels the queued click, but keeps its dock.
        button.update(owner, pid, true, false);
        assert!(button.requested.is_none() && button.launched.is_none());
        assert_eq!(button.visible, Some(d));
        assert!(!button.click(WM_LBUTTONDOWN, x, y));
        button.update(null_mut(), pid, true, false);
        assert_eq!(button.visible, Some(d));
        assert_ne!(unsafe { IsWindowVisible(button.hwnd) }, 0);
        button.update(null_mut(), pid, false, false);
        assert_eq!(unsafe { IsWindowVisible(button.hwnd) }, 0);
        assert!(!button.click(WM_LBUTTONDOWN, x, y));
        assert_eq!(foreground(pid), Some(owner));
    }
}
