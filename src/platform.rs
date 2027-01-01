use crate::{
    focus::{Focus, Probe, Stage},
    gesture::{Gesture, Mode, Pos},
    keymap::{parse_chord, Chord},
    launcher::Launcher,
    model::*,
    notice::Notice,
    render::{Overlay, MAX_CAPTION},
    sync::{self, Job, Update, Worker},
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Diagnostics::ToolHelp::*, LibraryLoader::*, Threading::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

fn resolve_process() -> Option<(u32, HANDLE)> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut pe = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..zeroed()
        };
        let mut got = Process32FirstW(snap, &mut pe);
        let mut found = None;
        while got != 0 {
            let name = String::from_utf16_lossy(
                &pe.szExeFile[..pe
                    .szExeFile
                    .iter()
                    .position(|v| *v == 0)
                    .unwrap_or(pe.szExeFile.len())],
            );
            if name.eq_ignore_ascii_case("Resolve.exe") {
                let h = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pe.th32ProcessID,
                );
                if !h.is_null() {
                    let mut path = [0u16; 2048];
                    let mut len = path.len() as u32;
                    if QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len) != 0
                        && String::from_utf16_lossy(&path[..len as usize]).eq_ignore_ascii_case(
                            &resolve_dir().join("Resolve.exe").to_string_lossy(),
                        )
                    {
                        found = Some((pe.th32ProcessID, h));
                        break;
                    }
                    CloseHandle(h);
                }
            }
            got = Process32NextW(snap, &mut pe);
        }
        CloseHandle(snap);
        found
    }
}
pub(crate) fn window_pid(hwnd: HWND) -> u32 {
    unsafe {
        let mut p = 0;
        GetWindowThreadProcessId(hwnd, &mut p);
        p
    }
}
fn cursor() -> Pos {
    unsafe {
        let mut pt = zeroed();
        GetCursorPos(&mut pt);
        Pos { x: pt.x, y: pt.y }
    }
}
fn screen_point(p: Pos) -> POINT {
    POINT { x: p.x, y: p.y }
}
pub(crate) fn foreground(pid: u32) -> Option<HWND> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null()
            || window_pid(h) != pid
            || IsIconic(h) != 0
            || IsWindowVisible(h) == 0
            || IsWindowEnabled(h) == 0
        {
            return None;
        }
        Some(h)
    }
}
pub fn same_window(pid: u32, handle: usize) -> bool {
    foreground(pid) == Some(handle as HWND)
        && pointer_in(pid, cursor())
        && workspace(handle as HWND)
}
pub(crate) fn class(h: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 160];
        let len = GetClassNameW(h, buf.as_mut_ptr(), 160);
        String::from_utf16_lossy(&buf[..len as usize]).to_lowercase()
    }
}
pub(crate) fn workspace(h: HWND) -> bool {
    unsafe {
        if h.is_null() {
            return false;
        }
        let mut r: RECT = zeroed();
        if GetClientRect(h, &mut r) == 0 || r.right < 540 || r.bottom < 320 {
            return false;
        }
        let name = class(h);
        if [
            "dialog",
            "popup",
            "splash",
            "toolwindow",
            "menu",
            "projectmanager",
            "#32770",
        ]
        .iter()
        .any(|x| name.contains(x))
        {
            return false;
        }
        let mut text = [0u16; 256];
        let n = GetWindowTextW(h, text.as_mut_ptr(), text.len() as i32);
        let title = String::from_utf16_lossy(&text[..n as usize]).to_lowercase();
        if title.contains("项目管理") || title.contains("project manager") {
            return false;
        }
        (title.contains("davinci resolve") || name.contains("mainwindow"))
            && GetWindow(h, GW_OWNER).is_null()
    }
}
pub(crate) fn client_area(hwnd: HWND) -> Option<(POINT, RECT)> {
    unsafe {
        let mut client = zeroed();
        let mut origin = zeroed();
        (!hwnd.is_null()
            && GetClientRect(hwnd, &mut client) != 0
            && ClientToScreen(hwnd, &mut origin) != 0)
            .then_some((origin, client))
    }
}
fn pointer_in(pid: u32, p: Pos) -> bool {
    unsafe {
        let hit = WindowFromPoint(screen_point(p));
        if hit.is_null() || window_pid(hit) != pid {
            return false;
        }
        let root = GetAncestor(hit, GA_ROOT);
        if root != GetForegroundWindow() && !workspace(root) {
            return false;
        }
        let mut local = screen_point(p);
        let mut r = zeroed();
        ScreenToClient(root, &mut local) != 0
            && GetClientRect(root, &mut r) != 0
            && PtInRect(&r, local) != 0
    }
}
// Choose one stable hit area for the entire gesture. Always leave room for
// a full name on the side with more space, including on a short display.
fn wheel_placement(pos: Pos, bounds: [i32; 4], logical: i32, scale: f32) -> (Pos, i32, bool) {
    let [_, top, width, height] = bounds;
    let room = (pos.y - top).max(top + height - pos.y);
    // If the pointer is next to an edge the centre will be clamped, so
    // check both the full diameter and the distance from the pointer.
    let limit = (width / 2 - 8)
        .min((height - 16) * logical / (2 * logical + MAX_CAPTION))
        .min((room - 8) * logical / (logical + MAX_CAPTION));
    let radius = ((logical as f32 * scale).round() as i32).min(limit.max(100));
    let center = pos.clamped(radius + 6, bounds);
    let below = top + height - center.y;
    let caption = (radius * MAX_CAPTION + logical - 1) / logical;
    (
        center,
        radius,
        below < radius + 6 + caption && center.y - top > below,
    )
}
fn new_gesture(pos: Pos, mode: Mode, cfg: &Config) -> Gesture {
    unsafe {
        let monitor = MonitorFromPoint(screen_point(pos), MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        GetMonitorInfoW(monitor, &mut info);
        let mut b = info.rcWork;
        // Limit the surface to the part of the Resolve client on this
        // monitor. Negative screen coordinates are valid on secondary screens.
        let root = GetAncestor(WindowFromPoint(screen_point(pos)), GA_ROOT);
        if let Some((start, r)) = client_area(root) {
            b.left = b.left.max(start.x);
            b.top = b.top.max(start.y);
            b.right = b.right.min(start.x + r.right);
            b.bottom = b.bottom.min(start.y + r.bottom);
        }
        let width = b.right - b.left;
        let height = b.bottom - b.top;
        let mut dpi = 96;
        let mut dy = 96;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let scale = dpi as f32 / 96.;
        let (center, radius, caption_above) = wheel_placement(
            pos,
            [b.left, b.top, width, height],
            cfg.radius as i32,
            scale,
        );
        Gesture {
            mode,
            origin: pos,
            center,
            pointer: center,
            radius,
            caption_above,
            threshold: cfg.threshold as f32 * scale,
            slot: None,
        }
    }
}

const TAG: usize = 0x52575F31;
const WAKE_INPUT: u32 = WM_APP + 3;
// Queue first paint after the hook returns. Subsequent moves stay coalesced by the timer.
fn wake_input() {
    unsafe {
        PostThreadMessageW(GetCurrentThreadId(), WAKE_INPUT, 0, 0);
    }
}
fn down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}
fn modifiers() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(down)
}
fn chord_pressed(c: Chord) -> bool {
    down(VK_CONTROL) == c.ctrl
        && down(VK_SHIFT) == c.shift
        && down(VK_MENU) == c.alt
        && !down(VK_LWIN)
        && !down(VK_RWIN)
}
fn typing_key(c: Chord) -> bool {
    !c.ctrl && !c.alt && !(VK_F1..=VK_F24).contains(&c.vk)
}
fn keyboard_packet(vk: u16, scan: u16, flags: u32) -> INPUT {
    let ki = KEYBDINPUT {
        wVk: vk,
        wScan: scan,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: TAG,
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}
fn key_events(c: Chord) -> Vec<INPUT> {
    let keys = [
        c.ctrl.then_some(VK_CONTROL),
        c.alt.then_some(VK_MENU),
        c.shift.then_some(VK_SHIFT),
        Some(c.vk),
    ]
    .into_iter()
    .flatten();
    keys.clone()
        .map(|vk| (vk, 0))
        .chain(keys.rev().map(|vk| (vk, KEYEVENTF_KEYUP)))
        .map(|(vk, up)| {
            let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
            let extended = matches!(vk, 0x21..=0x28 | 0x2d | 0x2e | 0x6f);
            keyboard_packet(
                vk,
                scan,
                up | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 },
            )
        })
        .collect()
}
fn right_click() -> [INPUT; 2] {
    [MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP].map(|flags| {
        let mi = MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: 0,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: TAG,
        };
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi },
        }
    })
}
fn text_events(value: &str) -> Option<Vec<INPUT>> {
    // VK_PACKET delivers the literal UTF-16 sequence, independent of keyboard
    // layout and IME. Never use the clipboard or append Enter/Tab.
    if !valid_content(value) {
        return None;
    }
    Some(
        value
            .encode_utf16()
            .flat_map(|unit| {
                [0, KEYEVENTF_KEYUP].map(|up| keyboard_packet(0, unit, KEYEVENTF_UNICODE | up))
            })
            .collect(),
    )
}
pub(crate) fn open_search(pid: u32, window: usize, chord: Chord) -> bool {
    !modifiers() && same_window(pid, window) && send(&key_events(chord))
}
fn send(inputs: &[INPUT]) -> bool {
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        ) == inputs.len() as u32
    }
}
struct Pending {
    started: Instant,
    action: Option<Action>,
    released_at: Pos,
    window: usize,
    page: String,
}

// A key that was held before this workspace became active must be released
// before its repeats can count as a new gesture.
#[derive(Default)]
struct TriggerKey {
    consumed: Option<u16>,
    blocked: Option<u16>,
}
impl TriggerKey {
    fn observe(&mut self, vk: u16, pressed: bool) -> Option<bool> {
        let handled = if self.consumed == Some(vk) {
            Some(true)
        } else if self.blocked == Some(vk) {
            Some(false)
        } else {
            None
        };
        if !pressed && handled.is_some() {
            *self = Self::default();
        }
        handled
    }
    fn rearm(&mut self, trigger: Option<Chord>) {
        self.consumed = None;
        self.blocked = trigger.map(|c| c.vk).filter(|vk| down(*vk));
    }
}
struct App {
    pid: u32,
    window: usize,
    cfg: Config,
    map: Catalog,
    layer: Overlay,
    launcher: Option<Launcher>,
    notice: Option<Notice>,
    focus: Option<Focus>,
    probe: Probe,
    key_guard: Option<crate::focus::KeyGuard>,
    worker: Worker,
    page: String,
    project: bool,
    connected: bool,
    last_poll: Option<Instant>,
    was_active: bool,
    current: Option<Gesture>,
    painted: Option<(Option<usize>, Pos)>,
    slots: Vec<Action>,
    waiting: Option<Pending>,
    key: TriggerKey,
    right: bool,
    left: bool,
    trigger: Option<Chord>,
    clicked: Option<usize>,
    main: HWND,
    keyboard: HHOOK,
    mouse: HHOOK,
}
impl App {
    fn new(pid: u32) -> Result<Self, String> {
        let cfg = Config::read()?;
        let keys = sync::read_bindings().0;
        let map = catalog(&keys, true);
        let mut app = Self::assemble(pid, cfg, map, sync::run(pid))?;
        app.launcher = Launcher::new();
        app.notice = Notice::new();
        if app.launcher.is_none() {
            sync::log("无法创建底栏设置入口，仍可通过脚本菜单打开");
        }
        Ok(app)
    }
    fn assemble(pid: u32, cfg: Config, map: Catalog, worker: Worker) -> Result<Self, String> {
        let trigger = parse_chord(&cfg.trigger);
        let mut layer = Overlay::new()?;
        let example: Vec<_> = (0..24)
            .map(|i| resolve_slot(i, &cfg, &map, "common", false))
            .collect();
        layer.warm_up(&example, &cfg);
        Ok(Self {
            pid,
            window: 0,
            cfg,
            map,
            layer,
            launcher: None,
            notice: None,
            focus: None,
            probe: Probe::new(),
            key_guard: None,
            worker,
            page: "common".into(),
            project: false,
            connected: false,
            last_poll: None,
            was_active: false,
            current: None,
            painted: None,
            slots: vec![],
            waiting: None,
            key: TriggerKey::default(),
            right: false,
            left: false,
            trigger,
            clicked: None,
            main: null_mut(),
            keyboard: null_mut(),
            mouse: null_mut(),
        })
    }
    fn available(&self) -> bool {
        !self.connected
            || self.project
                && self
                    .last_poll
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    }
    fn active(&self) -> bool {
        self.available() && !self.main.is_null() && foreground(self.pid) == Some(self.main)
    }
    fn close(&mut self) {
        self.current = None;
        self.clicked = None;
        if self.painted.take().is_some() {
            self.layer.hide();
        }
        self.slots.clear();
    }
    fn cancel(&mut self) {
        self.close();
        self.waiting = None;
        self.focus = None;
        self.probe.reset();
    }
    fn begin(&mut self, p: Pos, mode: Mode) -> bool {
        if self.current.is_some()
            || self.waiting.is_some()
            || !self.active()
            || !pointer_in(self.pid, p)
        {
            return false;
        }
        let Some(focus) = Focus::read(self.main) else {
            return false;
        };
        let slots = self.cfg.layout(&self.page);
        let has_text = slots.iter().any(|id| id.starts_with("text:"));
        if (focus.editing && !has_text)
            || (mode != Mode::Pending
                && self.trigger.is_some_and(typing_key)
                && (focus.editing || !self.key_guard.as_ref().is_some_and(|g| g.allowed(focus))))
        {
            return false;
        }
        self.focus = Some(focus);
        self.probe.reset();
        let needs_probe = has_text
            || slots.iter().any(|id| {
                id.starts_with("template:")
                    || id.starts_with("effect:")
                    || id.starts_with("key:editSearchInEffects")
            });
        if needs_probe && !self.cfg.preview {
            self.probe.request(self.pid, focus, false);
        }
        self.open(new_gesture(p, mode, &self.cfg));
        if mode != Mode::Pending {
            wake_input();
        }
        true
    }
    fn restrict_slots(&mut self) {
        for a in &mut self.slots {
            let text = matches!(a.target, Target::Text(_));
            let reason = match self.probe.stage {
                Stage::Editor if !text => "输入中",
                Stage::Normal if text => "先点输入框",
                Stage::Blocked => "无法确认焦点",
                _ => continue,
            };
            a.target = Target::Disabled;
            a.key = reason.into();
        }
    }
    fn open(&mut self, g: Gesture) {
        self.window = self.main as usize;
        self.slots = (0..24)
            .map(|i| resolve_slot(i, &self.cfg, &self.map, &self.page, self.connected))
            .collect();
        self.current = Some(g);
        self.painted = None;
    }
    fn finish(&mut self, released_at: Pos) {
        let Some(g) = self.current else { return };
        let selected = g
            .slot
            .and_then(|s| self.slots.get(s))
            .filter(|a| a.enabled())
            .cloned();
        self.close();
        if selected.is_some() || g.mode == Mode::Pending {
            self.waiting = Some(Pending {
                started: Instant::now(),
                action: selected,
                released_at,
                window: self.window,
                page: self.page.clone(),
            });
        }
    }
    fn mouse_event(&mut self, msg: u32, p: Pos) -> bool {
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
            if let Some(g) = &mut self.key_guard {
                g.invalidate();
            }
        }
        if self.current.is_none()
            && self
                .launcher
                .as_mut()
                .is_some_and(|l| l.click(msg, p.x, p.y))
        {
            self.waiting = None;
            return true;
        }
        if msg == WM_MOUSEMOVE && self.current.is_none() {
            return false;
        }
        if !self.active() || !pointer_in(self.pid, p) {
            self.cancel();
            self.right = false;
            self.left = false;
            return false;
        }
        self.mouse_in_workspace(msg, p)
    }
    fn mouse_in_workspace(&mut self, msg: u32, p: Pos) -> bool {
        if matches!(
            msg,
            WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_XBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        ) {
            self.waiting = None;
        }
        if let Some(g) = &mut self.current {
            if msg == WM_MOUSEMOVE {
                let pending = g.mode == Mode::Pending;
                g.update(p);
                if pending && g.mode == Mode::Drag {
                    wake_input();
                }
                return false;
            }
        }
        match msg {
            WM_RBUTTONDOWN => {
                if self.current.is_some() {
                    self.cancel();
                    self.right = true;
                    return true;
                }
                if !self.cfg.mouse
                    || modifiers()
                    || self.cfg.disabled_mouse_pages.contains(&self.page)
                    || down(VK_LBUTTON)
                    || down(VK_MBUTTON)
                {
                    return false;
                }
                if self.begin(p, Mode::Pending) {
                    self.right = true;
                    true
                } else {
                    false
                }
            }
            WM_RBUTTONUP if self.right => {
                self.right = false;
                if let Some(g) = &mut self.current {
                    if matches!(g.mode, Mode::Drag | Mode::Pending) {
                        g.update(p);
                        self.finish(p)
                    }
                }
                true
            }
            WM_LBUTTONDOWN if self.current.is_some() => {
                self.left = true;
                let g = self.current.as_mut().unwrap();
                if g.mode == Mode::Tap {
                    g.update(p);
                    self.clicked = g.slot;
                    if self.clicked.is_none() {
                        self.cancel()
                    }
                } else {
                    self.cancel()
                }
                true
            }
            WM_LBUTTONUP if self.left => {
                self.left = false;
                if let Some(g) = &mut self.current {
                    g.update(p);
                    if g.mode == Mode::Tap && self.clicked.is_some() && self.clicked == g.slot {
                        self.finish(p)
                    } else {
                        self.cancel()
                    }
                }
                true
            }
            WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_XBUTTONDOWN
                if self.current.is_some() =>
            {
                self.cancel();
                false
            }
            _ => false,
        }
    }
    fn release_trigger(&mut self, p: Pos) {
        if let Some(g) = &mut self.current {
            if g.mode == Mode::Hold {
                g.update(p);
                self.finish(p)
            }
        }
    }
    fn keyboard_event(&mut self, vk: u16, pressed: bool) -> bool {
        if !self.active() {
            self.cancel();
            return false;
        }
        let trigger = self.trigger.is_some_and(|t| t.vk == vk);
        if pressed && !trigger && matches!(vk, VK_TAB | VK_RETURN | VK_ESCAPE | VK_F2) {
            if let Some(g) = &mut self.key_guard {
                g.invalidate();
            }
        }
        if (trigger || self.current.is_some() || self.waiting.is_some())
            && !pointer_in(self.pid, cursor())
        {
            self.cancel();
            self.key.observe(vk, pressed);
            if trigger && pressed {
                self.key = TriggerKey {
                    blocked: Some(vk),
                    consumed: None,
                };
            }
            return false;
        }
        if let Some(handled) = self.key.observe(vk, pressed) {
            if handled && !pressed {
                self.release_trigger(cursor());
            }
            return handled;
        }
        if !pressed {
            return false;
        }
        if vk == VK_ESCAPE && (self.current.is_some() || self.waiting.is_some()) {
            self.cancel();
            return true;
        }
        if !matches!(vk,0x10..=0x12|0xa0..=0xa5) {
            self.waiting = None;
        }
        if self.current.is_some() && !self.cfg.keyboard {
            self.cancel();
        }
        if !self.cfg.keyboard {
            return false;
        }
        let Some(chord) = self.trigger else {
            return false;
        };
        if vk != chord.vk || !chord_pressed(chord) {
            if trigger {
                self.key.blocked = Some(vk);
            }
            if self.current.is_some() && !matches!(vk,0x10..=0x12|0xa0..=0xa5) {
                self.cancel()
            }
            return false;
        }
        if self.current.is_some() {
            self.cancel();
            self.key.consumed = Some(vk);
            return true;
        }
        if down(VK_LBUTTON) || down(VK_MBUTTON) || down(VK_RBUTTON) {
            self.key.blocked = Some(vk);
            return false;
        }
        if self.begin(cursor(), if self.cfg.hold { Mode::Hold } else { Mode::Tap }) {
            self.key.consumed = Some(vk);
            true
        } else {
            self.key.blocked = Some(vk);
            false
        }
    }
    fn tick(&mut self) -> Option<Vec<INPUT>> {
        let h = foreground(self.pid)
            .filter(|h| workspace(*h))
            .unwrap_or(null_mut());
        let is_active = !h.is_null();
        self.worker.foreground.store(is_active, Ordering::Relaxed);
        if h != self.main {
            self.cancel();
            self.key_guard = None;
            self.right = false;
            self.left = false;
            self.key.rearm(self.trigger);
            self.main = h;
            if is_active && self.connected {
                // Input must wait for a fresh poll. Keep the last known project
                // state for the dock while the worker reacquires the page.
                self.last_poll = None;
            }
        }
        while let Ok(u) = self.worker.rx.try_recv() {
            match u {
                Update::Catalog(m, c) => {
                    let trigger_changed =
                        c.trigger != self.cfg.trigger || c.keyboard != self.cfg.keyboard;
                    // Threshold and page-specific mouse exclusions apply on the next press.
                    if trigger_changed
                        || c.mouse != self.cfg.mouse
                        || c.hold != self.cfg.hold
                        || c.preview != self.cfg.preview
                        || c.radius != self.cfg.radius
                        || c.theme != self.cfg.theme
                        || c.layouts != self.cfg.layouts
                        || c.aliases != self.cfg.aliases
                        || c.snippets != self.cfg.snippets
                        || c.trusted_scripts != self.cfg.trusted_scripts
                    {
                        self.cancel()
                    }
                    if trigger_changed {
                        self.trigger = parse_chord(&c.trigger);
                        self.key.rearm(self.trigger);
                    }
                    self.cfg = c;
                    self.map = m;
                }
                Update::Page(p, connected, project) => {
                    let p = if p.is_empty() { "common".to_owned() } else { p };
                    if self.page != p || self.connected != connected || self.project != project {
                        self.cancel()
                    }
                    self.page = p;
                    self.connected = connected;
                    self.project = project;
                    self.last_poll = Some(Instant::now());
                }
                Update::Notice(msg) => {
                    sync::log(&msg);
                    if is_active && self.current.is_none() {
                        if let Some(notice) = &mut self.notice {
                            notice.show(h, &msg);
                        }
                    }
                }
            }
        }
        let ready = is_active && self.available();
        if let Some(notice) = &mut self.notice {
            notice.tick(if ready && self.current.is_none() {
                h
            } else {
                null_mut()
            });
        }
        if ready != self.was_active {
            self.was_active = ready;
            if ready {
                self.hooks()
            } else {
                self.unhook();
                self.cancel()
            }
        }
        if let Some(launcher) = &mut self.launcher {
            let interactive = ready && self.was_active && self.current.is_none();
            launcher.update(h, self.pid, !self.connected || self.project, interactive);
        }
        if !ready || !self.cfg.keyboard || !self.trigger.is_some_and(typing_key) {
            self.key_guard = None;
        } else if self.current.is_none()
            && self.waiting.is_none()
            && !down(VK_LBUTTON)
            && !down(VK_RBUTTON)
        {
            self.key_guard
                .get_or_insert_with(crate::focus::KeyGuard::new)
                .refresh(h, self.pid);
        }
        if !ready {
            return None;
        }
        if (self.current.is_some() || self.waiting.is_some())
            && (!same_window(self.pid, self.window)
                || self.focus.is_none_or(|f| !f.matches(self.pid)))
        {
            self.cancel();
            return None;
        }
        let changed = (self.current.is_some() || self.waiting.is_some()) && self.probe.poll();
        if changed && self.current.is_some() {
            self.restrict_slots();
        }
        if let Some(g) = &self.current {
            let pose = (g.slot, g.pointer);
            if g.mode != Mode::Pending && (changed || self.painted != Some(pose)) {
                if self.layer.show(g, &self.slots, &self.page, &self.cfg) {
                    self.painted = Some(pose)
                } else {
                    self.cancel();
                    sync::log("轮盘绘制失败")
                }
            }
        }
        let pending = self.waiting.as_ref()?;
        if pending.page != self.page
            || pending.window != self.main as usize
            || pending.started.elapsed() > Duration::from_millis(800)
        {
            self.waiting = None;
            return None;
        }
        if pending.action.is_some() && (modifiers() || self.key.consumed.is_some()) {
            if matches!(self.probe.stage, Stage::Confirmed) {
                self.cancel();
            }
            return None;
        }
        if let Some(a) = &pending.action {
            if !self.cfg.preview {
                match (&a.target, self.probe.stage) {
                    (_, Stage::Inspecting | Stage::Checking) => return None,
                    (Target::Text(_), Stage::Editor) => {
                        self.probe.request(self.pid, self.focus?, true);
                        return None;
                    }
                    (Target::Text(_), Stage::Confirmed) => (),
                    (
                        Target::Keys(_)
                        | Target::Api(_)
                        | Target::Effect
                        | Target::Template
                        | Target::Search(..)
                        | Target::Script(_),
                        Stage::Normal,
                    ) => (),
                    _ => {
                        self.cancel();
                        return None;
                    }
                }
            }
        }
        let pending = self.waiting.take()?;
        let Some(a) = pending.action else {
            return (cursor().distance(pending.released_at) < 4.0).then(|| right_click().to_vec());
        };
        if self.cfg.preview {
            if matches!(a.target, Target::Text(_)) {
                sync::log("试运行 · 填入常用内容");
            } else {
                sync::log(&format!("试运行 · {} · {}", a.label, a.key));
            }
            return None;
        }
        let latest = resolve(&a.id, &self.cfg, &self.map, &self.page, self.connected);
        if !latest.enabled()
            || latest.key != a.key
            || latest.target != a.target
            || latest.template != a.template
        {
            return None;
        }
        match &a.target {
            Target::Text(value) => text_events(value),
            Target::Keys(c) => Some(key_events(*c)),
            Target::Api(_)
            | Target::Effect
            | Target::Template
            | Target::Search(..)
            | Target::Script(_) => {
                let _ = self.worker.jobs.send(Job {
                    action: a,
                    page: self.page.clone(),
                    issued: Instant::now(),
                    window: self.window,
                });
                None
            }
            Target::Disabled => None,
        }
    }
    fn hooks(&mut self) {
        self.key.rearm(self.trigger);
        unsafe {
            let module = GetModuleHandleW(null());
            self.keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), module, 0);
            self.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0);
            if self.keyboard.is_null() || self.mouse.is_null() {
                self.unhook();
                self.was_active = false;
                sync::log("启动输入监听失败")
            }
        }
    }
    fn unhook(&mut self) {
        self.right = false;
        self.left = false;
        self.key = TriggerKey::default();
        unsafe {
            for handle in [&mut self.keyboard, &mut self.mouse] {
                if !handle.is_null() {
                    UnhookWindowsHookEx(*handle);
                    *handle = null_mut()
                }
            }
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.unhook()
    }
}
thread_local! {static APP:RefCell<Option<App>>=const { RefCell::new(None) };}
fn dispatch(f: impl FnOnce(&mut App) -> bool) -> bool {
    APP.with(|slot| {
        slot.try_borrow_mut()
            .ok()
            .and_then(|mut app| app.as_mut().map(f))
            .unwrap_or(false)
    })
}
unsafe extern "system" fn mouse_proc(code: i32, w: usize, l: isize) -> isize {
    if code == HC_ACTION as i32 {
        let e = &*(l as *const MSLLHOOKSTRUCT);
        let mut replay = false;
        if e.dwExtraInfo != TAG
            && e.flags & LLMHF_INJECTED == 0
            && dispatch(|app| {
                let swallowed = app.mouse_event(
                    w as u32,
                    Pos {
                        x: e.pt.x,
                        y: e.pt.y,
                    },
                );
                if swallowed
                    && w as u32 == WM_RBUTTONUP
                    && app.waiting.as_ref().is_some_and(|p| p.action.is_none())
                {
                    replay = true;
                }
                swallowed
            })
        {
            if replay {
                // Send after this hook has returned, without waiting a timer interval.
                wake_input();
            }
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, w, l)
}
unsafe extern "system" fn key_proc(code: i32, w: usize, l: isize) -> isize {
    if code == HC_ACTION as i32 {
        let e = &*(l as *const KBDLLHOOKSTRUCT);
        if e.dwExtraInfo != TAG
            && e.flags & LLKHF_INJECTED == 0
            && dispatch(|app| {
                app.keyboard_event(
                    e.vkCode as u16,
                    matches!(w as u32, WM_KEYDOWN | WM_SYSKEYDOWN),
                )
            })
        {
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, w, l)
}
pub fn run() -> Result<(), String> {
    let mut install = crate::install::InstallSignal::new();
    if install.requested() {
        return Ok(());
    }
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Some((pid, process)) = resolve_process() else {
            return Err("未检测到达芬奇，轮盘未启用".into());
        };
        let mutex = CreateMutexW(null(), 0, w!("Local\\DaVinciResolveWheel.1"));
        if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(process);
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            return Ok(());
        }
        let app = App::new(pid)?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        sync::log(concat!("轮盘已启动 · ", env!("CARGO_PKG_VERSION")));
        let mut msg: MSG = zeroed();
        let timer = SetTimer(null_mut(), 0, 16, None);
        if timer == 0 {
            return Err("无法创建消息定时器".into());
        }
        let mut reason = "轮盘已关闭";
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if (msg.message == WM_TIMER && msg.wParam == timer)
                || (msg.message == WAKE_INPUT && msg.hwnd.is_null())
            {
                if WaitForSingleObject(process, 0) != WAIT_TIMEOUT {
                    reason = "达芬奇退出，轮盘已关闭";
                    break;
                }
                if install.requested() {
                    reason = "安装程序请求退出，轮盘已关闭";
                    break;
                }
                let out = APP.with(|slot| {
                    let mut a = slot.borrow_mut();
                    let app = a.as_mut()?;
                    app.tick().map(|events| (events, app.window, app.focus))
                });
                if let Some((inputs, window, focus)) = out {
                    if same_window(pid, window)
                        && focus.is_some_and(|f| f.matches(pid))
                        && !send(&inputs)
                    {
                        sync::log("Windows 未接受完整按键序列")
                    }
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        KillTimer(null_mut(), timer);
        APP.with(|s| {
            s.borrow_mut().take();
        });
        CloseHandle(process);
        CloseHandle(mutex);
        sync::log(reason);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn isolated() -> App {
        // Never install hooks, send input or start the Resolve worker in tests.
        let worker = Worker {
            foreground: Default::default(),
            rx: std::sync::mpsc::channel().1,
            jobs: std::sync::mpsc::channel().0,
        };
        let mut cfg = Config::default();
        cfg.layouts.get_mut("common").unwrap()[0] = "chord:Space".into();
        App::assemble(0, cfg, Catalog::new(), worker).unwrap()
    }
    #[test]
    fn caption_fits_when_the_wheel_fills_the_client() {
        for h in [320, 540, 720, 768, 1080, 1440] {
            for logical in [160, 200, 260, 300] {
                for y in [0, h / 4, h / 2, h - 1] {
                    let pos = Pos { x: -360, y: y - h };
                    let (center, r, above) =
                        wheel_placement(pos, [-720, -h, 720, h], logical, 1.25);
                    let extra = (MAX_CAPTION as f32 * (r as f32 / logical as f32)).ceil() as i32;
                    assert!(center.y - r - 6 - if above { extra } else { 0 } >= -h);
                    assert!(center.y + r + 6 + if above { 0 } else { extra } <= 0);
                    assert!(center.x - r - 6 >= -720 && center.x + r + 6 <= 0);
                    if logical == 200 && h >= 720 {
                        assert_eq!(r, 250);
                    }
                }
            }
        }
    }
    fn wheel(mode: Mode) -> Gesture {
        Gesture {
            mode,
            origin: Pos::default(),
            center: Pos::default(),
            pointer: Pos::default(),
            radius: 200,
            caption_above: false,
            threshold: 12.,
            slot: None,
        }
    }
    const NORTH: Pos = Pos { x: 0, y: -78 };
    fn with_text() -> App {
        let mut app = isolated();
        app.cfg.layouts.get_mut("common").unwrap()[1] = "chord:F6".into();
        app.cfg.layouts.get_mut("common").unwrap()[0] = "text:sample".into();
        app.cfg.snippets.insert(
            "text:sample".into(),
            Snippet {
                name: "素材路径".into(),
                value: r" D:\剪辑\素材 🎬 ".into(),
            },
        );
        app
    }
    fn check_packets(events: &[INPUT], text: &str) {
        assert_eq!(events.len(), text.encode_utf16().count() * 2);
        for (pair, unit) in events.as_chunks::<2>().0.iter().zip(text.encode_utf16()) {
            for (event, up) in pair.iter().zip([0, KEYEVENTF_KEYUP]) {
                assert_eq!(event.r#type, INPUT_KEYBOARD);
                let k = unsafe { event.Anonymous.ki };
                assert_eq!(
                    (k.wVk, k.wScan, k.dwFlags, k.dwExtraInfo),
                    (0, unit, KEYEVENTF_UNICODE | up, TAG)
                );
            }
        }
    }
    #[test]
    fn unicode_packets_keep_spaces_and_never_press_enter() {
        for literal in [r" D:\剪辑\素材 🎬 ", "🎞️+Ctrl+S", &"文".repeat(1024)] {
            check_packets(&text_events(literal).unwrap(), literal);
        }
        for invalid in [
            "",
            "  ",
            "\0",
            "a\rb",
            "a\nb",
            "a\tb",
            "a\u{2028}b",
            "a\u{2029}b",
            &"🎬".repeat(513),
        ] {
            assert!(text_events(invalid).is_none());
        }
    }
    #[test]
    fn editor_filters_actions_and_lost_focus_cancels_pending_text() {
        let mut app = with_text();
        for stage in [Stage::Normal, Stage::Blocked, Stage::Editor] {
            app.open(wheel(Mode::Hold));
            app.probe.stage = stage;
            app.restrict_slots();
            assert_eq!(app.slots[0].enabled(), stage == Stage::Editor);
            assert_eq!(app.slots[1].enabled(), stage == Stage::Normal);
            app.release_trigger(NORTH);
            assert_eq!(app.waiting.is_some(), stage == Stage::Editor);
            assert!(app.current.is_none());
            assert!(!app.keyboard_event(VK_F2, true)); // PID 0 can never own the foreground
            assert!(app.waiting.is_none() && app.focus.is_none());
            assert_eq!(app.probe.stage, Stage::Normal);
        }
    }
    #[test]
    #[ignore = "requires Resolve with a focused editable field and the pointer over its workspace"]
    fn live_text_selection_without_dispatch() {
        let mut app = with_text();
        let (pid, process) = resolve_process().expect("Resolve must be open");
        unsafe { CloseHandle(process) };
        app.pid = pid;
        app.main = foreground(pid).expect("Put Resolve in the foreground");
        assert!(workspace(app.main));
        app.was_active = true; // never install input hooks in this test
        assert!(app.begin(cursor(), Mode::Tap));
        let start = Instant::now();
        while app.probe.stage == Stage::Inspecting && start.elapsed() < Duration::from_secs(1) {
            assert!(app.tick().is_none());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.probe.stage, Stage::Editor);
        assert!(app.layer.visible());
        assert!(!app.slots[1].enabled());
        let g = app.current.unwrap();
        let p = Pos {
            x: g.center.x,
            y: g.center.y - g.radius * 2 / 5,
        };
        assert!(app.mouse_in_workspace(WM_LBUTTONDOWN, p));
        assert!(app.mouse_in_workspace(WM_LBUTTONUP, p));
        assert!(app.current.is_none() && !app.layer.visible());
        while app.waiting.is_some() {
            if let Some(events) = app.tick() {
                check_packets(&events, r" D:\剪辑\素材 🎬 ");
                assert!(app.waiting.is_none() && app.tick().is_none());
                return; // discard the packets, never call send()
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("No confirmed text selection");
    }
    #[test]
    #[ignore = "requires an open Resolve workspace in front, briefly displays a preview"]
    fn live_preview_without_dispatch() {
        let mut app = isolated();
        let (pid, process) = resolve_process().expect("Resolve must be open");
        unsafe { CloseHandle(process) };
        app.pid = pid;
        app.main = foreground(pid).expect("Put Resolve in the foreground");
        assert!(workspace(app.main));
        app.page = sync::saved_page();
        app.map = catalog(&sync::read_bindings().0, false);
        app.cfg = Config {
            preview: true,
            ..Config::default()
        };
        app.was_active = true; // don't install a second pair of hooks
        app.launcher = Some(Launcher::new().unwrap());
        assert!(app.tick().is_none());
        assert!(app.launcher.as_ref().unwrap().visible());
        let mut center = POINT { x: 0, y: 0 };
        unsafe {
            let mut r: RECT = zeroed();
            assert_ne!(GetClientRect(app.main, &mut r), 0);
            center.x = r.right / 2;
            center.y = r.bottom / 2;
            assert_ne!(ClientToScreen(app.main, &mut center), 0);
        }
        let start = Pos {
            x: center.x,
            y: center.y,
        };
        assert!(
            app.begin(start, Mode::Pending),
            "Foreground or text input guard rejected the gesture"
        );
        app.right = true;
        let radius = app.current.unwrap().radius;
        // Exercise the production window without registering a hook, moving
        // the real pointer, sending keys or dispatching the queued action.
        for i in 0..6 {
            let p = Pos {
                x: start.x + i * radius / 30,
                y: start.y - radius * 4 / 5,
            };
            assert!(!app.mouse_event(WM_MOUSEMOVE, p));
            assert!(app.tick().is_none());
            assert!(app.launcher.as_ref().unwrap().visible());
            std::thread::sleep(Duration::from_millis(25));
            assert!(app.layer.visible());
            assert_eq!(foreground(pid), Some(app.main));
            assert!(pointer_in(pid, p) && pointer_in(pid, start));
        }
        let p = app.current.unwrap().pointer;
        assert!(app.mouse_event(WM_RBUTTONUP, p));
        assert!(!app.layer.visible() && app.current.is_none());
        assert_eq!(foreground(pid), Some(app.main));
        app.cancel();
        assert!(app.waiting.is_none());
    }
    #[test]
    #[ignore = "requires the Resolve Edit page in front and an installed wheel with a live effects cache"]
    fn live_effect_drag_without_dispatch() {
        // Use only in-memory slots and capture the job in a local channel.
        // Never start a worker, send input, or call AddEffect on the open project.
        let mut app = isolated();
        let (pid, process) = resolve_process().expect("Resolve must be open");
        unsafe { CloseHandle(process) };
        app.pid = pid;
        app.main = foreground(pid).expect("Put Resolve in the foreground");
        assert!(workspace(app.main));
        app.page = sync::saved_page();
        assert_eq!(app.page, "edit");
        app.connected = true;
        app.project = true;
        app.was_active = true;
        let (jobs, captured) = std::sync::mpsc::channel();
        app.worker.jobs = jobs;
        app.map = catalog(&sync::read_bindings().0, false);
        let cache: Vec<Effect> =
            serde_json::from_slice(&std::fs::read(data_dir().join("effects.json")).unwrap())
                .unwrap();
        add_effects(&mut app.map, &cache);
        let blur = app
            .map
            .values()
            .find(|a| {
                a.key == "OFX"
                    && matches!(a.label.as_str(), "高斯模糊" | "Gaussian Blur")
                    && a.media.contains(&Medium::Video)
            })
            .expect("No video Gaussian Blur in Resolve catalog")
            .id
            .clone();
        let templates: Vec<Template> =
            serde_json::from_slice(&std::fs::read(data_dir().join("templates.json")).unwrap())
                .unwrap();
        add_templates(&mut app.map, &templates);
        let mut mid = POINT { x: 0, y: 0 };
        unsafe {
            let mut rect: RECT = zeroed();
            assert_ne!(GetClientRect(app.main, &mut rect), 0);
            mid.x = rect.right / 2;
            mid.y = rect.bottom / 2;
            assert_ne!(ClientToScreen(app.main, &mut mid), 0);
        }
        for (slot, expected) in [
            (blur.as_str(), Target::Effect),
            (
                "template:search_title_scroll",
                Target::Search(
                    sync::read_bindings().0["editSearchInEffects"][0],
                    SearchQuery {
                        term: "Scroll".into(),
                        auto_name: None,
                    },
                ),
            ),
            (
                "template:title_text_plus",
                Target::Search(
                    sync::read_bindings().0["editSearchInEffects"][0],
                    SearchQuery {
                        term: "Text+".into(),
                        auto_name: Some("Text+".into()),
                    },
                ),
            ),
            (
                "template:transition_audio_crossfade:start:right:10",
                Target::Template,
            ),
        ] {
            app.cfg.layouts.get_mut("edit").unwrap()[0] = slot.to_owned();
            app.last_poll = Some(Instant::now());
            let p = Pos { x: mid.x, y: mid.y };
            assert!(app.mouse_event(WM_RBUTTONDOWN, p));
            let north = Pos {
                x: p.x,
                y: p.y - app.current.unwrap().radius * 2 / 5,
            };
            assert!(!app.mouse_event(WM_MOUSEMOVE, north));
            assert!(app.tick().is_none() && app.layer.visible());
            assert_eq!(app.current.unwrap().slot, Some(0));
            assert!(app.mouse_event(WM_RBUTTONUP, north));
            assert!(app.current.is_none() && !app.layer.visible());
            while app.waiting.is_some() {
                std::thread::sleep(Duration::from_millis(6));
                assert!(app.tick().is_none());
            }
            let job = captured
                .try_recv()
                .expect("Effect should reach the dispatch queue");
            assert_eq!(job.action.id, slot);
            assert_eq!(job.action.target, expected);
            assert_eq!(job.window, app.main as usize);
            assert_eq!(job.page, "edit");
            assert!(app.tick().is_none() && captured.try_recv().is_err());
            assert_eq!(foreground(pid), Some(app.main));
            eprintln!("Captured one job without sending it to Resolve: {slot}");
        }
    }
    #[test]
    #[ignore = "checks an exact candidate in the effects search without allowing confirmation"]
    fn live_search_candidate_without_dispatch() {
        let (pid, process) = resolve_process().expect("Resolve must be open");
        unsafe { CloseHandle(process) };
        assert_eq!(std::env::var("RESOLVE_PID").unwrap(), pid.to_string());
        let owner = foreground(pid).unwrap();
        assert!(workspace(owner) && !Focus::read(owner).unwrap().editing);
        assert_eq!(sync::saved_page(), "edit");
        let chord = sync::read_bindings().0["editSearchInEffects"][0];
        assert_eq!(Some(chord), parse_chord("Shift+Space"));
        let name = std::env::var("RW_PROBE_NAME").unwrap_or_else(|_| "Text+".into());
        let query = SearchQuery {
            term: name.clone(),
            auto_name: Some(name),
        };
        assert!(open_search(pid, owner as usize, chord));
        let mut checked = false;
        let result = crate::search::fill(pid, owner as usize, &query, || {
            checked = true;
            false
        });
        assert_eq!(result, crate::search::Outcome::Interrupted);
        assert!(checked);
    }
    #[test]
    #[ignore = "fills an assisted slot in Resolve's search popup without confirming a result"]
    fn live_search_no_confirmation() {
        let (pid, process) = resolve_process().expect("Resolve must be open");
        unsafe { CloseHandle(process) };
        assert_eq!(std::env::var("RESOLVE_PID").unwrap(), pid.to_string());
        let owner = foreground(pid).unwrap();
        assert!(workspace(owner) && !Focus::read(owner).unwrap().editing);
        assert_eq!(sync::saved_page(), "edit");
        let bindings = sync::read_bindings().0;
        let chord = bindings["editSearchInEffects"][0];
        assert_eq!(Some(chord), parse_chord("Shift+Space"));
        let mut map = catalog(&bindings, false);
        let entries: Vec<Template> =
            serde_json::from_slice(&std::fs::read(data_dir().join("templates.json")).unwrap())
                .unwrap();
        let effects: Vec<Effect> =
            serde_json::from_slice(&std::fs::read(data_dir().join("effects.json")).unwrap())
                .unwrap();
        add_effects(&mut map, &effects);
        add_templates(&mut map, &entries);
        let slot = std::env::var("RW_PROBE_SLOT")
            .unwrap_or_else(|_| "template:search_title_scroll".into());
        let action = resolve(&slot, &Config::default(), &map, "edit", true);
        let Target::Search(bound, query) = action.target else {
            panic!("missing search slot")
        };
        assert_eq!(bound, chord);
        assert_eq!(query.auto_name, None);
        assert!(open_search(pid, owner as usize, chord));
        assert_eq!(
            crate::search::fill(pid, owner as usize, &query, || panic!("manual search")),
            crate::search::Outcome::Filled
        );
    }
    #[test]
    fn template_drag_closes_once_and_preserves_the_selected_options() {
        let mut app = isolated();
        app.page = "edit".into();
        app.connected = true;
        let search = parse_chord("Ctrl+K").unwrap();
        app.map = catalog(
            &crate::keymap::Bindings::from([("editSearchInEffects".into(), vec![search])]),
            false,
        );
        let templates:Vec<Template> = serde_json::from_value(serde_json::json!([
            {"category":"title","id":"title_text_plus","method":"fusion_title",
             "group":"Fusion 标题","origin":"内置","detail":"Text+","name":"Text+","value":"Text+","third_party":false},
            {"category":"transition","id":"transition_audio_crossfade","method":"audio_transition",
             "group":"音频转场","origin":"内置","detail":"Cross Fade","name":"交叉淡变","value":"Cross Fade 0 dB","third_party":false}
        ])).unwrap();
        add_templates(&mut app.map, &templates);
        for id in [
            "template:title_text_plus",
            "template:transition_audio_crossfade:start:right:10",
        ] {
            app.cfg.layouts.get_mut("edit").unwrap()[0] = id.into();
            app.open(wheel(Mode::Pending));
            app.right = true;
            app.mouse_in_workspace(WM_MOUSEMOVE, NORTH);
            assert!(app.mouse_in_workspace(WM_RBUTTONUP, NORTH));
            assert!(app.current.is_none() && app.painted.is_none() && app.slots.is_empty());
            let action = app.waiting.take().unwrap().action.unwrap();
            assert_eq!(action.id, id);
            assert_eq!(
                action.target,
                if id == "template:title_text_plus" {
                    Target::Search(
                        search,
                        SearchQuery {
                            term: "Text+".into(),
                            auto_name: Some("Text+".into()),
                        },
                    )
                } else {
                    Target::Template
                }
            );
            assert!(!app.mouse_in_workspace(WM_RBUTTONUP, NORTH));
            assert!(app.waiting.is_none());
            app.open(wheel(Mode::Pending));
            app.probe.stage = Stage::Editor;
            app.restrict_slots();
            assert!(!app.slots[0].enabled());
            app.cancel();
        }
    }
    #[test]
    fn right_drag_queues_one_effect_after_closing_the_wheel() {
        let mut app = isolated();
        app.page = "edit".into();
        app.connected = true;
        app.cfg.layouts.get_mut("edit").unwrap()[0] = "effect:ofx:FX/Blur".into();
        add_effects(
            &mut app.map,
            &[Effect {
                category: "ofx".into(),
                id: "FX/Blur".into(),
                name: "高斯模糊".into(),
                media: vec![Medium::Video],
            }],
        );
        app.open(wheel(Mode::Pending));
        app.right = true;
        app.mouse_in_workspace(WM_MOUSEMOVE, NORTH);
        assert!(app.mouse_in_workspace(WM_RBUTTONUP, NORTH));
        assert!(app.current.is_none() && app.painted.is_none());
        assert!(matches!(
            app.waiting.take().unwrap().action.unwrap().target,
            Target::Effect
        ));
        assert!(!app.mouse_in_workspace(WM_RBUTTONUP, NORTH));
        assert!(app.waiting.is_none());
    }
    #[test]
    fn confirmation_closes_and_cannot_fire_twice() {
        let mut app = isolated();
        for mode in [Mode::Pending, Mode::Hold, Mode::Tap] {
            app.open(wheel(mode));
            assert_eq!(app.current.unwrap().slot, None);
            app.mouse_in_workspace(WM_MOUSEMOVE, NORTH);
            match mode {
                Mode::Pending => {
                    app.right = true;
                    assert!(app.mouse_in_workspace(WM_RBUTTONUP, NORTH));
                    assert!(!app.mouse_in_workspace(WM_RBUTTONUP, NORTH));
                }
                Mode::Hold => {
                    app.release_trigger(NORTH);
                    app.release_trigger(NORTH);
                }
                Mode::Tap => {
                    assert!(app.mouse_in_workspace(WM_LBUTTONDOWN, NORTH));
                    assert!(app.mouse_in_workspace(WM_LBUTTONUP, NORTH));
                    assert!(!app.mouse_in_workspace(WM_LBUTTONUP, NORTH));
                }
                Mode::Drag => unreachable!(),
            }
            assert!(app.current.is_none() && app.painted.is_none() && app.clicked.is_none());
            assert!(app.slots.is_empty());
            assert_eq!(
                app.waiting.take().unwrap().action.unwrap().id,
                "chord:Space"
            );
            app.finish(NORTH);
            assert!(app.waiting.is_none() && app.current.is_none());
        }
    }
    #[test]
    fn click_cancel_and_foreground_loss_are_distinct() {
        let mut app = isolated();
        app.open(wheel(Mode::Pending));
        app.right = true;
        assert!(app.mouse_in_workspace(WM_RBUTTONUP, Pos { x: 1, y: 2 }));
        assert!(app.waiting.take().unwrap().action.is_none());
        app.open(wheel(Mode::Pending));
        app.right = true;
        app.mouse_in_workspace(WM_MOUSEMOVE, NORTH);
        app.mouse_in_workspace(WM_RBUTTONUP, Pos::default());
        assert!(app.waiting.is_none());
        app.open(wheel(Mode::Hold));
        app.release_trigger(NORTH);
        assert!(app.waiting.is_some());
        // No Resolve foreground is allowed for this fake PID.
        assert!(!app.mouse_event(WM_LBUTTONDOWN, NORTH));
        assert!(app.waiting.is_none());
        app.open(wheel(Mode::Tap));
        assert!(!app.keyboard_event(VK_F2, true));
        assert!(app.current.is_none() && app.waiting.is_none());
        assert!(!app.mouse_event(WM_RBUTTONDOWN, NORTH));
    }
    #[test]
    fn only_a_new_press_can_open_the_next_wheel() {
        let mut key = TriggerKey {
            consumed: Some(VK_F2),
            blocked: None,
        };
        for _ in 0..5 {
            assert_eq!(key.observe(VK_F2, true), Some(true));
        }
        assert_eq!(key.observe(VK_F2, false), Some(true));
        assert_eq!(key.observe(VK_F2, true), None);
        key.blocked = Some(VK_F2);
        assert_eq!(key.observe(VK_F2, true), Some(false));
        assert_eq!(key.observe(VK_F2, false), Some(false));
        assert_eq!(key.observe(VK_F2, true), None);
    }
    #[test]
    fn balanced_modifiers() {
        let events = key_events(parse_chord("Ctrl+Shift+Right").unwrap());
        assert_eq!(events.len(), 6);
        unsafe {
            let keys: Vec<_> = events.iter().map(|e| e.Anonymous.ki.wVk).collect();
            assert_eq!(
                keys,
                [VK_CONTROL, VK_SHIFT, VK_RIGHT, VK_RIGHT, VK_SHIFT, VK_CONTROL]
            );
            assert!(events.iter().all(|e| e.Anonymous.ki.dwExtraInfo == TAG));
            assert!(events[3].Anonymous.ki.dwFlags & KEYEVENTF_KEYUP != 0)
        }
    }
}
