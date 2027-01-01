//! Read-only acceptance test. RESOLVE_HWND can select a workspace (decimal or
//! 0x hex). Optional RESOLVE_STATE=foreground|background|minimized verifies the
//! setup without changing focus, minimizing windows or sending any input.
use std::{
    env,
    mem::{size_of, zeroed},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

fn process(key: &str, name: &str) -> u32 {
    let pid = env::var(key).expect(key).parse::<u32>().expect(key);
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        assert!(!handle.is_null(), "Cannot query {key}={pid}");
        let mut path = [0u16; 2048];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(handle);
        assert_ne!(ok, 0);
        let path = String::from_utf16_lossy(&path[..n as usize]);
        assert!(
            path.rsplit('\\').next().unwrap().eq_ignore_ascii_case(name),
            "{key} must identify {name}"
        );
    }
    pid
}

fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn windows(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> BOOL {
        let (pid, list) = &mut *(param as *mut (u32, Vec<HWND>));
        if owner(hwnd) == *pid {
            list.push(hwnd);
        }
        1
    }
    let mut data = (pid, Vec::new());
    assert_ne!(
        unsafe { EnumWindows(Some(collect), (&mut data as *mut _) as LPARAM) },
        0
    );
    data.1
}

fn class(hwnd: HWND) -> String {
    let mut buf = [0u16; 160];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n as usize]).to_lowercase()
}

fn workspace(pid: u32) -> HWND {
    let selected = env::var("RESOLVE_HWND").ok().map(|value| {
        let value = value.trim();
        let handle = match value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))
        {
            Some(hex) => usize::from_str_radix(hex, 16),
            None => value.parse(),
        };
        handle.expect("RESOLVE_HWND must be decimal or hex") as HWND
    });
    let mut candidates = windows(pid).into_iter().filter(|&h| unsafe {
        if IsWindowVisible(h) == 0 || !GetWindow(h, GW_OWNER).is_null() {
            return false;
        }
        if let Some(selected) = selected {
            return h == selected;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        let name = class(h);
        let mut rect: RECT = zeroed();
        !title.contains("项目管理")
            && !title.contains("project manager")
            && ![
                "dialog",
                "popup",
                "splash",
                "toolwindow",
                "menu",
                "projectmanager",
                "#32770",
            ]
            .iter()
            .any(|s| name.contains(s))
            && (title.contains("davinci resolve") || name.contains("mainwindow"))
            && (IsIconic(h) != 0
                || (GetClientRect(h, &mut rect) != 0 && rect.right >= 540 && rect.bottom >= 320))
    });
    let hwnd = candidates
        .next()
        .expect("No matching Resolve workspace, check RESOLVE_HWND");
    assert!(
        candidates.next().is_none(),
        "Multiple workspaces, set RESOLVE_HWND"
    );
    hwnd
}

fn focus() -> (HWND, HWND) {
    unsafe {
        let front = GetForegroundWindow();
        assert!(!front.is_null());
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..zeroed()
        };
        assert_ne!(GetGUIThreadInfo(0, &mut info), 0);
        (front, info.hwndFocus)
    }
}

#[test]
#[ignore = "requires RESOLVE_WHEEL_PID, RESOLVE_PID and a running Resolve workspace"]
fn installed_icon_matches_bottom_bar() {
    let app = process("RESOLVE_WHEEL_PID", "ResolveWheel.exe");
    let resolve = process("RESOLVE_PID", "Resolve.exe");
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let initial = focus();
        let main = workspace(resolve);
        let minimized = IsIconic(main) != 0;
        let state = if minimized {
            "minimized"
        } else if initial.0 == main {
            "foreground"
        } else {
            "background"
        };
        if let Ok(expected) = env::var("RESOLVE_STATE") {
            assert_eq!(state, expected, "Unexpected Resolve state");
        }
        eprintln!("Resolve {main:p} is {state}");
        let icons: Vec<_> = windows(app)
            .into_iter()
            .filter(|&h| class(h) == "static")
            .collect();
        assert_eq!(
            icons.len(),
            1,
            "Expected one settings shortcut, including when hidden"
        );
        let icon = icons[0];
        assert_ne!(owner(initial.0), app, "Wheel stole foreground");

        // Allow the timer to settle, then require consecutive stable samples.
        let start = Instant::now();
        let mut stable = 0;
        loop {
            assert_eq!(focus(), initial, "Foreground or keyboard focus changed");
            assert_eq!(owner(main), resolve);
            assert_eq!(owner(icon), app);
            assert_eq!(IsIconic(main) != 0, minimized);
            let visible = IsWindowVisible(icon) != 0;
            let above = GetWindow(main, GW_HWNDPREV);
            let aligned = if minimized {
                !visible
            } else {
                visible && above == icon
            };
            stable = if aligned { stable + 1 } else { 0 };
            if stable == 5 {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_millis(650),
                "Icon {icon:p} visible={visible}, window immediately above Resolve={above:p}"
            );
            sleep(Duration::from_millis(25));
        }
        let style = GetWindowLongW(icon, GWL_EXSTYLE) as u32;
        let expected = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        assert_eq!(style & expected, expected);
        assert_eq!(style & WS_EX_TOPMOST, 0, "Icon must stay non-topmost");
        if minimized {
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        let mut client: RECT = zeroed();
        assert_ne!(ClientToScreen(main, &mut origin), 0);
        assert_ne!(GetClientRect(main, &mut client), 0);
        let dpi = GetDpiForWindow(main) as i32;
        let px = |logical: i32| (logical * dpi + 48) / 96;
        let mut r: RECT = zeroed();
        assert_ne!(GetWindowRect(icon, &mut r), 0);
        assert_eq!((r.right - r.left, r.bottom - r.top), (px(24), px(24)));
        let x = r.left + px(24) / 2 - origin.x;
        let y = origin.y + client.bottom - r.top - px(24) / 2;
        eprintln!("Visible wheel icon: {x}px from left, {y}px from bottom at {dpi} DPI");
        assert_eq!((x, y), (px(240), px(15)));
        assert_eq!(focus(), initial);
    }
}
