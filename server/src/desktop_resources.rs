//! The trusted workspace may manage plain-text extensions, never arbitrary paths.
//! Keep this IPC surface independent from both the selector and login profile.

mod directory;
#[cfg(test)]
mod tests;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tao::{platform::windows::WindowExtWindows, window::Window};
use uuid::Uuid;
use wry::{WebView, WebViewBuilder};

const MAX_BYTES: usize = 64 * 1024;
const MAX_ITEMS: usize = 100;
const INVALID: &str = "扩展请求无效，请检查登录账号、文件名称和内容。";

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Skill,
    Plugin,
}

impl Kind {
    fn directory(self) -> &'static str {
        match self {
            Kind::Skill => "skills",
            Kind::Plugin => "plugins",
        }
    }

    fn filename(self) -> &'static str {
        match self {
            Kind::Skill => "SKILL.md",
            Kind::Plugin => "plugin.json",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Item {
    kind: Kind,
    id: String,
    content: Option<String>,
}

#[derive(Serialize)]
struct Snapshot {
    path: String,
    items: Vec<Item>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Action {
    List,
    Open,
    Install,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    scope: String,
    instance: String,
    user: String,
    action: Action,
    input: Option<Item>,
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=48).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        && !matches!(id, "con" | "prn" | "aux" | "nul")
        && !(bytes.len() == 4
            && (id.starts_with("com") || id.starts_with("lpt"))
            && bytes[3].is_ascii_digit())
}

fn valid_content(content: &str) -> bool {
    content.len() <= MAX_BYTES
        && !content.trim().is_empty()
        && !content.chars().any(|c| matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

fn valid_uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
}

impl Payload {
    fn parse(data: &str) -> Option<Self> {
        let payload: Self = serde_json::from_str(data).ok()?;
        if !valid_uuid(&payload.instance) || !valid_uuid(&payload.user) {
            return None;
        }
        // Same bytes as JSON.stringify([session.instance_id, session.user.id]).
        let pair = serde_json::to_vec(&[&payload.instance, &payload.user]).ok()?;
        if payload.scope != hex::encode(Sha256::digest(pair)) {
            return None;
        }
        match (&payload.action, &payload.input) {
            (Action::Open | Action::List, None) => {}
            (Action::Install, Some(item))
                if valid_id(&item.id) && item.content.as_deref().is_some_and(valid_content) => {}
            (Action::Remove, Some(item)) if valid_id(&item.id) && item.content.is_none() => {}
            _ => return None,
        }
        Some(payload)
    }
}

// WebView2 supplies the document URL through WebMessageReceived::Source.
// Additionally require the per-view capability held by the main frame's
// initialization closure. Raw window.ipc messages are not trusted.
pub(super) fn attach<'a>(
    builder: WebViewBuilder<'a>,
    home: &str,
    send: impl Fn(Request) + 'static,
) -> WebViewBuilder<'a> {
    let secret = Uuid::new_v4().simple().to_string();
    let script = include_str!("desktop_resources/bridge.js")
        .replace("__HOME__", &serde_json::to_string(home).unwrap())
        .replace("__SECRET__", &secret);
    let home = home.to_owned();
    let actions = std::sync::Arc::new(super::desktop_actions::Actions::default());
    let token = Uuid::new_v4().simple().to_string();
    // Local actions are only exposed on the team build's fixed HTTPS origin.
    let enabled = cfg!(feature = "team-desktop")
        && home.starts_with("https://")
        && option_env!("GPT_API_TEAM_ORIGIN").is_some_and(|origin| home == format!("{origin}/"));
    let builder = if enabled {
        let code = include_str!("desktop_actions/bridge.js")
            .replace("__HOME__", &serde_json::to_string(&home).unwrap())
            .replace("__SECRET__", &token);
        builder.with_initialization_script_for_main_only(code, true)
    } else {
        builder
    };
    builder
        .with_initialization_script_for_main_only(script, true)
        .with_ipc_handler(move |msg| {
            if enabled && msg.body().starts_with(&token) {
                if let Some(mut request) =
                    Request::decode(&home, &msg.uri().to_string(), &token, msg.body())
                {
                    request.actions = Some(actions.clone());
                    send(request);
                }
                return;
            }
            if let Some(request) =
                Request::decode(&home, &msg.uri().to_string(), &secret, msg.body())
            {
                send(request);
            }
        })
}

pub(super) struct Request {
    actions: Option<std::sync::Arc<super::desktop_actions::Actions>>,
    home: String,
    id: String,
    data: String,
}

impl Request {
    fn decode(home: &str, source: &str, secret: &str, raw: &str) -> Option<Self> {
        if source != home || raw.len() > 400 * 1024 {
            return None;
        }
        let (id, data) = raw.strip_prefix(secret)?.split_once(':')?;
        if !valid_uuid(id) {
            return None;
        }
        Some(Self {
            actions: None,
            home: home.into(),
            id: id.into(),
            data: data.into(),
        })
    }

    // Dispatch from Tao's event loop, outside WebView2's synchronous callback.
    pub(super) fn respond(
        self,
        window: &Window,
        view: &WebView,
        browser: &mut super::desktop_actions::Browser<'_>,
    ) {
        let current = || view.url().is_ok_and(|url| url == self.home);
        if !current() {
            return;
        }
        if let Some(actions) = &self.actions {
            let result = actions.dispatch(
                window.hwnd(),
                &self.home,
                &self.id,
                &self.data,
                current,
                browser,
            );
            if current() {
                let encoded = STANDARD.encode(result.to_string());
                let _ = view.evaluate_script(&format!(
                    "window.__GPT_API_ACTION_REPLY__?.('{}','{}')",
                    self.id, encoded
                ));
            }
            return;
        }
        let result = directories::BaseDirs::new()
            .ok_or("未找到 Windows 用户目录。")
            .and_then(|dirs| {
                self.process(dirs.data_local_dir(), |question| {
                    // MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2. Never allow a
                    // synthetic message or page-rendered modal to confirm a change.
                    let text = format!("{question}\n\n来源：{}", self.home);
                    super::owned_message_box(window.hwnd(), &text, 0x134) == 6 && current()
                })
            });
        self.reply(view, result);
    }

    fn reply(&self, view: &WebView, result: Result<Snapshot, &'static str>) {
        if view.url().is_ok_and(|url| url == self.home) {
            // No user-provided text is interpreted as JavaScript.
            let encoded = STANDARD.encode(match result {
                Ok(snapshot) => serde_json::to_vec(&snapshot).unwrap(),
                Err(error) => serde_json::to_vec(&serde_json::json!({"error":error})).unwrap(),
            });
            let _ = view.evaluate_script(&format!(
                "window.__GPT_API_RESOURCE_REPLY__?.('{}','{}')",
                self.id, encoded
            ));
        }
    }

    fn process(
        &self,
        local: &std::path::Path,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<Snapshot, &'static str> {
        let payload = Payload::parse(&self.data).ok_or(INVALID)?;
        let dir = directory::Directory::open(local, &self.home, &payload.scope)
            .map_err(|_| "无法安全打开扩展目录，请检查本地文件权限或链接。")?;
        let mut snapshot = dir
            .snapshot()
            .map_err(|_| "无法读取扩展列表，请检查本地目录。")?;
        let question = match (&payload.action, &payload.input) {
            (Action::List, _) => return Ok(snapshot),
            (Action::Open, _) => format!(
                "要在资源管理器中打开此账号的扩展目录吗？\n\n{}",
                snapshot.path
            ),
            (action, Some(item)) => {
                let exists = snapshot
                    .items
                    .iter()
                    .any(|i| i.kind == item.kind && i.id == item.id);
                let verb = match (action, exists) {
                    (Action::Remove, true) => "移除",
                    (Action::Install, true) => "替换",
                    (Action::Install, false) if snapshot.items.len() >= MAX_ITEMS => {
                        return Err("最多安装 100 个本地扩展。")
                    }
                    (Action::Install, false) => "安装",
                    _ => return Err("扩展已移除或在外部改动，请刷新后重试。"),
                };
                let kind = if item.kind == Kind::Skill {
                    "技能"
                } else {
                    "插件"
                };
                format!(
                    "要在此设备上{verb}{kind}「{}」吗？\n\n仅管理本地文本清单，不运行扩展脚本。",
                    item.id
                )
            }
            _ => return Err(INVALID),
        };
        if !confirm(&question) {
            return Err("已取消操作。");
        }
        if let Some(item) = payload.input {
            let previous = snapshot
                .items
                .iter()
                .find(|i| i.kind == item.kind && i.id == item.id)
                .and_then(|i| i.content.as_deref());
            dir.update(&item, previous).map_err(|_| {
                "无法修改此扩展。同名目录或文件可能由外部创建或改动，请先检查目录。"
            })?;
            snapshot = dir.snapshot().map_err(|_| "已修改扩展，请刷新列表。")?;
        } else {
            dir.explore().map_err(|_| "无法打开资源管理器。")?;
        }
        Ok(snapshot)
    }
}
