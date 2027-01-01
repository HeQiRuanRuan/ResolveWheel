//! Resolve's Qt editors can share one HWND with the whole page. Compare the
//! actual focused UI Automation element at opening and at confirmation. Never
//! read any edit control's value. All COM work stays off the input hook.
use crate::platform::{foreground, window_pid};
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{System::Com::*, UI::Accessibility::*};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Focus {
    pub owner: usize,
    handle: usize,
    pub editing: bool,
    native_edit: bool,
}
// A menu or window drag owns input until the desktop thread releases it.
pub fn input_context(hwnd: HWND) -> Option<GUITHREADINFO> {
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, null_mut());
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..zeroed()
        };
        (tid != 0
            && GetGUIThreadInfo(tid, &mut gui) != 0
            && gui.hwndMenuOwner.is_null()
            && gui.hwndMoveSize.is_null())
        .then_some(gui)
    }
}
impl Focus {
    pub fn read(hwnd: HWND) -> Option<Self> {
        let gui = input_context(hwnd)?;
        unsafe {
            let h = gui.hwndFocus;
            if !h.is_null()
                && (GetAncestor(h, GA_ROOT) != hwnd || window_pid(h) != window_pid(hwnd))
            {
                return None;
            }
            let name = crate::platform::class(h);
            let native_edit = name == "edit" || name.starts_with("richedit");
            if native_edit
                && (GetWindowLongW(h, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) != 0
                    || IsWindowEnabled(h) == 0)
            {
                return None;
            }
            let editing = native_edit
                || !gui.hwndCaret.is_null()
                || ["lineedit", "textedit", "combobox", "spinbox", "inputmethod"]
                    .iter()
                    .any(|s| name.contains(s));
            Some(Self {
                owner: hwnd as usize,
                handle: h as usize,
                editing,
                native_edit,
            })
        }
    }
    pub fn matches(self, pid: u32) -> bool {
        let h = self.owner as HWND;
        foreground(pid) == Some(h) && Self::read(h) == Some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Inspecting,
    Normal,
    Editor,
    Blocked,
    Checking,
    Confirmed,
}
struct Query {
    pid: u32,
    native: Focus,
    issued: Instant,
    seq: u64,
    confirm: bool,
    reply: mpsc::Sender<(Stage, Instant)>,
}
enum Element {
    Native,
    Automation(IUIAutomationElement),
}
fn inspect(client: Option<&IUIAutomation>, q: &Query) -> Result<Element, Stage> {
    if !q.native.matches(q.pid) {
        return Err(Stage::Blocked);
    }
    if q.native.native_edit {
        return Ok(Element::Native);
    }
    let not_edit = if q.native.editing {
        Stage::Blocked
    } else {
        Stage::Normal
    };
    if q.native.handle == 0 {
        return Err(not_edit);
    }
    unsafe {
        let item = client
            .ok_or(not_edit)?
            .GetFocusedElement()
            .map_err(|_| not_edit)?;
        if item.CurrentProcessId().ok() != Some(q.pid as i32) {
            return Err(Stage::Blocked);
        }
        let kind = item.CurrentControlType().map_err(|_| not_edit)?;
        if kind != UIA_EditControlTypeId
            && kind != UIA_DocumentControlTypeId
            && kind != UIA_TextControlTypeId
        {
            return Err(not_edit);
        }
        if !item.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
            || !item.CurrentIsEnabled().is_ok_and(|v| v.as_bool())
            || !item.CurrentIsPassword().is_ok_and(|v| !v.as_bool())
        {
            return Err(Stage::Blocked);
        }
        // Qt 5 may expose line edits as Text. Static labels must never qualify.
        if kind != UIA_EditControlTypeId
            && item
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .is_err()
        {
            return Err(not_edit);
        }
        let value = item
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .map_err(|_| Stage::Blocked)?;
        if !value.CurrentIsReadOnly().is_ok_and(|v| !v.as_bool()) {
            return Err(Stage::Blocked);
        }
        Ok(Element::Automation(item))
    }
}
fn same(client: Option<&IUIAutomation>, a: &Element, b: &Element) -> bool {
    match (a, b) {
        (Element::Native, Element::Native) => true,
        (Element::Automation(a), Element::Automation(b)) => {
            client.is_some_and(|c| unsafe { c.CompareElements(a, b).is_ok_and(|v| v.as_bool()) })
        }
        _ => false,
    }
}
fn worker(rx: Receiver<Query>) {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    {
        let mut client: Option<IUIAutomation> = None;
        let mut first: Option<(u64, Element)> = None;
        for query in rx {
            if query.issued.elapsed() >= PROBE_TIMEOUT {
                let _ = query.reply.send((Stage::Blocked, Instant::now()));
                continue;
            }
            if initialized && client.is_none() {
                client =
                    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };
            }
            let target = inspect(client.as_ref(), &query);
            let result = if query.confirm {
                match (first.take(), target) {
                    (Some((seq, a)), Ok(b))
                        if seq == query.seq
                            && same(client.as_ref(), &a, &b)
                            && query.native.matches(query.pid) =>
                    {
                        Stage::Confirmed
                    }
                    _ => Stage::Blocked,
                }
            } else {
                first = None;
                match target {
                    Ok(element) => {
                        first = Some((query.seq, element));
                        Stage::Editor
                    }
                    Err(stage) => stage,
                }
            };
            let _ = query.reply.send((result, Instant::now()));
        }
    }
    if initialized {
        unsafe { CoUninitialize() };
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_millis(750);
pub struct Probe {
    requests: SyncSender<Query>,
    seq: u64,
    response: Option<Receiver<(Stage, Instant)>>,
    sent: Instant,
    pub stage: Stage,
}
impl Probe {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel(2);
        thread::spawn(move || worker(rx));
        Self {
            requests: tx,
            seq: 0,
            response: None,
            stage: Stage::Normal,
            sent: Instant::now(),
        }
    }
    pub fn reset(&mut self) {
        self.stage = Stage::Normal;
        self.response = None;
    }
    pub fn request(&mut self, pid: u32, native: Focus, confirm: bool) {
        self.sent = Instant::now();
        if !confirm {
            self.seq = self.seq.wrapping_add(1);
        }
        let (reply, rx) = mpsc::channel();
        let q = Query {
            pid,
            native,
            issued: self.sent,
            seq: self.seq,
            confirm,
            reply,
        };
        self.response = Some(rx);
        self.stage = if self.requests.try_send(q).is_err() {
            Stage::Blocked
        } else if confirm {
            Stage::Checking
        } else {
            Stage::Inspecting
        };
    }
    pub fn poll(&mut self) -> bool {
        let Some(rx) = self.response.as_ref() else {
            return false;
        };
        let next = match rx.try_recv() {
            _ if self.sent.elapsed() >= PROBE_TIMEOUT => Stage::Blocked,
            Ok((Stage::Confirmed, t)) if t.elapsed() > Duration::from_millis(80) => Stage::Blocked,
            Ok((stage, _)) => stage,
            Err(TryRecvError::Empty) => return false,
            Err(_) => Stage::Blocked,
        };
        self.response = None;
        self.stage = next;
        true
    }
}

// A printable activation key may also be normal text. Qt often reuses the
// workspace HWND without exposing a native caret. Check before the key arrives
// so the low-level hook never has to wait on COM or replay typed characters.
pub struct KeyGuard {
    probe: Probe,
    checked: Option<Focus>,
    allowed: Option<(Focus, Instant)>,
}
impl KeyGuard {
    pub fn new() -> Self {
        Self {
            probe: Probe::new(),
            checked: None,
            allowed: None,
        }
    }
    pub fn invalidate(&mut self) {
        self.probe.reset();
        self.checked = None;
        self.allowed = None;
    }
    pub fn allowed(&self, focus: Focus) -> bool {
        self.allowed
            .is_some_and(|(f, t)| f == focus && t.elapsed() < Duration::from_millis(450))
    }
    pub fn refresh(&mut self, owner: HWND, pid: u32) {
        if self.probe.poll() {
            self.allowed = self
                .checked
                .filter(|_| self.probe.stage == Stage::Normal)
                .map(|f| (f, self.probe.sent));
        }
        if self.checked.is_some()
            && (self.probe.stage == Stage::Inspecting
                || self.probe.sent.elapsed() < Duration::from_millis(220))
        {
            return;
        }
        self.checked = Focus::read(owner);
        if let Some(f) = self.checked.filter(|f| !f.editing) {
            self.probe.request(pid, f, false);
        } else {
            self.allowed = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_key_needs_recent_normal_focus() {
        let mut guard = KeyGuard::new();
        let f = Focus {
            owner: 10,
            handle: 11,
            editing: false,
            native_edit: false,
        };
        assert!(!guard.allowed(f));
        guard.allowed = Some((f, Instant::now()));
        assert!(guard.allowed(f));
        assert!(!guard.allowed(Focus { handle: 12, ..f }));
        guard.invalidate();
        assert!(!guard.allowed(f));
        guard.allowed = Some((f, Instant::now() - Duration::from_secs(1)));
        assert!(!guard.allowed(f));
    }

    #[test]
    fn expired_or_cancelled_probe_never_confirms() {
        let mut probe = Probe::new();
        for (issued, replied) in [(800, 0), (50, 90)] {
            let (tx, rx) = mpsc::channel();
            probe.response = Some(rx);
            probe.sent = Instant::now() - Duration::from_millis(issued);
            tx.send((
                Stage::Confirmed,
                Instant::now() - Duration::from_millis(replied),
            ))
            .unwrap();
            assert!(probe.poll());
            assert_eq!(probe.stage, Stage::Blocked);
        }
        let (tx, rx) = mpsc::channel();
        probe.response = Some(rx);
        probe.reset();
        assert!(tx.send((Stage::Confirmed, Instant::now())).is_err());
        assert!(!probe.poll());
        assert_eq!(probe.stage, Stage::Normal);
    }

    #[test]
    #[ignore = "requires an editable input focused in the foreground Resolve workspace"]
    fn live_editor_without_input() {
        let owner = unsafe { GetForegroundWindow() };
        assert!(crate::platform::workspace(owner));
        let pid = window_pid(owner);
        let focus = Focus::read(owner).expect("no usable foreground focus");
        eprintln!(
            "native editing flag: {}, focused window class: {}",
            focus.editing,
            crate::platform::class(focus.handle as HWND)
        );
        let mut probe = Probe::new();
        for stage in [Stage::Editor, Stage::Confirmed] {
            probe.request(pid, focus, stage == Stage::Confirmed);
            while !probe.poll() {
                thread::sleep(Duration::from_millis(5));
            }
            eprintln!("{:?} after {:?}", probe.stage, probe.sent.elapsed());
            assert_eq!(probe.stage, stage);
        }
    }
}
