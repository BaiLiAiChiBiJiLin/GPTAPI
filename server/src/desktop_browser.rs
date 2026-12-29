//! The local toolbar and the untrusted page are sibling WebViews with
//! separate profiles. Neither one uses the workspace builder.
use crate::{app_icon, desktop_actions};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{cell::Cell, path::Path, rc::Rc};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event_loop::{EventLoopProxy, EventLoopWindowTarget},
    platform::windows::WindowExtWindows,
    window::{Window, WindowBuilder, WindowId},
};
use wry::{
    NewWindowResponse, PageLoadEvent, PermissionResponse, Rect, WebContext, WebView, WebViewBuilder,
};

pub(super) enum Message {
    Pipe(String),
    Quit,
    Browser(WindowId, Command),
}
pub(super) enum Command {
    Navigate(String),
    Update,
    Invalid,
}

const TITLE: &str = "GPT-API · 内置浏览器";
const TOOLBAR: &str = include_str!("desktop_actions/toolbar.html");
const BAR_HEIGHT: f64 = 48.;

// Store only a fingerprint of the destination. Never put paths, queries,
// fragments, or a page-supplied title in the native window title or IPC.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Loading([u8; 32]),
    Ready,
    Registered,
    Closed,
}

pub(super) struct Browser {
    page: WebView,
    bar: WebView,
    _context: WebContext,
    _bar_context: WebContext,
    window: Window,
    profile: String,
    team: String,
    stage: Rc<Cell<Stage>>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.stage.set(Stage::Closed);
        desktop_actions::set_internal(0);
    }
}

fn origin(raw: &str, team: &str) -> Option<String> {
    if raw.len() > 8192
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let authority = raw.split_once("://")?.1.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return None;
    }
    let site = url::Url::parse(raw).ok()?;
    let workspace = url::Url::parse(team).ok()?;
    let host = site.host_str()?.trim_end_matches('.');
    if site.scheme() != "https"
        || !site.username().is_empty()
        || site.password().is_some()
        || site.port() == Some(0)
        || host.is_empty()
        || host == workspace.host_str()?.trim_end_matches('.')
        || host == "localhost"
        || host.ends_with(".localhost")
    {
        return None;
    }
    let ip = match site.host()? {
        url::Host::Ipv4(v) => Some(std::net::IpAddr::V4(v)),
        url::Host::Ipv6(v) => Some(v.to_canonical()),
        url::Host::Domain(_) => None,
    };
    if ip.is_some_and(|addr| addr.is_loopback() || addr.is_unspecified()) {
        return None;
    }
    Some(site.origin().ascii_serialization())
}

fn bounds(window: &Window, toolbar: bool) -> Rect {
    let size: LogicalSize<f64> = window.inner_size().to_logical(window.scale_factor());
    Rect {
        position: LogicalPosition::new(0., if toolbar { 0. } else { BAR_HEIGHT }).into(),
        size: LogicalSize::new(
            size.width,
            if toolbar {
                BAR_HEIGHT
            } else {
                (size.height - BAR_HEIGHT).max(1.)
            },
        )
        .into(),
    }
}

fn toolbar<'a>(
    context: &'a mut WebContext,
    notify: impl Fn(Command) + 'static,
) -> WebViewBuilder<'a> {
    // NavigateToString uses the complete data URL in the navigation handler,
    // and about:blank as the source of subsequent web messages.
    let entry = format!(
        "data:text/html;charset=utf-8;base64,{}",
        STANDARD.encode(TOOLBAR)
    );
    WebViewBuilder::new_with_web_context(context)
        .with_html(TOOLBAR)
        .with_devtools(false)
        .with_hotkeys_zoom(false)
        .with_general_autofill_enabled(false)
        .with_focused(false)
        .with_navigation_handler(move |url| url == "about:blank" || url == entry)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            if request.uri() != "about:blank" || request.body().len() > 8192 {
                return;
            }
            if request.body() == "ready" {
                notify(Command::Update);
            } else {
                notify(Command::Navigate(request.into_body()));
            }
        })
}

fn fingerprint(raw: &str) -> [u8; 32] {
    Sha256::digest(raw.as_bytes()).into()
}

fn loading(state: &Cell<Stage>, raw: &str) {
    if state.get() != Stage::Closed {
        // Invalidate any previously issued target immediately, including
        // for reloads, redirects and navigation to a different URL on-site.
        desktop_actions::set_internal(0);
        state.set(Stage::Loading(fingerprint(raw)));
    }
}

impl Browser {
    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn focus_page(&self) {
        // On top-level activation Tao focuses the parent HWND. Restore the
        // actual WebView so the user-confirmed edit is revalidated there.
        let _ = self.page.focus();
    }

    pub fn resize(&self) {
        let _ = self.bar.set_bounds(bounds(&self.window, true));
        let _ = self.page.set_bounds(bounds(&self.window, false));
    }

    pub fn show(
        slot: &mut Option<Self>,
        input: Option<(&str, &str)>,
        events: &EventLoopWindowTarget<Message>,
        tx: &EventLoopProxy<Message>,
        dir: &Path,
        team: &str,
    ) -> Result<Value, String> {
        let Some((account, url)) = input else {
            *slot = None;
            return Ok(json!({"closed":true}));
        };
        if origin(url, team).is_none() {
            return Err("内置浏览器仅允许打开工作台以外的 HTTPS 网站。".into());
        }
        let profile = hex::encode(Sha256::digest(format!("{team}\0{account}")));
        if let Some(browser) = slot.as_ref().filter(|b| b.profile == profile) {
            browser.page.load_url(url).map_err(|_| "无法打开该地址。")?;
            browser.window.set_minimized(false);
            browser.window.set_focus();
            browser.focus_page();
        } else {
            *slot = None;
            let browser = Self::new(profile, url, events, tx, dir, team)
                .map_err(|_| "内置浏览器启动失败，请检查 WebView2。")?;
            browser.window.set_visible(true);
            browser.window.set_focus();
            *slot = Some(browser);
        }
        Ok(json!({"message":"已打开内置浏览器。网页加载完成后可刷新窗口列表并选中它。"}))
    }

    fn new(
        profile: String,
        url: &str,
        events: &EventLoopWindowTarget<Message>,
        tx: &EventLoopProxy<Message>,
        dir: &Path,
        team: &str,
    ) -> anyhow::Result<Self> {
        let window = WindowBuilder::new()
            .with_title(TITLE)
            .with_window_icon(Some(app_icon()?))
            .with_visible(false)
            .with_inner_size(LogicalSize::new(1150., 780.))
            .with_min_inner_size(LogicalSize::new(530., 440.))
            .build(events)?;
        let id = window.id();
        let path = dir.join("BrowserProfiles").join(&profile);
        let bar_path = dir.join("BrowserToolbar");
        std::fs::create_dir_all(&path)?;
        std::fs::create_dir_all(&bar_path)?;
        let mut context = WebContext::new(Some(path));
        let mut bar_context = WebContext::new(Some(bar_path));
        let sender = tx.clone();
        let bar = toolbar(&mut bar_context, move |command| {
            let _ = sender.send_event(Message::Browser(id, command));
        })
        .with_bounds(bounds(&window, true))
        .build_as_child(&window)?;

        let notify = |sender: EventLoopProxy<Message>| {
            move |command| {
                let _ = sender.send_event(Message::Browser(id, command));
            }
        };
        let navigating = notify(tx.clone());
        let loaded = notify(tx.clone());
        let changed = notify(tx.clone());
        let stage = Rc::new(Cell::new(Stage::Loading(fingerprint(url))));
        let starting = stage.clone();
        let progress = stage.clone();
        let document = stage.clone();
        let site = team.to_owned();
        // No workspace scripts, IPC, shared cookies or silent downloads.
        let page = WebViewBuilder::new_with_web_context(&mut context)
            .with_url(url)
            .with_devtools(false)
            .with_general_autofill_enabled(false)
            .with_navigation_handler(move |raw| {
                if origin(&raw, &site).is_none() {
                    navigating(Command::Invalid);
                    return false;
                }
                loading(&starting, &raw);
                navigating(Command::Update);
                true
            })
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| PermissionResponse::Deny)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_document_title_changed_handler(move |_| {
                if document.get() == Stage::Registered {
                    desktop_actions::set_internal(0);
                    document.set(Stage::Ready);
                    changed(Command::Update);
                }
            })
            .with_on_page_load_handler(move |event, raw| {
                match event {
                    PageLoadEvent::Started => loading(&progress, &raw),
                    PageLoadEvent::Finished
                        if progress.get() == Stage::Loading(fingerprint(&raw)) =>
                    {
                        progress.set(Stage::Ready)
                    }
                    _ => return,
                }
                loaded(Command::Update);
            })
            .with_bounds(bounds(&window, false))
            .build_as_child(&window)?;
        Ok(Self {
            page,
            bar,
            window,
            _context: context,
            _bar_context: bar_context,
            profile,
            team: team.into(),
            stage,
        })
    }

    fn update(&self) {
        let site = self
            .page
            .url()
            .ok()
            .and_then(|raw| origin(&raw, &self.team));
        let stage = self.stage.get();
        if !matches!(stage, Stage::Ready | Stage::Registered) || site.is_none() {
            self.window.set_title(TITLE);
            let _ = self.bar.evaluate_script("loading()");
            return;
        }
        if let Some(site) = site {
            self.window.set_title(&format!("{TITLE}  |  {site}"));
            let _ = self
                .bar
                .evaluate_script(&format!("showAddress({})", json!(site)));
            if stage == Stage::Ready {
                self.stage.set(Stage::Registered);
                desktop_actions::set_internal(self.window.hwnd());
            }
        }
    }

    pub fn handle(&self, command: Command) {
        match command {
            Command::Update => self.update(),
            Command::Invalid => {
                let _ = self.bar.evaluate_script("invalid()");
            }
            Command::Navigate(action) => {
                let result = match action.as_str() {
                    "back" => self.page.go_back(),
                    "forward" => self.page.go_forward(),
                    "refresh" => self.page.reload(),
                    url if origin(url, &self.team).is_some() => self.page.load_url(url),
                    _ => {
                        let _ = self.bar.evaluate_script("invalid()");
                        return;
                    }
                };
                if result.is_err() {
                    let _ = self.bar.evaluate_script("invalid()");
                } else {
                    self.focus_page();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolation_and_origin_redaction() {
        let team = "https://team.invalid:8443";
        for url in [
            "javascript:alert(1)",
            "file:///tmp/abc",
            "http://example.org/",
            "https://user:pass@example.org/",
            "https://TEAM.invalid:8443/path",
            "data:text/html,test",
            "https://team.invalid./",
            "https://team.invalid/",
            "https://@other.invalid",
            "https://other.invalid:0/",
            "https://127.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://external.invalid\\@team.invalid",
            "https:///example.org",
        ] {
            assert_eq!(origin(url, team), None, "{url}");
        }
        assert_eq!(
            origin("https://EXAMPLE.org:8443/private?id=abc#token", team).as_deref(),
            Some("https://example.org:8443")
        );
        assert_ne!(
            fingerprint("https://example.org/path"),
            fingerprint("https://example.org/other")
        );
    }

    #[test]
    #[ignore = "offline WebView2 smoke test with an isolated local toolbar"]
    fn isolated_internal_toolbar() -> anyhow::Result<()> {
        use std::time::{Duration, Instant};
        use tao::{
            event::Event,
            event_loop::{ControlFlow, EventLoopBuilder},
            platform::{run_return::EventLoopExtRunReturn, windows::EventLoopBuilderExtWindows},
        };
        let temp = tempfile::tempdir()?;
        let mut events = EventLoopBuilder::<Command>::with_user_event()
            .with_any_thread(true)
            .build();
        let window = WindowBuilder::new()
            .with_visible(false)
            .with_inner_size(LogicalSize::new(530., 440.))
            .build(&events)?;
        let mut context = WebContext::new(Some(temp.path().join("toolbar")));
        let sender = events.create_proxy();
        let bar = toolbar(&mut context, move |message| {
            let _ = sender.send_event(message);
        })
        .with_bounds(bounds(&window, true))
        .with_visible(false)
        .build_as_child(&window)?;
        let mut result = None;
        let deadline = Instant::now() + Duration::from_secs(8);
        events.run_return(|event,_,flow|{
            match event {
                Event::UserEvent(Command::Update) => {
                    let _=bar.evaluate_script(r#"
                        showAddress('https://example.invalid')
                        const urlField = document.getElementById('addr')
                        const correct = urlField.value === 'https://example.invalid'
                        const layout = document.body.scrollHeight <= innerHeight + 1 &&
                            document.body.scrollWidth <= innerWidth + 1 && urlField.clientWidth > 140
                        invalid()
                        const warned = urlField.value === '' && urlField.getAttribute('aria-invalid') === 'true'
                        loading()
                        window.ipc.postMessage(correct && layout && warned ? 'ok' : 'failed')
                    "#);
                }
                Event::UserEvent(Command::Navigate(message)) => result = Some(message),
                _ => {}
            }
            *flow = if result.is_some() || Instant::now() >= deadline {ControlFlow::Exit} else {ControlFlow::WaitUntil(deadline)};
        });
        assert_eq!(result.as_deref(), Some("ok"));
        Ok(())
    }
}
