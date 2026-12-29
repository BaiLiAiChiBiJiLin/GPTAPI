//! Single, locally confirmed actions against one ordinary top-level window.
//! Never install hooks, inject global input, read the clipboard, run commands,
//! or copy the desktop framebuffer. No action follows a window to another app.
mod capture;
mod interaction;
#[cfg(test)]
mod tests;

use ::windows::{
    core::{BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, RECT},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Security::{GetTokenInformation, TokenElevation, TokenUIAccess, TOKEN_QUERY},
        System::Threading::{
            GetProcessTimes, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
            PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use uuid::Uuid;

const CHANGED: &str = "窗口或标题已变化，请刷新列表并重新选择。";
const FOCUS: &str = "无法安全聚焦目标，请关闭弹窗，确保窗口可用后重新选择。";
const BLOCKED: &str = "目标可能是敏感区域或无法安全识别，请手动操作。";
const READY: &str = "请松开鼠标和键盘上的组合键后重试。";

#[derive(Serialize)]
pub(super) struct Target {
    pub id: String,
    pub title: String,
    pub browser: bool,
}

#[derive(Deserialize, Serialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum WindowAction {
    #[serde(deserialize_with = "empty_capture")]
    Capture,
    Click {
        x: i32,
        y: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        delta: i32,
    },
    TypeText {
        text: String,
    },
    Key {
        key: String,
    },
}

// Internally tagged unit variants otherwise silently discard unknown fields.
fn empty_capture<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    Empty::deserialize(deserializer).map(|_| ())
}

struct Selected {
    target: Target,
    hwnd: HWND,
    pid: u32,
    rect: RECT,
    internal: Option<Uuid>,
}

// Only the separate top-level browser created by the host can opt in.
// A fresh generation invalidates stale actions even if Windows reuses HWND.
static INTERNAL: Mutex<Option<(isize, Uuid)>> = Mutex::new(None);

#[cfg(feature = "team-desktop")]
pub(super) fn set_internal(hwnd: isize) {
    let Ok(mut slot) = INTERNAL.lock() else {
        return;
    };
    *slot = None;
    let window = HWND(hwnd as *mut c_void);
    let mut pid = 0;
    // SAFETY: check the actual root and process, never a title supplied by JS.
    unsafe {
        if !window.is_invalid()
            && GetWindowThreadProcessId(window, Some(&mut pid)) != 0
            && pid == std::process::id()
            && GetAncestor(window, GA_ROOT) == window
        {
            *slot = Some((hwnd, Uuid::new_v4()));
        }
    }
}

fn registered(hwnd: HWND) -> Option<Uuid> {
    let (handle, generation) = (*INTERNAL.lock().ok()?)?;
    (handle == hwnd.0 as isize).then_some(generation)
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: created only by successful OpenProcess/OpenProcessToken.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn image_name(process: &Handle) -> Option<String> {
    let mut name = [0u16; 1024];
    let mut len = name.len() as u32;
    // SAFETY: bounded output from a query-only process handle.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    Some(
        String::from_utf16(&name[..len as usize])
            .ok()?
            .to_lowercase(),
    )
}

fn webview_process(pid: u32) -> bool {
    // SAFETY: only an image-name query, no process memory or token access.
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .ok()
        .and_then(|handle| image_name(&Handle(handle)))
        .is_some_and(|name| {
            name.contains(r"\microsoft\edgewebview\application\")
                && name.ends_with(r"\msedgewebview2.exe")
        })
}

fn process(pid: u32) -> Option<(String, u64)> {
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    // SAFETY: query-only handles. All output buffers have their documented
    // lengths and remain valid until the calls return.
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut token = HANDLE::default();
        OpenProcessToken(process.0, TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        for info in [TokenElevation, TokenUIAccess] {
            let mut value = 0u32;
            let mut length = 0;
            GetTokenInformation(
                token.0,
                info,
                Some((&mut value as *mut u32).cast()),
                4,
                &mut length,
            )
            .ok()?;
            if length != 4 || value != 0 {
                return None;
            }
        }
        let path = image_name(&process)?;
        let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
        GetProcessTimes(process.0, &mut created, &mut exit, &mut kernel, &mut user).ok()?;
        let ticks = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
        Some((path, ticks))
    }
}

// Allow specific document apps and browser families. A generic Chromium
// class alone also matches terminals, editors with shells and WebView hosts.
fn category(path: &str, class: &str) -> Option<bool> {
    let exe = path.rsplit('\\').next()?;
    match (exe, class) {
        ("chrome.exe", "Chrome_WidgetWin_1")
            if path.ends_with(r"\google\chrome\application\chrome.exe") =>
        {
            Some(true)
        }
        ("msedge.exe", "Chrome_WidgetWin_1")
            if path.ends_with(r"\microsoft\edge\application\msedge.exe") =>
        {
            Some(true)
        }
        ("notepad.exe", "Notepad")
        | ("mspaint.exe", "MSPaintApp" | "WinUIDesktopWin32WindowClass")
        | ("winword.exe", "OpusApp")
        | ("excel.exe", "XLMAIN")
        | ("powerpnt.exe", "PPTFrameClass")
        | (
            "wps.exe" | "et.exe" | "wpp.exe",
            "KMainWindow" | "OpusApp" | "XLMAIN" | "PPTFrameClass",
        ) => Some(false),
        _ => None,
    }
}

fn sensitive(label: &str) -> bool {
    let label = label.to_lowercase();
    [
        "登录",
        "登陆",
        "密码",
        "密钥",
        "支付",
        "验证码",
        "身份验证",
        "验证身份",
        "安全提示",
        "安全警告",
        "证书",
        "管理面板",
        "开发人员工具",
        "开发者工具",
        "终端",
        "命令提示符",
        "远程桌面",
        "宏编辑",
        "gpt-api",
        "devtools",
        "developer tools",
        "password",
        "passkey",
        "log in",
        "login",
        "sign in",
        "signin",
        "authentication",
        "verification",
        "security warning",
        "api key",
        "api-key",
        "payment",
        "checkout",
        "wallet",
        "powershell",
        "terminal",
        "shell",
        "remote desktop",
        "vnc",
        "visual basic",
        "macro editor",
        "javascript:",
        "chrome://",
        "edge://",
    ]
    .iter()
    .any(|term| label.contains(term))
}

fn class(hwnd: HWND) -> Option<String> {
    let mut data = [0u16; 256];
    // SAFETY: bounded output buffer.
    let count = unsafe { GetClassNameW(hwnd, &mut data) };
    if count <= 0 || count as usize >= data.len() - 1 {
        return None;
    }
    String::from_utf16(&data[..count as usize]).ok()
}

fn dimensions(rect: RECT) -> Option<(u32, u32)> {
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    if !(32..=8192).contains(&width)
        || !(32..=8192).contains(&height)
        || width * height > 12_000_000
    {
        return None;
    }
    Some((width as u32, height as u32))
}

fn safe_text_char(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn identifier(
    owner: isize,
    hwnd: isize,
    process: (u32, u32, u64),
    path: &str,
    class: &str,
    title: &str,
    size: (u32, u32),
) -> String {
    static NONCE: OnceLock<Uuid> = OnceLock::new();
    let nonce = NONCE.get_or_init(Uuid::new_v4);
    let bytes = serde_json::to_vec(&(owner, hwnd, process, path, class, title, size)).unwrap();
    let hash = Sha256::new()
        .chain_update(nonce.as_bytes())
        .chain_update(bytes);
    hex::encode(hash.finalize())
}

fn inspect(owner: isize, hwnd: HWND) -> Option<Selected> {
    if owner == 0 || hwnd.is_invalid() || hwnd.0 as isize == owner {
        return None;
    }
    let mut pid = 0;
    let mut rect = RECT::default();
    // SAFETY: these calls only inspect a live HWND and write bounded data.
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let internal = if pid == std::process::id() {
            let mut owner_pid = 0;
            GetWindowThreadProcessId(HWND(owner as *mut c_void), Some(&mut owner_pid));
            #[cfg(feature = "team-desktop")]
            let expected_owner = crate::desktop_engine::ui_pid();
            #[cfg(not(feature = "team-desktop"))]
            let expected_owner = pid;
            if owner_pid != expected_owner {
                return None;
            }
            Some(registered(hwnd)?)
        } else {
            None
        };
        if tid == 0
            || pid == 0
            || !IsWindowVisible(hwnd).as_bool()
            || !IsWindowEnabled(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || IsHungAppWindow(hwnd).as_bool()
            || GetAncestor(hwnd, GA_ROOT) != hwnd
            || GetWindow(hwnd, GW_OWNER).is_ok()
            || GetLastActivePopup(hwnd) != hwnd
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0)
                != 0
        {
            return None;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).ok()?;
        let mut affinity = 0;
        if cloaked != 0
            || (GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != WDA_NONE.0)
        {
            return None;
        }
        let class = class(hwnd)?;
        let (path, created, browser) = if let Some(generation) = internal {
            (generation.to_string(), 0, true)
        } else {
            let (path, created) = process(pid)?;
            let browser = category(&path, &class)?;
            (path, created, browser)
        };
        let mut buffer = [0; 513];
        let count = GetWindowTextW(hwnd, &mut buffer);
        if !(1..512).contains(&count) {
            return None;
        }
        let title = String::from_utf16(&buffer[..count as usize]).ok()?;
        let label = if internal.is_some() {
            title.replace("GPT-API", "")
        } else {
            title.clone()
        };
        if title.trim().is_empty() || !title.chars().all(safe_text_char) || sensitive(&label) {
            return None;
        }
        GetWindowRect(hwnd, &mut rect).ok()?;
        let size = dimensions(rect)?;
        let id = identifier(
            owner,
            hwnd.0 as isize,
            (pid, tid, created),
            &path,
            &class,
            &title,
            size,
        );
        Some(Selected {
            target: Target { id, title, browser },
            hwnd,
            pid,
            rect,
            internal,
        })
    }
}

fn available(owner: isize) -> Result<impl Iterator<Item = Selected>, String> {
    unsafe extern "system" fn collect(hwnd: HWND, context: LPARAM) -> BOOL {
        // SAFETY: EnumWindows calls this synchronously on the caller's thread.
        let list = unsafe { &mut *(context.0 as *mut Vec<HWND>) };
        if list.len() < 4096 {
            list.push(hwnd);
        }
        BOOL(1)
    }
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: handles remains live and exclusively borrowed for enumeration.
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM((&mut handles as *mut Vec<HWND>) as isize),
        )
    }
    .map_err(|_| "无法枚举应用窗口。")?;
    Ok(handles
        .into_iter()
        .filter_map(move |hwnd| inspect(owner, hwnd)))
}

pub(super) fn list(owner: isize) -> Result<Vec<Target>, String> {
    Ok(available(owner)?
        .take(100)
        .map(|window| window.target)
        .collect())
}

impl Selected {
    fn accepts_process(&self, pid: u32) -> bool {
        match self.internal {
            Some(generation) => {
                registered(self.hwnd) == Some(generation)
                    && (pid == self.pid || webview_process(pid))
            }
            None => pid == self.pid,
        }
    }

    fn verify(&self, owner: isize) -> Result<(), String> {
        if !inspect(owner, self.hwnd)
            .is_some_and(|w| w.target.id == self.target.id && w.rect == self.rect)
        {
            return Err(CHANGED.into());
        }
        // SAFETY: reads current foreground only.
        if unsafe { GetForegroundWindow() } != self.hwnd {
            return Err(FOCUS.into());
        }
        Ok(())
    }

    fn foreground(&self, owner: isize) -> Result<(), String> {
        // No focus-stealing workaround. If the user switched to some third
        // app after confirming, cancel instead of interrupting their work.
        unsafe {
            let current = GetForegroundWindow();
            if current != self.hwnd {
                if current != HWND(owner as *mut c_void)
                    || !SetForegroundWindow(self.hwnd).as_bool()
                {
                    return Err(FOCUS.into());
                }
                let until = Instant::now() + Duration::from_millis(450);
                while GetForegroundWindow() != self.hwnd && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        self.verify(owner)
    }
}

pub(super) fn perform(
    owner: isize,
    id: &str,
    browser: bool,
    action: &WindowAction,
) -> Result<Value, String> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CHANGED.into());
    }
    interaction::validate(action)?;
    let selected = available(owner)?
        .find(|w| w.target.id == id && w.target.browser == browser)
        .ok_or(CHANGED)?;
    perform_selected(owner, selected, action)
}

fn perform_selected(
    owner: isize,
    selected: Selected,
    action: &WindowAction,
) -> Result<Value, String> {
    selected.foreground(owner)?;
    let ui = interaction::Accessibility::connect()?;
    ui.check_window(&selected)?;
    selected.verify(owner)?;
    if matches!(action, WindowAction::Capture) {
        let visible = ui.page_area(&selected)?;
        selected.verify(owner)?;
        let screenshot = capture::window(&selected, visible)?;
        ui.check_window(&selected)?;
        if ui.page_area(&selected)? != visible {
            return Err(CHANGED.into());
        }
        selected.verify(owner)?;
        return Ok(screenshot);
    }
    ui.dispatch(&selected, owner, action)?;
    Ok(json!({"message":"已向选定窗口发送操作，请查看窗口或重新截图确认结果。"}))
}
