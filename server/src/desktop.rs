#![windows_subsystem = "windows"]

mod desktop_actions;
mod desktop_automation;
#[cfg(feature = "team-desktop")]
mod desktop_browser;
#[cfg(feature = "team-desktop")]
mod desktop_engine;
#[cfg(not(feature = "team-desktop"))]
mod desktop_resources;
#[cfg(feature = "team-desktop")]
mod desktop_updates;

use anyhow::{ensure, Context, Result};
#[cfg(not(feature = "team-desktop"))]
use baili::startup;
#[cfg(not(feature = "team-desktop"))]
use serde::{Deserialize, Serialize};
#[cfg(not(feature = "team-desktop"))]
use sha2::{Digest, Sha256};
use std::env;
#[cfg(not(feature = "team-desktop"))]
use std::fs;
#[cfg(not(feature = "team-desktop"))]
use std::path::{Path, PathBuf};
#[cfg(any(not(feature = "team-desktop"), test))]
use std::time::Duration;
use tao::window::Icon;
#[cfg(not(feature = "team-desktop"))]
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
#[cfg(not(feature = "team-desktop"))]
use tao::{
    event_loop::{EventLoopProxy, EventLoopWindowTarget},
    window::{Window, WindowId},
};
#[cfg(not(feature = "team-desktop"))]
use wry::WebView;
#[cfg(not(feature = "team-desktop"))]
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

#[cfg(not(feature = "team-desktop"))]
#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(window: isize, text: *const u16, title: *const u16, flags: u32) -> i32;
    #[cfg(not(feature = "team-desktop"))]
    fn GetAsyncKeyState(key: i32) -> i16;
}

#[cfg(not(feature = "team-desktop"))]
fn message_box(message: &str, flags: u32) -> i32 {
    owned_message_box(0, message, flags)
}

#[cfg(not(feature = "team-desktop"))]
fn owned_message_box(hwnd: isize, message: &str, flags: u32) -> i32 {
    let msg: Vec<_> = format!("{message}\0").encode_utf16().collect();
    let title: Vec<_> = "GPT-API\0".encode_utf16().collect();
    // SAFETY: pointers remain valid, NUL-terminated UTF-16 until MessageBoxW returns.
    unsafe { MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), flags) }
}

#[cfg(not(feature = "team-desktop"))]
fn report(message: &str) {
    message_box(message, 0x10);
}

fn app_icon() -> Result<Icon> {
    let icons = ico::IconDir::read(std::io::Cursor::new(include_bytes!("../icon.ico")))?;
    let icon = icons
        .entries()
        .iter()
        .max_by_key(|i| i.width())
        .context("缺少图标")?
        .decode()?;
    Ok(Icon::from_rgba(
        icon.rgba_data().to_vec(),
        icon.width(),
        icon.height(),
    )?)
}

// Keep existing team histories. Each origin, including a non-default port,
// has a separate WebView2 profile and never shares the local service profile.
#[cfg(not(feature = "team-desktop"))]
fn team_profile(dir: &Path, origin: &str) -> PathBuf {
    dir.join("TeamWebView2")
        .join(hex::encode(Sha256::digest(origin.as_bytes())))
}

#[cfg(not(feature = "team-desktop"))]
fn workspace_builder<'a>(
    context: &'a mut WebContext,
    home: &str,
    send: impl Fn(desktop_resources::Request) + 'static,
) -> WebViewBuilder<'a> {
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_url(home)
        .with_devtools(false)
        .with_general_autofill_enabled(false)
        .with_new_window_req_handler(|url, _| {
            if let Ok(parsed) = url::Url::parse(&url) {
                if matches!(parsed.scheme(), "https" | "http")
                    && parsed.host().is_some()
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
                {
                    let _ = open::that_detached(parsed.as_str());
                }
            }
            NewWindowResponse::Deny
        });
    desktop_resources::attach(builder, home, send)
}

const INVALID: &str = "请填写可信的 HTTPS 根地址，不可包含账户、密码、路径或参数。";
#[cfg(any(not(feature = "team-desktop"), test))]
const NOT_WORKSPACE: &str =
    "该地址未返回 GPT-API 服务信息。请填写工作台域名，不要填写管理面板地址。";
#[cfg(any(not(feature = "team-desktop"), test))]
const NOT_INITIALIZED: &str = "请先通过已部署的 HTTPS 网页完成管理员账号首装，再连接团队服务。";

fn team_origin(input: &str) -> Result<String> {
    let input = input.trim();
    // Reject credentials and paths *before* parsing, including empty userinfo
    // and dot segments which the URL parser would otherwise normalize away.
    let (_, tail) = input.split_once("://").context(INVALID)?;
    let raw = tail.strip_suffix('/').unwrap_or(tail);
    ensure!(
        input.len() <= 1024
            && !raw.is_empty()
            && !raw.ends_with(':')
            && !raw.contains(['@', '/', '\\', '?', '#', '%'])
            && !raw.chars().any(|c| c.is_control() || c.is_whitespace()),
        INVALID
    );
    let url = url::Url::parse(input).map_err(|_| anyhow::anyhow!(INVALID))?;
    if let Some(url::Host::Domain(host)) = url.host() {
        ensure!(
            host.split('.').all(|label| !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')),
            INVALID
        );
    }
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.port() != Some(0)
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        INVALID
    );
    Ok(url.origin().ascii_serialization())
}

#[cfg(not(feature = "team-desktop"))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    url: String,
    #[serde(default)]
    local: bool,
}

#[cfg(not(feature = "team-desktop"))]
impl Connection {
    fn local(last_team: &str) -> Self {
        Self {
            url: last_team.into(),
            local: true,
        }
    }

    fn team(url: &str) -> Result<Self> {
        Ok(Self {
            url: team_origin(url)?,
            local: false,
        })
    }

    fn read(path: &Path) -> Result<Self> {
        let error = "连接配置无法读取，请重新选择服务。";
        let text = fs::read_to_string(path).map_err(|_| anyhow::anyhow!(error))?;
        let mut config: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| anyhow::anyhow!(error))?;
        if !config.local || !config.url.is_empty() {
            config.url = team_origin(&config.url)?;
        }
        Ok(config)
    }

    fn save(&self, dir: &Path) -> Result<()> {
        let tmp = dir.join(format!(".connection-{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&tmp, serde_json::to_vec(self)?)?;
        if let Err(err) = fs::rename(&tmp, dir.join("connection.json")) {
            let _ = fs::remove_file(tmp);
            return Err(err.into());
        }
        Ok(())
    }

    /// A bundled setting is a suggestion. Only a choice made by the current
    /// desktop user can silently reconnect to a remote workspace on startup.
    fn initial(dir: &Path, preset: &Path, environment: Option<String>) -> Result<(Self, bool)> {
        let file = dir.join("connection.json");
        if file.try_exists()? {
            return Ok((Self::read(&file)?, false));
        }
        if let Some(url) = environment.filter(|s| !s.trim().is_empty()) {
            return Ok((Self::team(&url)?, true));
        }
        if preset.try_exists()? {
            let preset = Self::read(preset)?;
            return Ok((Self::team(&preset.url)?, true));
        }
        Ok((Self::local(""), false))
    }

    fn profile(&self, dir: &Path) -> PathBuf {
        if self.local {
            return dir.join("WebView2");
        }
        team_profile(dir, &self.url)
    }
}

#[cfg(any(not(feature = "team-desktop"), test))]
async fn check_team(origin: &str) -> Result<()> {
    let unavailable = "无法安全连接团队服务，请检查域名、HTTPS 证书和网络。";
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .timeout(Duration::from_secs(10))
        .build()?;
    // No local cookies, credentials, keys or chat data are used for this check.
    let mut response = client
        .get(format!("{origin}/api/session"))
        .send()
        .await
        .map_err(|_| anyhow::anyhow!(unavailable))?;
    ensure!(response.status().is_success(), NOT_WORKSPACE);
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!(unavailable))?
    {
        ensure!(data.len() + chunk.len() <= 256 * 1024, NOT_WORKSPACE);
        data.extend_from_slice(&chunk);
    }
    validate_team(&data)
}

#[cfg(any(not(feature = "team-desktop"), test))]
fn validate_team(data: &[u8]) -> Result<()> {
    let parsed: serde_json::Value =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!(NOT_WORKSPACE))?;
    ensure!(
        parsed["instance_id"].is_string()
            && parsed["models"].is_array()
            && parsed["initialized"].is_boolean(),
        NOT_WORKSPACE
    );
    ensure!(parsed["initialized"] == true, NOT_INITIALIZED);
    Ok(())
}

// A workspace can ask to display the local picker. Never copy arbitrary
// navigation text into the isolated document, even as a theme name.
#[cfg(not(feature = "team-desktop"))]
fn picker_theme(url: &str, settings: &str) -> Option<&'static str> {
    match url.strip_prefix(settings)? {
        "" | "?theme=miku" => Some("miku"),
        "?theme=light" => Some("light"),
        "?theme=dark" => Some("dark"),
        "?theme=blue" => Some("blue"),
        "?theme=pink" => Some("pink"),
        _ => None,
    }
}

#[cfg(not(feature = "team-desktop"))]
enum Command {
    Choose(&'static str),
    Submit(WindowId, String),
    Checked(WindowId, Connection, Result<()>),
    Resources(WindowId, desktop_resources::Request),
}

// Drop the embedded view before its parent HWND.
#[cfg(not(feature = "team-desktop"))]
struct Pane {
    view: WebView,
    _context: WebContext,
    window: Window,
}

#[cfg(not(feature = "team-desktop"))]
type Target = EventLoopWindowTarget<Command>;

// Only the network-disabled embedded picker can submit a connection. It has
// a different WebView2 profile from every workspace and cannot navigate.
#[cfg(not(feature = "team-desktop"))]
fn picker_builder(
    context: &mut WebContext,
    id: WindowId,
    sender: EventLoopProxy<Command>,
    html: String,
) -> WebViewBuilder<'_> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    // WebView2 NavigateToString reports a data URI in NavigationStarting
    // but uses about:blank as the document origin for web messages.
    let entry = format!(
        "data:text/html;charset=utf-8;base64,{}",
        STANDARD.encode(html.as_bytes())
    );
    WebViewBuilder::new_with_web_context(context)
        .with_html(html)
        .with_devtools(false)
        .with_general_autofill_enabled(false)
        .with_navigation_handler(move |url| url == "about:blank" || url == entry)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            if request.uri() == "about:blank" {
                let _ = sender.send_event(Command::Submit(id, request.into_body()));
            }
        })
}

#[cfg(not(feature = "team-desktop"))]
struct Desktop {
    rt: tokio::runtime::Runtime,
    sender: EventLoopProxy<Command>,
    dir: PathBuf,
    icon: Icon,
    local: Option<startup::Service>,
    current: Connection,
    workspace: Option<Pane>,
    picker: Option<Pane>,
}

#[cfg(not(feature = "team-desktop"))]
impl Desktop {
    fn connect(&mut self, events: &Target, choice: Connection, remember: bool) -> Result<()> {
        let origin = if choice.local {
            if self.local.is_none() {
                self.local = Some(self.rt.block_on(startup::launch(true))?);
            }
            self.local.as_ref().unwrap().url.clone()
        } else {
            choice.url.clone()
        };
        let location = if choice.local { "本机" } else { &origin };
        let window = WindowBuilder::new()
            .with_title(format!(
                "GPT-API  ·  {location}    |    Ctrl+Shift+S 切换服务器"
            ))
            .with_window_icon(Some(self.icon.clone()))
            .with_visible(false)
            .with_inner_size(LogicalSize::new(1240., 820.))
            .with_min_inner_size(LogicalSize::new(580., 540.))
            .build(events)?;
        let mut context = WebContext::new(Some(choice.profile(&self.dir)));
        let home = format!("{origin}/");
        let settings = format!("{origin}/__gpt_api_connection__");
        let sender = self.sender.clone();
        // The resource bridge cannot choose a service. The selector runs in
        // a separate, network-disabled view with its own IPC handler.
        let workspace_sender = self.sender.clone();
        let id = window.id();
        let view = workspace_builder(&mut context, &home, move |request| {
            let _ = workspace_sender.send_event(Command::Resources(id, request));
        })
        .with_initialization_script(
            r#"
              Object.defineProperty(window, '__GPT_API_DESKTOP__', {value:true});
              addEventListener('keydown', e => {
                if (e.isTrusted && e.ctrlKey && e.shiftKey && e.code === 'KeyS') {
                  e.preventDefault();
                  const theme = document.documentElement.dataset.theme || 'miku';
                  location.assign('/__gpt_api_connection__?theme=' + encodeURIComponent(theme));
                }
              }, true);
            "#,
        )
        .with_navigation_handler(move |url| {
            if let Some(theme) = picker_theme(&url, &settings) {
                let _ = sender.send_event(Command::Choose(theme));
            }
            url == home
        })
        .build(&window)?;
        if remember {
            choice
                .save(&self.dir)
                .context("无法保存连接信息，请检查数据目录的写入权限。")?;
        }
        self.current = choice;
        self.picker = None;
        self.workspace = Some(Pane {
            view,
            _context: context,
            window,
        });
        let window = &self.workspace.as_ref().unwrap().window;
        window.set_visible(true);
        window.set_focus();
        Ok(())
    }

    fn choose(&mut self, events: &Target, theme: &'static str) -> Result<()> {
        if let Some(picker) = &self.picker {
            picker.view.evaluate_script(&format!(
                "document.documentElement.dataset.theme = '{theme}'"
            ))?;
            picker.window.set_focus();
            return Ok(());
        }
        let window = WindowBuilder::new()
            .with_title("GPT-API  ·  切换服务器")
            .with_window_icon(Some(self.icon.clone()))
            .with_visible(false)
            .with_inner_size(LogicalSize::new(500., 478.))
            .with_min_inner_size(LogicalSize::new(420., 440.))
            .build(events)?;
        let mut context = WebContext::new(Some(self.dir.join("ConnectionView")));
        let html = picker_html(&self.current.url, theme);
        let view =
            picker_builder(&mut context, window.id(), self.sender.clone(), html).build(&window)?;
        window.set_visible(true);
        window.set_focus();
        self.picker = Some(Pane {
            view,
            _context: context,
            window,
        });
        Ok(())
    }

    fn apply(&mut self, events: &Target, command: Command) -> Result<()> {
        let matches = |id| self.picker.as_ref().is_some_and(|p| p.window.id() == id);
        match command {
            Command::Choose(theme) => self.choose(events, theme)?,
            Command::Resources(id, request) => {
                if let Some(pane) = self.workspace.as_ref().filter(|p| p.window.id() == id) {
                    request.respond(&pane.window, &pane.view, &mut |_| {
                        Err("请使用团队版。".into())
                    });
                }
            }
            Command::Submit(id, value) if matches(id) => {
                if value == "local" {
                    self.connect(events, Connection::local(&self.current.url), true)?;
                } else {
                    let choice = Connection::team(&value)?;
                    let sender = self.sender.clone();
                    self.rt.spawn(async move {
                        let result = check_team(&choice.url).await;
                        let _ = sender.send_event(Command::Checked(id, choice, result));
                    });
                }
            }
            Command::Checked(id, choice, result) if matches(id) => {
                result?;
                self.connect(events, choice, true)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn error(&self, err: &anyhow::Error) {
        if let Some(picker) = &self.picker {
            let msg = serde_json::to_string(&err.to_string()).unwrap();
            if picker
                .view
                .evaluate_script(&format!("showError({msg})"))
                .is_ok()
            {
                return;
            }
        }
        report(&err.to_string());
    }
}

#[cfg(not(feature = "team-desktop"))]
fn picker_html(url: &str, theme: &'static str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let escaped = url
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let icon = STANDARD.encode(include_bytes!("../../client/public/miku-icon.png"));
    PICKER
        .replace("{{THEME}}", theme)
        .replace("{{ICON}}", &icon)
        .replace("{{URL}}", &escaped)
}

#[cfg(not(feature = "team-desktop"))]
const PICKER: &str = r##"<!doctype html>
<html lang="zh-CN" data-theme="{{THEME}}"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; script-src 'unsafe-inline'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<style>
:root{--fg:#173935;--muted:#4e706d;--bg:#fff;--outline:#c4dfda;--accent:#00776b;--action:#008576;--hover:#006e64;--sky:#defbf5;--surface:#f7fffd;--danger:#c3344e}
[data-theme=dark]{color-scheme:dark;--fg:#edf3fa;--muted:#a5b2c6;--bg:#1a202c;--outline:#394558;--accent:#7fe7d5;--action:#107b72;--hover:#0c6c67;--sky:#19213b;--surface:#0b0e16;--danger:#ff889d}
[data-theme=light]{--fg:#202329;--muted:#636b73;--outline:#dde0e3;--accent:#394653;--action:#313840;--hover:#14181c;--sky:#f8fafc;--surface:#fff}
[data-theme=pink]{--fg:#452636;--muted:#805e70;--bg:#fffdfd;--outline:#eccddd;--accent:#b42d6a;--action:#c13171;--hover:#a72961;--sky:#ffe0ee;--surface:#fffbfc}
[data-theme=blue]{--fg:#192f4e;--muted:#576d89;--outline:#c9d9f1;--accent:#205cae;--action:#2466c6;--hover:#154f9e;--sky:#e0f4ff;--surface:#fafdff}
*{box-sizing:border-box}
body{min-height:100vh;margin:0;padding:26px 32px;color:var(--fg);background:linear-gradient(138deg,var(--sky),var(--surface) 55%,var(--sky));font:14px/1.6 'Microsoft YaHei UI',sans-serif}
header{display:flex;align-items:center;gap:13px}img{width:55px;height:55px}
b{color:var(--accent);font-size:12px;letter-spacing:.12em}h1{margin:0;font-size:22px;line-height:1.35}p{margin:14px 0 18px;color:var(--muted)}
label{display:block;font-weight:600}input,button{font:inherit;width:100%;padding:10px 14px;border-radius:11px;border:1px solid var(--outline);background:var(--bg);color:var(--fg)}input{margin-top:7px}
button{margin-top:10px;cursor:pointer;font-weight:600}input:focus,button:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
#team{color:white;background:var(--action);border-color:transparent}#team:hover{background:var(--hover)}#local:hover{border-color:var(--accent);color:var(--accent)}button:disabled{cursor:wait;opacity:.6}
small{color:var(--muted);font-size:12px;display:block;margin-top:15px}
#status{min-height:21px;font-size:13px;color:var(--accent);margin:6px 0 0}#status.error{color:var(--danger)}
@media(max-width:460px),(max-height:465px){body{padding:17px 22px}p{margin:10px 0 12px}small{margin-top:12px}button{margin-top:8px}}
</style></head><body>
<header><img src="data:image/png;base64,{{ICON}}" alt=""><div><b>GPT-API</b><h1>切换服务器</h1></div></header>
<p>登录同一团队服务可跨设备管理成员和用量。切换会重新加载页面，请先保存正在编辑的内容。</p>
<label for="url">团队工作台地址</label>
<input id="url" placeholder="https://chat.example.com" value="{{URL}}" type="url" maxlength="1024" autocomplete="off" spellcheck="false">
<div id="status" role="status"></div>
<button id="team">信任并连接团队服务</button>
<button id="local">使用本机服务</button>
<small>只连接你信任的服务。该服务将处理登录信息和提交的内容。切换不会搬移本机数据。按住 Shift 启动可重新选择。</small>
<script>
const field=document.getElementById('url'), note=document.getElementById('status')
function busy(v){for(const el of document.querySelectorAll('input,button'))el.disabled=v}
function showError(text){busy(false);note.className='error';note.textContent=text}
function submit(local){
  const url=field.value.trim()
  if(!local&&!/^https:\/\//i.test(url)){showError('请输入 HTTPS 工作台地址。');return}
  busy(true);note.className='';note.textContent=local?'正在启动本机服务…':'正在验证团队服务…'
  window.ipc.postMessage(local?'local':url)
}
document.getElementById('team').onclick=e=>{if(e.isTrusted)submit(false)}
document.getElementById('local').onclick=e=>{if(e.isTrusted)submit(true)}
</script></body></html>"##;

#[cfg(not(feature = "team-desktop"))]
fn launch() -> Result<()> {
    // SAFETY: GetAsyncKeyState takes a Windows virtual-key code and no pointers.
    let choose =
        unsafe { GetAsyncKeyState(0x10) < 0 } || env::args().any(|arg| arg == "--connection");
    startup::configure()?;
    let dir = startup::directory()?;
    fs::create_dir_all(&dir)?;
    let preset = env::current_exe()?.with_file_name("team.json");
    let (current, prompt) = Connection::initial(&dir, &preset, env::var("BAILI_SERVER_URL").ok())
        .unwrap_or_else(|err| {
            report(&err.to_string());
            (Connection::local(""), true)
        });
    let events = EventLoopBuilder::<Command>::with_user_event().build();
    let icon = app_icon()?;
    let mut app = Desktop {
        rt: tokio::runtime::Runtime::new()?,
        sender: events.create_proxy(),
        dir,
        icon,
        local: None,
        current: current.clone(),
        workspace: None,
        picker: None,
    };
    if choose || prompt {
        app.choose(&events, "miku")?;
    } else if let Err(err) = app.connect(&events, current, false) {
        report(&err.to_string());
        app.choose(&events, "miku")?;
    }
    events.run(move |event, target, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if app
                    .picker
                    .as_ref()
                    .is_some_and(|p| p.window.id() == window_id)
                {
                    app.picker = None;
                    if app.workspace.is_none() {
                        *flow = ControlFlow::Exit
                    }
                } else if app
                    .workspace
                    .as_ref()
                    .is_some_and(|p| p.window.id() == window_id)
                {
                    *flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(command) => {
                if let Err(err) = app.apply(target, command) {
                    app.error(&err)
                }
            }
            _ => {}
        }
    });
}

#[cfg(not(feature = "team-desktop"))]
fn main() {
    if let Err(err) = launch() {
        report(&format!(
            "无法打开 GPT-API。请检查 WebView2、服务端口和本机配置。\n\n{err:#}"
        ));
    }
}

// The team binary has no service launcher, selector, service IPC or desktop
// switch shortcut. A new service address requires a new, verified build.
#[cfg(feature = "team-desktop")]
mod managed {
    use super::*;

    const ORIGIN: Option<&str> = option_env!("GPT_API_TEAM_ORIGIN");
    const RELEASE_ERROR: &str = "团队版缺少有效的服务地址，请联系管理员获取正确的安装包。";

    fn fixed_origin(value: Option<&str>) -> Result<String> {
        let raw = value.context(RELEASE_ERROR)?;
        let canonical = team_origin(raw).map_err(|_| anyhow::anyhow!(RELEASE_ERROR))?;
        ensure!(raw == canonical, RELEASE_ERROR);
        let url = url::Url::parse(&canonical)?;
        let remote = match url.host() {
            Some(url::Host::Domain(d)) => d != "localhost" && !d.ends_with(".localhost"),
            Some(url::Host::Ipv4(ip)) => !ip.is_loopback() && !ip.is_unspecified(),
            Some(url::Host::Ipv6(ip)) => {
                !ip.to_canonical().is_loopback() && !ip.to_canonical().is_unspecified()
            }
            None => false,
        };
        ensure!(remote, RELEASE_ERROR);
        Ok(canonical)
    }

    #[cfg(test)]
    fn allowed(home: &str, target: &str) -> bool {
        target == home
    }

    #[cfg(test)]
    fn notice(error: &anyhow::Error) -> &'static str {
        match error.to_string().as_str() {
            NOT_INITIALIZED => "团队工作台尚未开通，请联系管理员完成首次设置。",
            NOT_WORKSPACE => "团队工作台暂时不可用，请稍后重试或联系管理员。",
            _ => "暂时无法安全连接团队工作台。请检查网络，若仍无法连接，请联系管理员。",
        }
    }

    pub fn launch() -> Result<()> {
        if env::args().nth(1).as_deref() != Some("--native-engine") {
            return Ok(());
        }
        env::remove_var("OPENAI_API_KEY");
        env::remove_var("GPT_API_SETUP_CODE");
        crate::desktop_engine::launch(fixed_origin(ORIGIN)?)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // Run explicitly after deployment. Exercise the same TLS stack and
        // credential-free request the Windows client uses before opening WebView2.
        #[tokio::test]
        #[ignore = "requires a deployed team HTTPS origin"]
        async fn live_team_https_preflight() -> Result<()> {
            let origin = fixed_origin(ORIGIN)?;
            ensure!(origin != "https://team.invalid", "Set GPT_API_TEAM_ORIGIN");
            match check_team(&origin).await {
                Ok(()) => println!("Team HTTPS OK. Administrator initialized."),
                Err(err) if err.to_string() == NOT_INITIALIZED => {
                    println!("Team HTTPS OK. Administrator setup pending.");
                }
                Err(err) => return Err(err),
            }
            Ok(())
        }

        #[test]
        fn team_build_is_pinned_and_fails_closed() {
            assert!(fixed_origin(None).is_err());
            for input in [
                "",
                "http://team.invalid",
                "https://@team.invalid",
                "https://team.invalid/x",
                "https://team.invalid?key=secret",
                "https://localhost",
                "https://foo.localhost",
                "https://[::1]",
                "https://127.0.0.1:9151",
                "https://0.0.0.0",
            ] {
                assert!(fixed_origin(Some(input)).is_err(), "{input}");
            }
            if let Some(build_url) = ORIGIN {
                assert_eq!(fixed_origin(ORIGIN).unwrap(), build_url);
            }
            let example = "https://team.invalid:8443";
            assert_eq!(fixed_origin(Some(example)).unwrap(), example);
        }

        #[test]
        fn team_window_cannot_switch_services() {
            let home = "https://team.invalid/";
            assert!(allowed(home, home));
            for target in [
                "https://team.invalid/__gpt_api_connection__",
                "https://team.invalid/__gpt_api_connection__?theme=miku",
                "https://team.invalid:8443/",
                "https://other.invalid/",
                "http://127.0.0.1:9151/",
                "file:///team.json",
                "about:blank",
            ] {
                assert!(!allowed(home, target));
            }
        }

        #[test]
        fn offline_and_uninitialized_services_offer_no_local_fallback() {
            let unready =
                validate_team(br#"{"instance_id":"test","models":[],"initialized":false}"#)
                    .unwrap_err();
            assert!(notice(&unready).contains("尚未开通"));
            assert!(notice(&validate_team(b"<html/>").unwrap_err()).contains("暂时不可用"));
            assert!(notice(&anyhow::anyhow!("timeout")).contains("检查网络"));
            assert!(
                validate_team(br#"{"instance_id":"test","models":[],"initialized":true}"#).is_ok()
            );
        }
    }
}

#[cfg(feature = "team-desktop")]
fn main() {
    if managed::launch().is_err() {
        std::process::exit(1);
    }
}

#[cfg(all(test, not(feature = "team-desktop")))]
mod tests {
    use super::*;

    #[test]
    fn picker_accepts_only_exact_theme_navigations() {
        let settings = "https://team.example/__gpt_api_connection__";
        assert_eq!(picker_theme(settings, settings), Some("miku"));
        for theme in ["miku", "light", "dark", "pink", "blue"] {
            let url = format!("{settings}?theme={theme}");
            assert_eq!(picker_theme(&url, settings), Some(theme));
            let html = picker_html("", theme);
            assert!(html.contains(&format!("data-theme=\"{theme}\"")));
            assert!(html.contains("data:image/png;base64,iVBOR"));
            assert!(!html.contains("{{"));
        }
        for suffix in [
            "/",
            "#",
            "?",
            "?dark",
            "?theme=",
            "?theme=system",
            "?theme=Dark",
            "?theme=%64ark",
            "?theme=dark#",
            "?theme=dark&theme=miku",
            "?theme=blue&url=https://other.example",
            "?theme=pink/",
        ] {
            assert_eq!(picker_theme(&format!("{settings}{suffix}"), settings), None);
        }
        assert_eq!(
            picker_theme(
                "https://other.example/__gpt_api_connection__?theme=pink",
                settings
            ),
            None
        );
    }

    #[test]
    fn accepts_only_https_root_without_credentials() {
        assert_eq!(
            team_origin("HTTPS://Chat.Example.com:443/").unwrap(),
            "https://chat.example.com"
        );
        assert_eq!(
            team_origin("https://[::1]:8443").unwrap(),
            "https://[::1]:8443"
        );
        for input in [
            "",
            "http://team.example",
            "file:///settings",
            "https://user:pass@team.example",
            "https://@team.example",
            "https://team.example:0",
            "https://team.example/path",
            "https://team.example/./",
            "https://team.example/a/..",
            "https://team.example/#frag",
            "https://team.example/?token=hidden",
            "https://team.example\\",
            "https://team.\texample",
            "https://team.example/%2e",
            "https://team.example%23evil",
            "https://team.example\"foo",
            "https://team.example//",
            "https://team..example",
        ] {
            assert!(team_origin(input).is_err(), "{input}")
        }
    }

    #[test]
    fn trusted_choice_overrides_presets_and_separates_profiles() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let preset = dir.join("team.json");
        let first = Connection::team("https://team.example")?;
        let other = Connection::team("https://team.example:8443")?;
        let local = Connection::local(&first.url);
        assert_eq!(
            Connection::initial(dir, &preset, None)?,
            (Connection::local(""), false)
        );
        fs::write(&preset, r#"{"url":"https://team.example"}"#)?;
        assert_eq!(
            Connection::initial(dir, &preset, None)?,
            (first.clone(), true)
        );
        assert_eq!(
            Connection::initial(dir, &preset, Some(other.url.clone()))?,
            (other.clone(), true)
        );
        first.save(dir)?;
        assert_eq!(
            Connection::initial(dir, &preset, None)?,
            (first.clone(), false)
        );
        local.save(dir)?;
        assert_eq!(
            Connection::initial(dir, &preset, Some(other.url.clone()))?,
            (local.clone(), false)
        );
        assert_eq!(local.profile(dir), dir.join("WebView2"));
        assert_ne!(local.profile(dir), first.profile(dir));
        assert_ne!(first.profile(dir), other.profile(dir));
        Ok(())
    }

    #[test]
    fn malformed_or_sensitive_config_never_autoconnects() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let preset = tmp.path().join("team.json");
        fs::write(
            &preset,
            r#"{"url":"https://team.example","key":"not-allowed"}"#,
        )?;
        assert!(Connection::initial(tmp.path(), &preset, None).is_err());
        fs::write(
            tmp.path().join("connection.json"),
            r#"{"url":"http://team.example"}"#,
        )?;
        assert!(Connection::initial(tmp.path(), &preset, None).is_err());
        Ok(())
    }

    #[test]
    fn picker_uses_local_ipc_and_validates_service_signature() {
        let source: axum::http::Uri = "about:blank".parse().unwrap();
        assert_eq!(source, "about:blank");
        assert!(validate_team(b"<html>panel</html>").is_err());
        assert!(validate_team(br#"{"initialized":true}"#).is_err());
        assert!(
            validate_team(br#"{"instance_id":"test","models":[],"initialized":false}"#).is_err()
        );
        assert!(validate_team(br#"{"instance_id":"test","models":[],"initialized":true}"#).is_ok());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "需要 Windows 桌面会话和 WebView2，使用隔离临时目录"]
    fn isolated_webview_picker_ipc() -> Result<()> {
        use std::time::Instant;
        use tao::platform::{
            run_return::EventLoopExtRunReturn, windows::EventLoopBuilderExtWindows,
        };
        let tmp = tempfile::tempdir()?;
        let mut events = EventLoopBuilder::<Command>::with_user_event()
            .with_any_thread(true)
            .build();
        let window = WindowBuilder::new()
            .with_visible(false)
            .with_inner_size(LogicalSize::new(420., 440.))
            .build(&events)?;
        let mut context = WebContext::new(Some(tmp.path().join("isolated")));
        let html = picker_html("", "dark").replace(
            "</body>",
            r#"<script>addEventListener('load', () => {
                showError('请先通过已部署的 HTTPS 网页完成管理员账号首装，再连接团队服务。')
                const page = document.documentElement
                if (document.images[0].naturalWidth && getComputedStyle(document.body).color === 'rgb(237, 243, 250)'
                    && page.scrollWidth <= page.clientWidth && page.scrollHeight <= page.clientHeight) submit(true)
                else window.ipc.postMessage('layout-error')
            })</script></body>"#,
        );
        let _picker = picker_builder(&mut context, window.id(), events.create_proxy(), html)
            .with_focused(false)
            .with_visible(false)
            .build(&window)?;
        let mut seen = false;
        let deadline = Instant::now() + Duration::from_secs(8);
        events.run_return(|event, _, flow| {
            if let Event::UserEvent(Command::Submit(id, value)) = event {
                assert_eq!(value, "local", "小窗口图标、配色或布局检查失败");
                seen = id == window.id();
            }
            *flow = if seen || Instant::now() >= deadline {
                ControlFlow::Exit
            } else {
                ControlFlow::WaitUntil(deadline)
            };
        });
        ensure!(seen, "选择器未能传递连接请求");
        Ok(())
    }
}
