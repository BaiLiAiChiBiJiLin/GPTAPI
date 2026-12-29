//! Native, private stdin/stdout transport. No web listener or page bridge.
//! Only the explicitly requested browser window may construct a WebView.
use crate::{
    desktop_actions::Actions,
    desktop_browser::{Browser, Message},
};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::sync::OnceLock;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::run_return::EventLoopExtRunReturn,
};

// The Rust tool window and the WPF owner have distinct process IDs. Bind
// the owner once at engine startup, never take a process ID from a step.
static UI_PROCESS: OnceLock<u32> = OnceLock::new();
pub(crate) fn ui_pid() -> u32 {
    UI_PROCESS.get().copied().unwrap_or_else(std::process::id)
}
fn owner_active(handle: isize) -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};
    let mut pid = 0;
    // SAFETY: Win32 only queries the provided handle and writes the PID.
    let thread = unsafe { GetWindowThreadProcessId(HWND(handle as *mut _), Some(&mut pid)) };
    thread != 0 && pid != 0 && pid == ui_pid()
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    owner: isize,
    #[serde(default)]
    data: String,
}

fn execute(
    line: &str,
    home: &str,
    actions: &Actions,
    live: &AtomicBool,
    browser: &mut crate::desktop_actions::Browser<'_>,
) -> Result<Value, String> {
    let req: Request =
        serde_json::from_str(line.trim_start_matches('\u{feff}')).map_err(|_| "本机请求无效。")?;
    let version = option_env!("GPT_API_MSI_VERSION").unwrap_or("0.0.0");
    match req.op.as_str() {
        "version" => Ok(json!({"version":version,"origin":home.trim_end_matches('/')})),
        "repo" | "check" => crate::desktop_updates::check(&req.data, req.op == "check"),
        "prepare" if req.data.len() < 400 * 1024 => Actions::prepare(&req.data),
        "action"
            if req.data.len() < 400 * 1024
                && uuid::Uuid::parse_str(&req.id).is_ok()
                && owner_active(req.owner) =>
        {
            Ok(actions.dispatch(
                req.owner,
                home,
                &req.id,
                &req.data,
                || live.load(Ordering::Acquire) && owner_active(req.owner),
                browser,
            ))
        }
        "clear" | "logout" | "resetApprovals" => {
            Ok(actions.dispatch(0, home, "", &req.op, || true, browser))
        }
        _ => Err("不支持的本机请求。".into()),
    }
}
pub(crate) fn launch(origin: String) -> anyhow::Result<()> {
    let pid = std::env::args()
        .nth(2)
        .and_then(|p| p.parse::<u32>().ok())
        .filter(|n| *n != 0)
        .ok_or_else(|| anyhow::anyhow!("missing desktop owner"))?;
    let _ = UI_PROCESS.set(pid);
    let home = format!("{origin}/");
    let dir = directories::BaseDirs::new()
        .ok_or_else(|| anyhow::anyhow!("user profile"))?
        .data_local_dir()
        .join("Baili");
    let mut events = EventLoopBuilder::<Message>::with_user_event().build();
    let tx = events.create_proxy();
    let pipe = tx.clone();
    let live = Arc::new(AtomicBool::new(true));
    let connected = live.clone();
    std::thread::spawn(move || {
        let mut reader = std::io::stdin().lock();
        loop {
            let mut line = String::new();
            if reader
                .by_ref()
                .take(1024 * 1024)
                .read_line(&mut line)
                .is_err()
                || !line.ends_with('\n')
            {
                break;
            }
            if pipe.send_event(Message::Pipe(line)).is_err() {
                break;
            }
        }
        connected.store(false, Ordering::Release);
        let _ = pipe.send_event(Message::Quit);
    });
    let mut browser: Option<Browser> = None;
    let actions = Actions::default();
    events.run_return(|event, target, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Message::Quit) => *flow = ControlFlow::Exit,
            Event::UserEvent(Message::Pipe(raw)) => {
                let reply = execute(&raw, &home, &actions, &live, &mut |open| {
                    Browser::show(&mut browser, open, target, &tx, &dir, &origin)
                })
                .unwrap_or_else(|e| json!({"error":e}));
                let mut out = std::io::stdout().lock();
                if writeln!(out, "{reply}").is_err() || out.flush().is_err() {
                    *flow = ControlFlow::Exit
                }
            }
            Event::UserEvent(Message::Browser(id, command)) => {
                if let Some(b) = browser.as_ref().filter(|b| b.id() == id) {
                    b.handle(command)
                }
            }
            Event::WindowEvent {
                window_id, event, ..
            } if browser.as_ref().is_some_and(|b| b.id() == window_id) => match event {
                WindowEvent::CloseRequested => browser = None,
                WindowEvent::Focused(true) => {
                    if let Some(b) = &browser {
                        b.focus_page()
                    }
                }
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(b) = &browser {
                        b.resize()
                    }
                }
                _ => (),
            },
            _ => (),
        }
    });
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn send(v: Value) -> Result<Value, String> {
        execute(
            &v.to_string(),
            "https://team.invalid/",
            &Actions::default(),
            &AtomicBool::new(true),
            &mut |_| panic!(),
        )
    }
    #[test]
    fn preparation_is_offline_and_binds_the_exact_local_operation() {
        let id = uuid::Uuid::new_v4().to_string();
        let prep = |mode: &str, action: &str| {
            send(
                json!({"op":"prepare","data":json!({"proof":"0".repeat(64),"instance":id,"user":id,"task":id,"action":action,"mode":mode,"revision":1}).to_string()}),
            )
        };
        let read = r#"{"kind":"project","action":{"type":"read","path":"项目/说明.txt"}}"#;
        let ask = prep("ask", read).unwrap();
        assert_eq!(ask["operations"], json!(["files"]));
        assert_ne!(
            ask["action_hash"],
            prep("auto", read).unwrap()["action_hash"]
        );
        assert!(prep("bad", read).is_err());
        assert!(send(json!({"op":"action","data":"poll"})).is_err());
        assert!(send(json!({"op":"check","data":"file:///bad"})).is_err());
    }
}
