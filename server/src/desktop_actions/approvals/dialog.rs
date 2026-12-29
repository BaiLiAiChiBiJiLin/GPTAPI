//! A native, owned Win32 modal with explicit labels and Cancel as the
//! default. A read-only scrolling edit holds untrusted action details;
//! those details cannot change the explanation, buttons or default choice.
use super::{Choice, Mode, Prompt};
use ::windows::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};
use std::ffi::c_void;

const ONCE: u16 = 1001;
const REMEMBER: u16 = 1002;
const CANCEL: u16 = 2;
const BUTTON: u16 = 0x80;
const EDIT: u16 = 0x81;
const STATIC: u16 = 0x82;

struct Labels {
    heading: &'static str,
    notice: String,
    primary: &'static str,
    category: bool,
}

fn labels(prompt: Prompt) -> Option<Labels> {
    Some(match prompt {
        Prompt::Single=>Labels{
            heading:"允许本次操作吗？",
            notice:"此操作需要单独批准。请核对目标和下方内容，仅在确认无误后继续。".into(),
            primary:"仅允许一次",category:false,
        },
        Prompt::Category(group)=>Labels{
            heading:"请求批准",
            notice:format!("同类操作包括{}。选择“本任务允许同类”后，仍需逐步点击，每次都会检查账号权限。切换任务、目录或模式后重新询问。",group.label()),
            primary:"仅允许一次",category:true,
        },
        Prompt::Enable(Mode::Auto)=>Labels{
            heading:"为本任务启用“代我批准”？",
            notice:"允许本次操作，后续可连续列目录、读取或预览项目文本、查询工具版本。每步复核账号权限。其余操作单独询问。".into(),
            primary:"启用代我批准",category:false,
        },
        Prompt::Enable(Mode::Full)=>Labels{
            heading:"为本任务启用“完全访问”？",
            notice:"本任务可免确认读取项目文本、列目录、查版本、列窗口、截取所选窗口、滚动和按方向键。截图和文本可能含隐私。连续执行时每步核验权限，其他操作单独询问。".into(),
            primary:"启用完全访问",category:false,
        },
        _=>return None,
    })
}

// A standard DLGTEMPLATE/DLGITEMTEMPLATE stream. Each item starts on a
// DWORD boundary. The font, captions and control text are UTF-16 strings.
struct Template(Vec<u16>);
impl Template {
    fn dword(&mut self, value: u32) {
        self.0.extend([value as u16, (value >> 16) as u16]);
    }
    fn text(&mut self, value: &str) {
        self.0.extend(value.encode_utf16().chain(Some(0)));
    }
    fn align(&mut self) {
        if !self.0.len().is_multiple_of(2) {
            self.0.push(0);
        }
    }
    fn control(&mut self, kind: u16, id: u16, style: u32, rect: [u16; 4], caption: &str) {
        self.align();
        self.dword(WS_CHILD.0 | WS_VISIBLE.0 | style);
        self.dword(0);
        self.0.extend(rect);
        self.0.extend([id, 0xffff, kind]);
        self.text(caption);
        self.0.push(0);
    }
    fn build(prompt: Prompt, detail: &str, home: &str) -> Option<Vec<u32>> {
        let labels = labels(prompt)?;
        let mut ui = Self(Vec::new());
        ui.dword(
            WS_POPUP.0
                | WS_CAPTION.0
                | WS_SYSMENU.0
                | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32,
        );
        ui.dword(0);
        ui.0.extend([if labels.category { 6 } else { 5 }, 0, 0, 332, 236, 0, 0]);
        ui.text("GPT-API  ·  本机操作审批");
        ui.0.push(9);
        ui.text("Microsoft YaHei UI");
        // First tab stop, default button, Escape and Close all cancel.
        ui.control(
            BUTTON,
            CANCEL,
            WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
            [254, 205, 66, 20],
            "取消",
        );
        ui.control(STATIC, 1101, 0, [12, 10, 308, 16], labels.heading);
        ui.control(STATIC, 1102, 0, [12, 28, 308, 51], &labels.notice);
        let body = format!(
            "来源  {home}\r\n\r\n{}",
            detail.replace("\r\n", "\n").replace('\n', "\r\n")
        );
        ui.control(
            EDIT,
            1103,
            WS_TABSTOP.0
                | WS_BORDER.0
                | WS_VSCROLL.0
                | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
            [12, 81, 308, 114],
            &body,
        );
        let remember = matches!(prompt, Prompt::Enable(_));
        ui.control(
            BUTTON,
            if remember { REMEMBER } else { ONCE },
            WS_TABSTOP.0,
            [if labels.category { 50 } else { 150 }, 205, 96, 20],
            labels.primary,
        );
        if labels.category {
            ui.control(
                BUTTON,
                REMEMBER,
                WS_TABSTOP.0,
                [152, 205, 96, 20],
                "本任务允许同类",
            );
        }
        ui.align();
        Some(
            ui.0.as_chunks::<2>()
                .0
                .iter()
                .map(|[lo, hi]| u32::from(*lo) | (u32::from(*hi) << 16))
                .collect(),
        )
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, _: LPARAM) -> isize {
    let result = match message {
        WM_INITDIALOG => return 1,
        WM_CLOSE => CANCEL,
        WM_COMMAND if w.0 >> 16 == 0 => match w.0 as u16 {
            id @ (ONCE | REMEMBER | CANCEL) => id,
            _ => return 0,
        },
        _ => return 0,
    };
    // SAFETY: hwnd belongs to this active modal. No borrowed data escapes.
    unsafe {
        let _ = EndDialog(hwnd, result as isize);
    }
    1
}

pub(super) fn confirm(
    owner: isize,
    prompt: Prompt,
    detail: &str,
    home: &str,
) -> Result<Choice, String> {
    const FAILURE: &str = "无法打开本机审批窗口，未执行操作。";
    if owner == 0 || detail.contains('\0') || home.contains('\0') {
        return Err(FAILURE.into());
    }
    let template = Template::build(prompt, detail, home).ok_or(FAILURE)?;
    // SAFETY: template is DWORD-aligned and remains live throughout the
    // synchronous modal. The owner is the trusted top-level workspace HWND.
    let result = unsafe {
        let module = GetModuleHandleW(None).map_err(|_| FAILURE)?;
        DialogBoxIndirectParamW(
            Some(HINSTANCE(module.0)),
            template.as_ptr().cast(),
            Some(HWND(owner as *mut c_void)),
            Some(procedure),
            LPARAM(0),
        )
    };
    match result {
        -1 | 0 => Err(FAILURE.into()),
        value if value == ONCE as isize => Ok(Choice::Once),
        value if value == REMEMBER as isize => Ok(Choice::Remember),
        _ => Ok(Choice::Cancel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_actions::approvals::Group;

    #[test]
    #[ignore = "creates only a hidden native dialog owned by this test process"]
    fn hidden_approval_dialog_layout() -> ::windows::core::Result<()> {
        use ::windows::Win32::Foundation::RECT;
        for prompt in [
            Prompt::Single,
            Prompt::Category(Group::Versions),
            Prompt::Enable(Mode::Auto),
            Prompt::Enable(Mode::Full),
        ] {
            let template =
                Template::build(prompt, "示例操作\n仅检查本机界面", "https://team.invalid/")
                    .unwrap();
            // SAFETY: create an invisible modeless copy of the modal template.
            // No user interaction, other applications or action dispatch.
            unsafe {
                let instance = HINSTANCE(GetModuleHandleW(None)?.0);
                let dialog = CreateDialogIndirectParamW(
                    Some(instance),
                    template.as_ptr().cast(),
                    None,
                    Some(procedure),
                    LPARAM(0),
                )?;
                assert!(!IsWindowVisible(dialog).as_bool());
                let position = |id: i32| -> ::windows::core::Result<RECT> {
                    let control = GetDlgItem(Some(dialog), id)?;
                    assert!(GetWindowTextLengthW(control) > 0);
                    let mut rect = RECT::default();
                    GetWindowRect(control, &mut rect)?;
                    Ok(rect)
                };
                let cancel = position(CANCEL as i32)?;
                assert!(position(1101)?.bottom < position(1102)?.top);
                assert!(position(1102)?.bottom < position(1103)?.top);
                assert!(position(1103)?.bottom < cancel.top);
                if matches!(prompt, Prompt::Single | Prompt::Category(_)) {
                    assert!(position(ONCE as i32)?.right < cancel.left);
                }
                if !matches!(prompt, Prompt::Single) {
                    assert!(position(REMEMBER as i32)?.right < cancel.left);
                }
                DestroyWindow(dialog)?;
            }
        }
        Ok(())
    }

    #[test]
    fn templates_are_aligned_and_only_low_risk_categories_offer_remember() {
        for prompt in [
            Prompt::Single,
            Prompt::Category(Group::Read),
            Prompt::Enable(Mode::Auto),
            Prompt::Enable(Mode::Full),
        ] {
            let template =
                Template::build(prompt, "文件 123\n内容 abc", "https://team.invalid/").unwrap();
            let words = template
                .iter()
                .flat_map(|v| [*v as u16, (*v >> 16) as u16])
                .collect::<Vec<_>>();
            let count = words[4] as usize;
            assert_eq!(
                count,
                if matches!(prompt, Prompt::Category(_)) {
                    6
                } else {
                    5
                }
            );
            let mut index = 11;
            let skip = |mut i: usize| {
                while words[i] != 0 {
                    i += 1;
                }
                i + 1
            };
            index = skip(index);
            index = skip(index + 1);
            let mut buttons = Vec::new();
            for _ in 0..count {
                index += index % 2;
                let id = words[index + 8];
                assert_eq!(words[index + 9], 0xffff);
                if words[index + 10] == BUTTON {
                    buttons.push(id);
                }
                index = skip(index + 11);
                assert_eq!(words[index], 0);
                index += 1;
            }
            assert_eq!(buttons[0], CANCEL);
            assert_eq!(buttons.contains(&REMEMBER), prompt != Prompt::Single);
            assert_eq!(index + index % 2, words.len());
        }
        assert!(Template::build(Prompt::Approved, "", "").is_none());
    }
}
