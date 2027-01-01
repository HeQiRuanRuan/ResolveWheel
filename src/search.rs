//! Resolve Edit's own effects search. Only an exact, verified insert target
//! may receive a one-shot confirmation. Assisted searches stop after filling.
use crate::{
    model::{valid_content, SearchQuery},
    platform::{class, foreground, window_pid, workspace},
};
use std::{
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::BSTR,
    Win32::{System::Com::*, UI::Accessibility::*},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const LIMIT: Duration = Duration::from_millis(700);
const FIELD_ID: &str = "UiSearchPopupDialog.frameBackground.frameLineEdit.lineEdit";

fn popup(owner: HWND, active: HWND, parent: HWND, class: &str) -> bool {
    // Resolve 21 uses an unowned Qt popup. Its Win32 class is also used for
    // unrelated popups, so this check alone must never authorize typing.
    !owner.is_null()
        && !active.is_null()
        && active != owner
        && (parent.is_null() || parent == owner)
        && class
            .strip_prefix("qt")
            .and_then(|s| s.strip_suffix("qwindowpopupdropshadowsavebits"))
            .is_some_and(|version| {
                !version.is_empty() && version.bytes().all(|c| c.is_ascii_digit())
            })
}

fn active_popup(pid: u32, owner: HWND, active: HWND) -> bool {
    window_pid(owner) == pid
        && workspace(owner)
        && unsafe { IsWindowVisible(owner) != 0 && IsIconic(owner) == 0 }
        && popup(
            owner,
            active,
            unsafe { GetWindow(active, GW_OWNER) },
            &class(active),
        )
        && foreground(pid) == Some(active)
}

fn search_field(class: &str, id: &str) -> bool {
    class == "UiLineEdit" && id == FIELD_ID
}

fn inspect(
    client: &IUIAutomation,
    pid: u32,
    active: HWND,
) -> Option<(IUIAutomationElement, IUIAutomationElement)> {
    unsafe {
        let edit = client.GetFocusedElement().ok()?;
        if edit.CurrentProcessId().ok()? != pid as i32
            || edit.CurrentControlType().ok()? != UIA_EditControlTypeId
            || !search_field(
                &edit.CurrentClassName().ok()?.to_string(),
                &edit.CurrentAutomationId().ok()?.to_string(),
            )
            || !edit.CurrentHasKeyboardFocus().ok()?.as_bool()
            || !edit.CurrentIsEnabled().ok()?.as_bool()
            || edit.CurrentIsOffscreen().ok()?.as_bool()
            || edit.CurrentIsPassword().ok()?.as_bool()
        {
            return None;
        }
        let pattern = edit
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()?;
        if pattern.CurrentIsReadOnly().ok()?.as_bool() {
            return None;
        }
        // Qt line edits often have no HWND. Walk up to the actual popup and
        // reject stale elements from a different window or another process.
        let walker = client.RawViewWalker().ok()?;
        let mut node = edit.clone();
        for _ in 0..6 {
            node = walker.GetParentElement(&node).ok()?;
            if node.CurrentProcessId().ok()? != pid as i32 {
                return None;
            }
            if node.CurrentClassName().ok()? == "UiSearchPopupDialog" {
                return (node.CurrentNativeWindowHandle().ok()?.0 == active)
                    .then_some((edit, node));
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Interrupted,
    Filled,
    Submitted,
}

fn interrupted() -> bool {
    [
        VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_ESCAPE, VK_RETURN, VK_LBUTTON,
        VK_RBUTTON, VK_MBUTTON, VK_UP, VK_DOWN, VK_TAB, VK_END, VK_HOME, VK_PRIOR, VK_NEXT,
    ]
    .into_iter()
    .any(|vk| unsafe { GetAsyncKeyState(vk as i32) < 0 })
}

fn exact_index(query: &SearchQuery, rows: &[(String, bool)]) -> Option<usize> {
    let expected = query.auto_name.as_deref()?;
    let mut exact = rows
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| name == expected || name == &query.term);
    let (index, _) = exact.next()?;
    // Never scroll beyond the visible results or choose between duplicates.
    (index < 8 && exact.next().is_none()).then_some(index)
}

fn selected_at(rows: &[(String, bool)], index: usize) -> bool {
    index < rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, (_, selected))| *selected == (i == index))
}

struct Results {
    list: IUIAutomationElement,
    rows: Vec<(String, bool)>,
}

impl Results {
    fn same_names(&self, other: &Self) -> bool {
        self.rows
            .iter()
            .map(|r| &r.0)
            .eq(other.rows.iter().map(|r| &r.0))
    }
}

fn results(client: &IUIAutomation, pid: u32, dialog: &IUIAutomationElement) -> Option<Results> {
    unsafe {
        let all = client.CreateTrueCondition().ok()?;
        let frame = client
            .RawViewWalker()
            .ok()?
            .GetFirstChildElement(dialog)
            .ok()?;
        if frame.CurrentAutomationId().ok()? != "UiSearchPopupDialog.frameBackground" {
            return None;
        }
        let children = frame.FindAll(TreeScope_Children, &all).ok()?;
        let mut list = None;
        for i in 0..children.Length().ok()? {
            let elem = children.GetElement(i).ok()?;
            if elem.CurrentAutomationId().ok()? == "UiSearchPopupDialog.frameBackground.listView" {
                if list.is_some()
                    || elem.CurrentProcessId().ok()? != pid as i32
                    || elem.CurrentClassName().ok()? != "UiSearchListView"
                    || elem.CurrentControlType().ok()? != UIA_ListControlTypeId
                    || elem.CurrentIsOffscreen().ok()?.as_bool()
                    || !elem.CurrentIsEnabled().ok()?.as_bool()
                {
                    return None;
                }
                list = Some(elem);
            }
        }
        let list = list?;
        let items = list.FindAll(TreeScope_Children, &all).ok()?;
        let count = items.Length().ok()?;
        if !(1..=64).contains(&count) {
            return None;
        }
        let mut rows = Vec::with_capacity(count as usize);
        for i in 0..count {
            let item = items.GetElement(i).ok()?;
            if item.CurrentProcessId().ok()? != pid as i32
                || item.CurrentControlType().ok()? != UIA_ListItemControlTypeId
            {
                return None;
            }
            let selected = item
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
                .ok()?
                .CurrentIsSelected()
                .ok()?
                .as_bool();
            // Qt reports the list as GetFocusedElement after Down, but sets
            // HasKeyboardFocus on its selected row, not on the list itself.
            if selected
                && (!item.CurrentHasKeyboardFocus().ok()?.as_bool()
                    || item.CurrentIsOffscreen().ok()?.as_bool()
                    || !item.CurrentIsEnabled().ok()?.as_bool())
            {
                return None;
            }
            rows.push((item.CurrentName().ok()?.to_string(), selected));
        }
        Some(Results { list, rows })
    }
}

fn post_key(active: HWND, key: u16, scan: u32) -> bool {
    // A targeted message never delivers Enter to a newly focused app.
    unsafe {
        let down = scan << 16 | 1;
        if PostMessageW(active, WM_KEYDOWN, key as usize, down as isize) == 0 {
            return false;
        }
        PostMessageW(active, WM_KEYUP, key as usize, (down | 0xc0000000) as isize);
    }
    true
}

fn wait(
    client: &IUIAutomation,
    pid: u32,
    owner: HWND,
    query: &SearchQuery,
    start: Instant,
    validate: impl FnOnce() -> bool,
) -> Option<Outcome> {
    let mut active: HWND = null_mut();
    let mut first: Option<IUIAutomationElement> = None;
    let (edit, dialog, value) = loop {
        if start.elapsed() >= LIMIT || interrupted() {
            return None;
        }
        let h = foreground(pid)?;
        if h != owner || !active.is_null() {
            if (!active.is_null() && active != h) || !active_popup(pid, owner, h) {
                return None;
            }
            active = h;
            let current = inspect(client, pid, active);
            if let Some(previous) = first {
                let (edit, dialog) = current?;
                unsafe {
                    if !client.CompareElements(&previous, &edit).ok()?.as_bool() {
                        return None;
                    }
                    let value = edit
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .ok()?;
                    if interrupted()
                        || !active_popup(pid, owner, active)
                        || start.elapsed() >= LIMIT
                    {
                        return None;
                    }
                    // Set the actual control's value, never send text to whichever
                    // window happens to be active when the keyboard queue drains.
                    value.SetValue(&BSTR::from(query.term.as_str())).ok()?;
                    break (edit, dialog, value);
                }
            }
            first = current.map(|pair| pair.0);
        }
        thread::sleep(Duration::from_millis(20));
    };
    let verify = |list: Option<&IUIAutomationElement>| unsafe {
        value.CurrentValue().is_ok_and(|v| v == query.term.as_str())
            && edit.CurrentIsEnabled().is_ok_and(|b| b.as_bool())
            && dialog
                .CurrentNativeWindowHandle()
                .is_ok_and(|h| h.0 == active)
            && (list.is_some() || edit.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool()))
            && client
                .GetFocusedElement()
                .and_then(|current| client.CompareElements(list.unwrap_or(&edit), &current))
                .is_ok_and(|same| same.as_bool())
            && !interrupted()
            && active_popup(pid, owner, active)
    };
    if !verify(None) {
        return None;
    }
    if query.auto_name.is_none() {
        return Some(Outcome::Filled);
    }
    let until = start + Duration::from_millis(1200);
    while Instant::now() < until {
        thread::sleep(Duration::from_millis(35));
        if !verify(None) {
            return None;
        }
        let Some(initial) = results(client, pid, &dialog) else {
            continue;
        };
        if !selected_at(&initial.rows, 0) {
            return None;
        }
        let Some(target) = exact_index(query, &initial.rows) else {
            continue;
        };
        let same_results = |index| -> Option<bool> {
            let current = results(client, pid, &dialog)?;
            Some(
                unsafe {
                    client
                        .CompareElements(&initial.list, &current.list)
                        .ok()?
                        .as_bool()
                } && initial.same_names(&current)
                    && selected_at(&current.rows, index),
            )
        };
        // Resolve transfers focus from the search field to the list on Down.
        // Verify each step, only for automatic titles and generators.
        let mut focus = None;
        for step in 1..=target {
            if !verify(focus) || Instant::now() >= until || !post_key(active, VK_DOWN, 0x150) {
                return None;
            }
            thread::sleep(Duration::from_millis(35));
            focus = Some(&initial.list);
            if !verify(focus) || !same_results(step)? {
                return None;
            }
        }
        if !verify(focus) || !validate() {
            return None;
        }
        thread::sleep(Duration::from_millis(25));
        if !verify(focus) || !same_results(target)? || !verify(focus) || Instant::now() >= until {
            return None;
        }
        return post_key(active, VK_RETURN, 0x1c).then_some(Outcome::Submitted);
    }
    Some(Outcome::Filled)
}

pub fn fill(
    pid: u32,
    owner: usize,
    query: &SearchQuery,
    validate: impl FnOnce() -> bool,
) -> Outcome {
    let start = Instant::now();
    let owner = owner as HWND;
    if pid == 0
        || owner.is_null()
        || !valid_content(&query.term)
        || query.auto_name.as_ref().is_some_and(|n| !valid_content(n))
        || window_pid(owner) != pid
        || !workspace(owner)
        || unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_err() }
    {
        return Outcome::Interrupted;
    }
    let client: windows::core::Result<IUIAutomation> =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
    let outcome = client
        .ok()
        .and_then(|client| wait(&client, pid, owner, query, start, validate));
    unsafe { CoUninitialize() };
    outcome.unwrap_or(Outcome::Interrupted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_unique_exact_result_can_be_targeted() {
        let query = SearchQuery {
            term: "Solid Color".into(),
            auto_name: Some("纯色".into()),
        };
        let selected = |s: &str| (s.into(), true);
        let other = |s: &str| (s.into(), false);
        assert_eq!(exact_index(&query, &[selected("纯色")]), Some(0));
        assert_eq!(
            exact_index(&query, &[selected("Solid Color"), other("Solid Color 2")]),
            Some(0)
        );
        let rows = [selected("其他"), other("纯色")];
        assert_eq!(exact_index(&query, &rows), Some(1));
        assert!(!selected_at(&rows, 1));
        assert!(selected_at(&[other("其他"), selected("纯色")], 1));
        assert!(!selected_at(&[selected("其他"), selected("纯色")], 1));
        assert!(!selected_at(&[other("其他"), other("纯色")], 1));
        assert!(!selected_at(&[], 0));
        for rows in [
            vec![],
            vec![selected("纯色渐变")],
            vec![selected("solid color")],
            vec![selected("纯色"), other("纯色")],
            vec![selected("纯色"), other("Solid Color")],
        ] {
            assert_eq!(exact_index(&query, &rows), None);
        }
        let manual = SearchQuery {
            term: "Text+".into(),
            auto_name: None,
        };
        assert_eq!(exact_index(&manual, &[selected("Text+")]), None);
        let mut many = vec![other("其他"); 8];
        many.push(other("纯色"));
        assert_eq!(exact_index(&query, &many), None);
    }

    #[test]
    fn requires_a_separate_resolve_popup() {
        let owner = 101usize as HWND;
        let other = 102usize as HWND;
        let class = "qt5152qwindowpopupdropshadowsavebits";
        assert!(popup(owner, other, null_mut(), class));
        assert!(popup(owner, other, owner, class));
        assert!(!popup(owner, owner, null_mut(), class));
        assert!(!popup(owner, other, 103usize as HWND, class));
        assert!(!popup(owner, other, owner, "qt5152qwindowicon"));
        assert!(!popup(
            owner,
            other,
            owner,
            "qtqwindowpopupdropshadowsavebits"
        ));
    }

    #[test]
    fn generic_search_boxes_and_normal_edits_never_qualify() {
        assert!(search_field("UiLineEdit", FIELD_ID));
        assert!(!search_field("QLineEdit", FIELD_ID));
        for name in [
            "",
            "Search",
            "UiSearchPopupDialog",
            "frameLineEdit.lineEdit",
            "UiMediaPool.frameBackground.frameLineEdit.lineEdit",
            "UiSearchPopupDialog.frameBackground.frameLineEdit.lineEdit2",
        ] {
            assert!(!search_field("UiLineEdit", name));
        }
    }
}
