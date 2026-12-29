use super::*;

#[test]
fn only_standard_browsers_and_recognized_document_classes_are_offered() {
    let chrome = r"c:\program files\google\chrome\application\chrome.exe";
    let edge = r"c:\program files (x86)\microsoft\edge\application\msedge.exe";
    assert_eq!(category(chrome, "Chrome_WidgetWin_1"), Some(true));
    assert_eq!(category(edge, "Chrome_WidgetWin_1"), Some(true));
    assert_eq!(category(r"c:\windows\notepad.exe", "Notepad"), Some(false));
    for (path, class) in [
        (chrome, "#32770"),
        (edge, "Chrome_WidgetWin_2"),
        (r"c:\temp\chrome.exe", "Chrome_WidgetWin_1"),
        ("cmd.exe", "ConsoleWindowClass"),
        ("powershell.exe", "Notepad"),
        ("WindowsTerminal.exe", "CASCADIA_HOSTING_WINDOW_CLASS"),
        ("msedgewebview2.exe", "Chrome_WidgetWin_1"),
        ("GPT-API.exe", "Notepad"),
        ("code.exe", "Chrome_WidgetWin_1"),
        ("consent.exe", "#32770"),
    ] {
        assert_eq!(category(path, class), None);
    }
    for label in [
        "请登录",
        "Windows 安全警告",
        "Change Password",
        "Payment",
        "DevTools",
        "网页终端",
        "GPT-API",
    ] {
        assert!(sensitive(label), "{label}");
    }
}

#[test]
fn identity_changes_with_process_window_owner_document_and_size() {
    let make = |owner, hwnd, ticks, title, width| {
        identifier(
            owner,
            hwnd,
            (10, 20, ticks),
            "app.exe",
            "Window",
            title,
            (width, 600),
        )
    };
    let id = make(1, 2, 3, "document", 800);
    assert_eq!(id.len(), 64);
    assert_eq!(id, make(1, 2, 3, "document", 800));
    for other in [
        make(4, 2, 3, "document", 800),
        make(1, 4, 3, "document", 800),
        make(1, 2, 4, "document", 800),
        make(1, 2, 3, "other", 800),
        make(1, 2, 3, "document", 801),
    ] {
        assert_ne!(id, other);
    }
}

#[test]
fn reject_global_shortcuts_and_invisible_text() {
    assert!(matches!(
        serde_json::from_str::<WindowAction>(r#"{"type":"capture"}"#),
        Ok(WindowAction::Capture)
    ));
    let key = |key: &str| WindowAction::Key { key: key.into() };
    for value in [
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "page_up",
        "page_down",
        "escape",
        "tab",
        "backspace",
    ] {
        assert!(interaction::validate(&key(value)).is_ok());
    }
    for value in [
        "enter", "ctrl+v", "alt+f4", "win+r", "delete", "F12", "return", "ctrl+l", "",
    ] {
        assert!(interaction::validate(&key(value)).is_err());
    }
    let text = |text: &str| WindowAction::TypeText { text: text.into() };
    assert!(interaction::validate(&text(&"文".repeat(500))).is_ok());
    for value in [
        "",
        " ",
        "a\nb",
        "a\rb",
        "a\tb",
        "a\0b",
        "x\u{202e}y",
        &"x".repeat(501),
    ] {
        assert!(interaction::validate(&text(value)).is_err());
    }
    for delta in [i32::MIN, -7, 0, 7, i32::MAX] {
        assert!(interaction::validate(&WindowAction::Scroll { x: 0, y: 0, delta }).is_err());
    }
    for data in [
        r#"{"type":"run","command":"dir"}"#,
        r#"{"type":"click","x":0,"y":0,"hwnd":1}"#,
        r#"{"type":"capture","all":true}"#,
        r#"{"type":"upload","path":"test"}"#,
    ] {
        assert!(
            serde_json::from_str::<WindowAction>(data).is_err(),
            "{data}"
        );
    }
}

#[test]
fn reject_oversized_or_wrapping_rectangles() {
    let make = |left, right, bottom| RECT {
        left,
        top: 0,
        right,
        bottom,
    };
    assert_eq!(dimensions(make(-1920, 0, 1080)), Some((1920, 1080)));
    for rect in [
        make(0, 0, 0),
        make(i32::MIN, i32::MAX, 100),
        make(0, 8192, 8192),
        make(0, 200, 1),
    ] {
        assert_eq!(dimensions(rect), None);
    }
}

#[cfg(feature = "team-desktop")]
#[test]
#[ignore = "requires a Windows foreground desktop and WebView2, uses only the test's two child views"]
fn isolated_internal_browser() -> anyhow::Result<()> {
    use tao::{
        event::Event,
        event_loop::{ControlFlow, EventLoopBuilder},
        platform::{
            run_return::EventLoopExtRunReturn,
            windows::{EventLoopBuilderExtWindows, WindowExtWindows},
        },
        window::WindowBuilder,
    };
    use wry::{
        dpi::{LogicalPosition, LogicalSize},
        WebContext, WebViewBuilder,
    };
    enum Status {
        Page(String),
        Finished(Result<(), String>),
    }

    let temp = tempfile::tempdir()?;
    let mut events = EventLoopBuilder::<Status>::with_user_event()
        .with_any_thread(true)
        .build();
    let owner = WindowBuilder::new()
        .with_visible(false)
        .with_title("GPT-API • 离线测试")
        .with_inner_size(LogicalSize::new(180., 90.))
        .build(&events)?;
    let browser = WindowBuilder::new()
        .with_title("GPT-API • 离线窗口测试")
        .with_visible(false)
        .with_inner_size(LogicalSize::new(480., 300.))
        .build(&events)?;
    let mut toolbar = WebContext::new(Some(temp.path().join("toolbar")));
    let mut content = WebContext::new(Some(temp.path().join("page")));
    let _toolbar = WebViewBuilder::new_with_web_context(&mut toolbar)
        .with_bounds(wry::Rect {
            position: LogicalPosition::new(0., 0.).into(),
            size: LogicalSize::new(480., 48.).into(),
        })
        .with_html("<body style='background:#2b455d;color:white'>GPT-API / Offline test</body>")
        .with_focused(false)
        .build_as_child(&browser)?;
    let from_page = events.create_proxy();
    let page = WebViewBuilder::new_with_web_context(&mut content)
        .with_bounds(wry::Rect{position:LogicalPosition::new(0.,48.).into(),size:LogicalSize::new(480.,252.).into()})
        .with_html(r##"<!doctype html><html lang="zh-CN"><meta charset="utf-8">
            <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'">
            <body style="margin:0;background:#00aabb;height:1200px">
            <input id="area" autocomplete="off" style="width:420px;height:90px" placeholder="仅测试此窗口">
            <script>
              area.onclick=()=>window.ipc.postMessage('clicked')
              area.oninput=()=>{if(area.value==='abc')window.ipc.postMessage('typed')}
              area.onkeydown=e=>{if(e.key==='ArrowLeft')window.ipc.postMessage('key')}
              addEventListener('scroll',()=>{
                window.ipc.postMessage('scrolled')
                const protectedField=document.createElement('input')
                protectedField.type='password'
                protectedField.style='position:fixed;top:100px'
                document.body.appendChild(protectedField)
              },{once:true})
              addEventListener('load',()=>window.ipc.postMessage('ready'))
            </script></body></html>"##)
        .with_ipc_handler(move |request| {let _ = from_page.send_event(Status::Page(request.into_body()));})
        .build_as_child(&browser)?;
    let top = browser.hwnd();
    let root = owner.hwnd();
    set_internal(top);
    owner.set_visible(true);
    browser.set_visible(true);
    browser.set_focus();
    let start = events.create_proxy();
    let mut outcome = None;
    let mut replies = Vec::new();
    let mut running = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    events.run_return(|event, _, flow| {
        if let Event::WindowEvent {
            window_id,
            event: tao::event::WindowEvent::Focused(true),
            ..
        } = &event
        {
            if *window_id == browser.id() {
                let _ = page.focus();
            }
        }
        if let Event::UserEvent(status) = event {
            match status {
                Status::Page(code) if code == "ready" && !running => {
                    running = true;
                    let sender = start.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(450));
                        let _ = sender.send_event(Status::Finished(exercise_internal(root, top)));
                    });
                }
                Status::Page(code) => replies.push(code),
                Status::Finished(result) => outcome = Some(result),
            }
        }
        *flow = if outcome.is_some() || Instant::now() >= deadline {
            ControlFlow::Exit
        } else {
            ControlFlow::WaitUntil(deadline)
        };
    });
    set_internal(0);
    assert!(registered(HWND(top as *mut c_void)).is_none());
    println!("Internal browser result {outcome:?}; test page events {replies:?}");
    assert_eq!(outcome, Some(Ok(())));
    for expected in ["clicked", "typed", "key", "scrolled"] {
        assert!(replies.iter().any(|event| event == expected), "{expected}");
    }
    Ok(())
}

#[cfg(feature = "team-desktop")]
fn exercise_internal(owner: isize, internal: isize) -> Result<(), String> {
    use ::windows::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};
    use base64::{engine::general_purpose::STANDARD, Engine};
    let hwnd = HWND(internal as *mut c_void);
    // Do not enumerate other windows or allow the test to activate one.
    let selected = inspect(owner, hwnd).ok_or("test browser was not recognized")?;
    if inspect(internal, hwnd).is_some() || selected.internal.is_none() || !selected.target.browser
    {
        return Err("owner isolation".into());
    }
    let mut origin = POINT::default();
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return Err("test window not ready".into());
    }
    let x = origin.x - selected.rect.left + 100;
    let top = origin.y - selected.rect.top;
    let y = top + 110;
    let run = |action: WindowAction| {
        // Simulate returning from the native confirmation to the app before
        // refocusing the browser. Both windows belong to this test process.
        let parent = HWND(owner as *mut c_void);
        if !unsafe { SetForegroundWindow(parent) }.as_bool() {
            return Err("could not activate test owner".into());
        }
        std::thread::sleep(Duration::from_millis(65));
        if unsafe { GetForegroundWindow() } != parent {
            return Err("test owner unfocused".into());
        }
        let current = inspect(owner, hwnd).ok_or("test window changed")?;
        if current.target.id != selected.target.id {
            return Err("stale test window".into());
        }
        perform_selected(owner, current, &action).map_err(|error| format!("{action:?} {error}"))
    };
    let result = run(WindowAction::Capture)?;
    let raw = result["image"]
        .as_str()
        .and_then(|s| s.strip_prefix("data:image/png;base64,"))
        .ok_or("missing image")?;
    let png = STANDARD.decode(raw).map_err(|_| "invalid image")?;
    let mut reader = png::Decoder::new(png.as_slice())
        .read_info()
        .map_err(|_| "invalid png")?;
    let mut bytes = vec![0; reader.output_buffer_size()];
    reader
        .next_frame(&mut bytes)
        .map_err(|_| "missing png content")?;
    if !bytes.as_chunks::<3>().0.contains(&[0, 170, 187]) {
        return Err("empty WebView surface".into());
    }
    if bytes.as_chunks::<3>().0.contains(&[43, 69, 93]) {
        return Err("toolbar visible in screenshot".into());
    }
    if run(WindowAction::Click { x, y: top + 18 }).is_ok() {
        return Err("toolbar reachable".into());
    }
    run(WindowAction::Click { x, y })?;
    std::thread::sleep(Duration::from_millis(180));
    run(WindowAction::TypeText { text: "abc".into() })?;
    std::thread::sleep(Duration::from_millis(180));
    run(WindowAction::Key { key: "left".into() })?;
    std::thread::sleep(Duration::from_millis(150));
    run(WindowAction::Scroll {
        x,
        y: top + 200,
        delta: -2,
    })?;
    std::thread::sleep(Duration::from_millis(450));
    let denied = run(WindowAction::Capture)
        .err()
        .ok_or("password field not protected")?;
    if !denied.contains("密码控件") {
        return Err(denied);
    }
    Ok(())
}
