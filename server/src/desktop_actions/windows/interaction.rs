use super::{
    class, dimensions, safe_text_char, sensitive, Selected, WindowAction, BLOCKED, CHANGED, FOCUS,
    READY,
};
use ::windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        Variant::VARIANT,
    },
    UI::{
        Accessibility::{
            CUIAutomation8, IUIAutomation2, IUIAutomationElement, TreeScope_Subtree,
            UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
            UIA_IsPasswordPropertyId,
        },
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};
use std::mem::size_of;

#[link(name = "user32")]
extern "system" {
    fn GetDpiForWindow(hwnd: HWND) -> u32;
}

fn page_top(selected: &Selected) -> Result<i32, String> {
    let mut origin = POINT::default();
    // SAFETY: the browser's first 48 logical pixels host another WebView,
    // which must never receive a website action.
    unsafe {
        let dpi = GetDpiForWindow(selected.hwnd);
        if dpi == 0 || dpi > 960 || !ClientToScreen(selected.hwnd, &mut origin).as_bool() {
            return Err(FOCUS.into());
        }
        origin
            .y
            .checked_add((48 * dpi).div_ceil(96) as i32)
            .ok_or_else(|| FOCUS.into())
    }
}

fn key_code(key: &str) -> Option<VIRTUAL_KEY> {
    Some(match key {
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "home" => VK_HOME,
        "end" => VK_END,
        "page_up" => VK_PRIOR,
        "page_down" => VK_NEXT,
        "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "backspace" => VK_BACK,
        _ => return None,
    })
}

pub(super) fn validate(action: &WindowAction) -> Result<(), String> {
    match action {
        WindowAction::Scroll { delta, .. } if !matches!(*delta, -6..=-1 | 1..=6) => {
            Err("滚动应为 1 至 6 格，正数向上、负数向下。".into())
        }
        WindowAction::TypeText { text }
            if text.trim().is_empty()
                || text.len() > 2000
                || text.chars().count() > 500
                || !text.chars().all(safe_text_char) =>
        {
            Err("请输入 1 至 500 个可见字符，不含换行或控制字符。".into())
        }
        WindowAction::Key { key } if key_code(key).is_none() => {
            Err("不支持该按键或组合键。".into())
        }
        _ => Ok(()),
    }
}

fn position(rect: RECT, x: i32, y: i32) -> Option<POINT> {
    let (width, height) = dimensions(rect)?;
    if !(0..width as i32).contains(&x) || !(0..height as i32).contains(&y) {
        return None;
    }
    Some(POINT {
        x: rect.left.checked_add(x)?,
        y: rect.top.checked_add(y)?,
    })
}

fn packed(point: POINT) -> Result<LPARAM, String> {
    let x = i16::try_from(point.x).map_err(|_| CHANGED)?;
    let y = i16::try_from(point.y).map_err(|_| CHANGED)?;
    Ok(LPARAM((x as u16 as isize) | ((y as u16 as isize) << 16)))
}

fn wheel(delta: i32) -> WPARAM {
    WPARAM(((delta * 120) as i16 as u16 as usize) << 16)
}

fn gui(selected: &Selected) -> Result<GUITHREADINFO, String> {
    // SAFETY: inspect only a snapshot of the current foreground thread and
    // the modifier state immediately before one requested action.
    unsafe {
        if GetForegroundWindow() != selected.hwnd {
            return Err(FOCUS.into());
        }
        let mut state = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(0, &mut state).map_err(|_| FOCUS)?;
        if state.hwndActive != selected.hwnd
            || !state.hwndMenuOwner.is_invalid()
            || !state.hwndCapture.is_invalid()
            || !state.hwndMoveSize.is_invalid()
            || state.flags.0 & !GUI_CARETBLINKING.0 != 0
        {
            return Err(FOCUS.into());
        }
        if [
            VK_SHIFT,
            VK_CONTROL,
            VK_MENU,
            VK_LWIN,
            VK_RWIN,
            VK_LBUTTON,
            VK_RBUTTON,
            VK_MBUTTON,
            VK_XBUTTON1,
            VK_XBUTTON2,
        ]
        .iter()
        .any(|key| GetAsyncKeyState(key.0 as i32) < 0)
        {
            return Err(READY.into());
        }
        Ok(state)
    }
}

fn check_receiver(selected: &Selected, target: HWND) -> Result<(), String> {
    // SAFETY: never treat an invalid HWND as a thread/broadcast destination.
    unsafe {
        let mut pid = 0;
        if target.is_invalid()
            || GetWindowThreadProcessId(target, Some(&mut pid)) == 0
            || !selected.accepts_process(pid)
            || GetAncestor(target, GA_ROOT) != selected.hwnd
            || !IsWindowEnabled(target).as_bool()
            || !IsWindowVisible(target).as_bool()
            || !IsWindowUnicode(target).as_bool()
        {
            return Err(FOCUS.into());
        }
        let name = class(target).ok_or(BLOCKED)?.to_lowercase();
        if sensitive(&name)
            || name == "#32770"
            || (name.contains("edit") && GetWindowLongW(target, GWL_STYLE) & ES_PASSWORD != 0)
        {
            return Err(BLOCKED.into());
        }
    }
    Ok(())
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created after successful CoInitializeEx on this worker.
        unsafe {
            CoUninitialize();
        }
    }
}

pub(super) struct Accessibility {
    automation: IUIAutomation2,
    _apartment: Apartment, // release COM interfaces before CoUninitialize
}

impl Accessibility {
    pub(super) fn connect() -> Result<Self, String> {
        // SAFETY: the desktop dispatches requests on a dedicated worker.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|_| BLOCKED)?;
            let apartment = Apartment;
            let automation: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                    .map_err(|_| BLOCKED)?;
            automation.SetConnectionTimeout(1000).map_err(|_| BLOCKED)?;
            automation
                .SetTransactionTimeout(1500)
                .map_err(|_| BLOCKED)?;
            Ok(Self {
                automation,
                _apartment: apartment,
            })
        }
    }

    pub(super) fn check_window(&self, selected: &Selected) -> Result<(), String> {
        // Fail closed if UI Automation cannot check for password fields.
        // Only request the password flag. Never query user-entered values.
        unsafe {
            let root = self
                .automation
                .ElementFromHandle(selected.hwnd)
                .map_err(|_| BLOCKED)?;
            if root.CurrentProcessId().map_err(|_| BLOCKED)? as u32 != selected.pid
                || root.CurrentNativeWindowHandle().map_err(|_| BLOCKED)? != selected.hwnd
            {
                return Err(BLOCKED.into());
            }
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true))
                .map_err(|_| BLOCKED)?;
            let protected = root
                .FindAll(TreeScope_Subtree, &condition)
                .map_err(|_| BLOCKED)?;
            if protected.Length().map_err(|_| BLOCKED)? != 0 {
                return Err("检测到密码控件，请在此页面手动操作。".into());
            }
        }
        Ok(())
    }

    // A website cannot request browser chrome, other tabs, the URL field,
    // or the independent toolbar. Coordinates remain in whole-window pixels.
    pub(super) fn page_area(&self, selected: &Selected) -> Result<Option<RECT>, String> {
        if !selected.target.browser {
            return Ok(None);
        }
        let minimum = if selected.internal.is_some() {
            page_top(selected)?
        } else {
            selected.rect.top
        };
        let mut largest = 0;
        let mut visible = None;
        // SAFETY: read UIA geometry only; ignore background tabs and frames.
        unsafe {
            let root = self
                .automation
                .ElementFromHandle(selected.hwnd)
                .map_err(|_| BLOCKED)?;
            let cond = self
                .automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_DocumentControlTypeId.0),
                )
                .map_err(|_| BLOCKED)?;
            let docs = root
                .FindAll(TreeScope_Subtree, &cond)
                .map_err(|_| BLOCKED)?;
            for i in 0..docs.Length().map_err(|_| BLOCKED)?.min(64) {
                let doc = docs.GetElement(i).map_err(|_| BLOCKED)?;
                if doc.CurrentIsOffscreen().map_err(|_| BLOCKED)?.as_bool()
                    || !selected
                        .accepts_process(doc.CurrentProcessId().map_err(|_| BLOCKED)? as u32)
                {
                    continue;
                }
                let rect = doc.CurrentBoundingRectangle().map_err(|_| BLOCKED)?;
                let clipped = RECT {
                    left: rect.left.max(selected.rect.left),
                    top: rect.top.max(minimum),
                    right: rect.right.min(selected.rect.right),
                    bottom: rect.bottom.min(selected.rect.bottom),
                };
                if let Some((width, height)) = dimensions(clipped) {
                    if width * height > largest {
                        largest = width * height;
                        visible = Some(clipped);
                    }
                }
            }
        }
        if visible.is_none() {
            return Err("无法确认网页正文区域，请等待网页加载后重试。".into());
        }
        Ok(visible)
    }

    fn check_control(
        &self,
        selected: &Selected,
        point: Option<POINT>,
        editing: bool,
    ) -> Result<(), String> {
        // SAFETY: metadata-only UIA queries. Require the browser's visible
        // document subtree, never its omnibox, extensions or browser chrome.
        unsafe {
            let element = if let Some(p) = point {
                self.automation.ElementFromPoint(p)
            } else {
                self.automation.GetFocusedElement()
            }
            .map_err(|_| BLOCKED)?;
            let kind = element.CurrentControlType().map_err(|_| BLOCKED)?;
            if !selected.accepts_process(element.CurrentProcessId().map_err(|_| BLOCKED)? as u32)
                || !element.CurrentIsEnabled().map_err(|_| BLOCKED)?.as_bool()
                || element.CurrentIsPassword().map_err(|_| BLOCKED)?.as_bool()
                || element.CurrentIsOffscreen().map_err(|_| BLOCKED)?.as_bool()
                || (point.is_none()
                    && !element
                        .CurrentHasKeyboardFocus()
                        .map_err(|_| BLOCKED)?
                        .as_bool())
                || (editing
                    && kind != UIA_EditControlTypeId
                    && (selected.target.browser || kind != UIA_DocumentControlTypeId))
            {
                return Err(BLOCKED.into());
            }
            if selected.internal.is_some() {
                let top = page_top(selected)?;
                let outside = if let Some(p) = point {
                    p.y < top
                } else {
                    element.CurrentBoundingRectangle().map_err(|_| BLOCKED)?.top < top
                };
                if outside {
                    return Err(BLOCKED.into());
                }
            }
            let id = element
                .CurrentAutomationId()
                .map_err(|_| BLOCKED)?
                .to_string();
            let name = element.CurrentClassName().map_err(|_| BLOCKED)?.to_string();
            if sensitive(&id) || sensitive(&name) || name.to_lowercase().contains("omnibox") {
                return Err(BLOCKED.into());
            }
            if selected.target.browser && !self.in_document(element) {
                return Err(BLOCKED.into());
            }
        }
        Ok(())
    }

    unsafe fn in_document(&self, mut node: IUIAutomationElement) -> bool {
        let Ok(walker) = self.automation.ControlViewWalker() else {
            return false;
        };
        for _ in 0..32 {
            if node
                .CurrentControlType()
                .is_ok_and(|t| t == UIA_DocumentControlTypeId)
            {
                return true;
            }
            let Ok(parent) = walker.GetParentElement(&node) else {
                return false;
            };
            node = parent;
        }
        false
    }

    pub(super) fn dispatch(
        &self,
        selected: &Selected,
        owner: isize,
        action: &WindowAction,
    ) -> Result<(), String> {
        let state = gui(selected)?;
        match action {
            WindowAction::Click { x, y } | WindowAction::Scroll { x, y, .. } => {
                let point = position(selected.rect, *x, *y).ok_or("坐标不在原图内。")?;
                self.check_control(selected, Some(point), false)?;
                selected.verify(owner)?;
                gui(selected)?;
                pointer(selected, point, action)
            }
            WindowAction::TypeText { text } => {
                if class(selected.hwnd).is_some_and(|c| c == "XLMAIN" || c == "KMainWindow")
                    && text.trim_start().starts_with(['=', '+', '-', '@'])
                {
                    return Err("请手动输入电子表格公式。".into());
                }
                check_receiver(selected, state.hwndFocus)?;
                self.check_control(selected, None, true)?;
                selected.verify(owner)?;
                for unit in text.encode_utf16() {
                    if gui(selected)?.hwndFocus != state.hwndFocus {
                        return Err(FOCUS.into());
                    }
                    post(
                        selected,
                        state.hwndFocus,
                        WM_CHAR,
                        WPARAM(unit as usize),
                        LPARAM(1),
                    )?;
                }
                Ok(())
            }
            WindowAction::Key { key } => {
                let code = key_code(key).ok_or(BLOCKED)?;
                self.check_control(selected, None, code == VK_BACK)?;
                selected.verify(owner)?;
                if gui(selected)?.hwndFocus != state.hwndFocus {
                    return Err(FOCUS.into());
                }
                let scan = unsafe { MapVirtualKeyW(code.0 as u32, MAPVK_VK_TO_VSC) };
                let extended = !matches!(code, VK_ESCAPE | VK_BACK | VK_TAB);
                let bits = 1 | (scan as isize) << 16 | (extended as isize) << 24;
                post(
                    selected,
                    state.hwndFocus,
                    WM_KEYDOWN,
                    WPARAM(code.0 as usize),
                    LPARAM(bits),
                )?;
                post(
                    selected,
                    state.hwndFocus,
                    WM_KEYUP,
                    WPARAM(code.0 as usize),
                    LPARAM(bits | 0xc0000000),
                )
            }
            WindowAction::Capture => Err(BLOCKED.into()),
        }
    }
}

fn post(
    selected: &Selected,
    target: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> Result<(), String> {
    check_receiver(selected, target)?;
    // SAFETY: only fixed scalar Win32 messages to an explicit, rechecked HWND.
    // Never use SendInput, global key events, or a system-wide mouse move.
    unsafe {
        if GetForegroundWindow() != selected.hwnd {
            return Err(FOCUS.into());
        }
        PostMessageW(Some(target), message, w, l)
            .map_err(|_| "目标应用拒绝了操作，请手动完成。".into())
    }
}

fn pointer(selected: &Selected, point: POINT, action: &WindowAction) -> Result<(), String> {
    let screen = packed(point)?;
    // SAFETY: verify hit-test, process, client bounds and actual topmost
    // target at this point. Never click title bars or through an overlay.
    unsafe {
        let mut hit = 0;
        if SendMessageTimeoutW(
            selected.hwnd,
            WM_NCHITTEST,
            WPARAM(0),
            screen,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            250,
            Some(&mut hit),
        )
        .0 == 0
            || hit != HTCLIENT as usize
        {
            return Err(BLOCKED.into());
        }
        let target = WindowFromPoint(point);
        check_receiver(selected, target)?;
        let mut local = point;
        let mut bounds = RECT::default();
        GetClientRect(target, &mut bounds).map_err(|_| FOCUS)?;
        if !ScreenToClient(target, &mut local).as_bool()
            || local.x < 0
            || local.y < 0
            || local.x >= bounds.right
            || local.y >= bounds.bottom
            || WindowFromPoint(point) != target
        {
            return Err(FOCUS.into());
        }
        if let WindowAction::Scroll { delta, .. } = action {
            post(selected, target, WM_MOUSEWHEEL, wheel(*delta), screen)
        } else {
            let client = packed(local)?;
            post(selected, target, WM_LBUTTONDOWN, WPARAM(1), client)?;
            post(selected, target, WM_LBUTTONUP, WPARAM(0), client)
        }
    }
}

#[cfg(test)]
mod coordinate_tests {
    use super::*;

    #[test]
    fn negative_monitor_coordinates_round_trip_without_wrapping() {
        let rect = RECT {
            left: -1920,
            top: -240,
            right: 0,
            bottom: 840,
        };
        for (x, y) in [(0, 0), (1919, 1079), (960, 540)] {
            let p = position(rect, x, y).unwrap();
            let raw = packed(p).unwrap().0;
            assert_eq!(
                (raw as i16 as i32, (raw >> 16) as i16 as i32),
                (x - 1920, y - 240)
            );
        }
        for (x, y) in [(-1, 0), (0, -1), (1920, 0), (0, 1080), (i32::MAX, i32::MIN)] {
            assert!(position(rect, x, y).is_none());
        }
        for x in [-32769, 32768, i32::MAX] {
            assert!(packed(POINT { x, y: 0 }).is_err());
            assert!(packed(POINT { x: 0, y: x }).is_err());
        }
    }

    #[test]
    fn wheel_preserves_direction_and_does_not_press_modifiers() {
        for amount in [-6, -1, 1, 6] {
            let raw = wheel(amount).0;
            assert_eq!(raw & 0xffff, 0);
            assert_eq!((raw >> 16) as i16 as i32, 120 * amount);
        }
    }
}
