//! Local, serialized actions with a fresh grant for every step.
mod approvals;
mod project;
mod windows;
use project::ProjectAction;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows::WindowAction;

type Outcome = Result<Value, String>;
pub(super) type Browser<'a> = dyn FnMut(Option<(&str, &str)>) -> Outcome + 'a;
#[cfg(feature = "team-desktop")]
pub(super) fn set_internal(hwnd: isize) {
    windows::set_internal(hwnd)
}
const REJECT: &str = "本机授权无效或已过期，请检查账号权限并重新确认。";

#[derive(Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Choose {},
    #[cfg(feature = "team-desktop")]
    PickSource {},
    #[cfg(feature = "team-desktop")]
    UseSource {
        bookmark: String,
    },
    Targets {
        browser: bool,
    },
    Open {
        browser: String,
        url: String,
    },
    Window {
        browser: bool,
        id: String,
        action: WindowAction,
    },
    Project {
        action: ProjectAction,
    },
    Git {
        action: project::git::Action,
    },
    Mcp {
        action: crate::desktop_automation::Action,
    },
}

fn category(browser: bool) -> &'static str {
    if browser {
        "browser"
    } else {
        "desktop"
    }
}
impl Step {
    fn permissions(&self) -> Vec<&'static str> {
        match self {
            Self::Choose {} => vec!["files"],
            #[cfg(feature = "team-desktop")]
            Self::PickSource {} | Self::UseSource { .. } => vec!["files"],
            Self::Git { action } => action.permissions(),
            Self::Mcp { action } => action.permissions(),
            Self::Open { .. } => vec!["browser"],
            Self::Targets { browser } => vec![category(*browser)],
            Self::Window {
                browser, action, ..
            } => {
                let mut items = vec![category(*browser)];
                if matches!(action, WindowAction::Capture) {
                    items.push("screenshot")
                }
                items
            }
            Self::Project { action } => match action {
                ProjectAction::Install { .. } => vec!["install"],
                ProjectAction::Run { .. } => vec!["files", "terminal"],
                ProjectAction::Delete { .. } => vec!["files", "delete"],
                _ => vec!["files"],
            },
        }
    }
    fn describe(&self, owner: isize, root: Option<&Path>) -> Result<String, String> {
        let result=match self{
            Self::Choose{}=>"选择要授权的项目目录".into(),
            #[cfg(feature = "team-desktop")]
            Self::PickSource{}|Self::UseSource{..}=>return Err(REJECT.into()),
            Self::Git{action}=>action.describe(root.ok_or("请先选择本机项目目录。")?)?,
            Self::Mcp{action}=>action.describe()?,
            Self::Targets{browser}=>format!("列出可操作的{}窗口标题。",if *browser{"内置浏览器、Edge 和 Chrome"}else{"桌面应用"}),
            Self::Open{browser,url}=>format!("使用 {browser} 打开网页\n{}",web_url(browser,url)?),
            Self::Window{browser,id,action}=>{
                let title=windows::list(owner)?.into_iter().find(|t|t.id==*id&&t.browser==*browser)
                    .ok_or("窗口已改变，请刷新后重新选择。")?.title;
                let detail=match action{
                    WindowAction::Capture=>"截取窗口图像。截图会交给当前工作台预览。".into(),
                    WindowAction::Click{x,y}=>format!("点击 ({x}, {y})，可能提交表单或改变数据，请核对目标。"),
                    WindowAction::Scroll{x,y,delta}=>format!("在 ({x}, {y}) 滚动 {delta} 格"),
                    WindowAction::Key{key}=>format!("按键 {key}"),
                    WindowAction::TypeText{text}=>format!("输入以下文本\n「{text}」"),
                };
                format!("{detail}\n\n目标窗口\n{title}")
            },
            Self::Project{action:ProjectAction::Install{package}}=>format!("使用 WinGet 安装软件包「{package}」到当前用户。\n安装会运行第三方软件，请核对发布者与许可。"),
            Self::Project{action}=>{
                let dir=root.ok_or("请先在本机选择项目目录。")?;
                let detail=match action{
                    ProjectAction::List{path}=>format!("列出文件和文件夹\n{path}"),
                    ProjectAction::Read{path}=>format!("读取文本文件到工作台\n{path}"),
                    ProjectAction::Preview{path}=>format!("写入前读取现有文本或检查文件是否存在\n{path}"),
                    ProjectAction::Write{path,text,..}=>{
                        let digest=hex::encode(Sha256::digest(text.as_bytes()));
                        let preview:String=text.chars().take(180).map(|c|if c.is_control(){' '}else{c}).collect();
                        format!("写入文件（存在则覆盖）\n{path}\n{} 字节 · 校验前缀 {}\n请核对工作台中的完整正文。开头预览\n{preview}",text.len(),&digest[..12])
                    },
                    ProjectAction::Delete{path}=>format!("将文件移入回收站\n{path}"),
                    ProjectAction::Run{command} if approvals::version(command)=>format!("查询已安装工具的版本\n{command}"),
                    ProjectAction::Run{command} if command=="git status --short"=>"读取当前 Git 工作区状态。".into(),
                    ProjectAction::Run{command}=>format!("运行命令\n{command}\n\n在 Windows 沙箱内运行项目副本。不会将构建产物写回原项目。"),
                    ProjectAction::Install{..}=>unreachable!(),
                };
                format!("项目目录\n{}\n\n{detail}",dir.display())
            },
        };
        if result.chars().count() > 1700
            || result
                .chars()
                .any(|c| matches!(c,'\0'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        {
            return Err("操作内容含隐藏字符或过长。".into());
        }
        Ok(result)
    }
}
fn web_url(browser: &str, raw: &str) -> Result<url::Url, String> {
    let invalid = "请选择浏览器并使用有效的 HTTPS 地址。";
    let url = url::Url::parse(raw).map_err(|_| invalid)?;
    if !matches!(browser, "内置浏览器" | "Edge" | "Chrome")
        || raw.len() > 1200
        || raw.chars().any(char::is_control)
        || url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid.into());
    }
    Ok(url)
}
fn open_browser(browser: &str, raw: &str) -> Outcome {
    let url = web_url(browser, raw)?;
    let suffix = if browser == "Edge" {
        r"Microsoft\Edge\Application\msedge.exe"
    } else {
        r"Google\Chrome\Application\chrome.exe"
    };
    let file = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|dir| PathBuf::from(dir).join(suffix))
        .find(|path| path.is_absolute() && path.is_file())
        .ok_or("未找到该浏览器，请先安装或选择另一种浏览器。")?;
    std::process::Command::new(file)
        .arg(url.as_str())
        .spawn()
        .map_err(|_| "浏览器未启动。")?;
    Ok(json!({"message":"已请求浏览器打开页面，加载后请刷新窗口列表。"}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    proof: String,
    instance: String,
    user: String,
    task: String,
    action: String,
    #[serde(default, deserialize_with = "present")]
    mode: Option<approvals::Mode>,
    #[serde(default, deserialize_with = "present")]
    revision: Option<u64>,
}

// Absence denotes the old always-ask protocol. Reject explicit nulls.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Payload {
    fn validate(&self) -> Result<Step, String> {
        if self.proof.len() != 64
            || self.mode.is_some() != self.revision.is_some()
            || self
                .revision
                .is_some_and(|n| !(1..=9_007_199_254_740_991).contains(&n))
            || !self.proof.bytes().all(|b| b.is_ascii_hexdigit())
            || [&self.instance, &self.user, &self.task]
                .iter()
                .any(|s| Uuid::parse_str(s).is_err())
        {
            return Err(REJECT.into());
        }
        let step =
            serde_json::from_str(&self.action).map_err(|_| "客户端不支持此操作，请更新后重试。")?;
        #[cfg(feature = "team-desktop")]
        match &step {
            Step::PickSource {} | Step::UseSource { .. } if self.mode.is_none() => {
                return Err(REJECT.into());
            }
            Step::UseSource { bookmark } => project::sources::validate(bookmark)?,
            _ => {}
        }
        Ok(step)
    }
    fn identity(&self, home: &str) -> String {
        let scope =
            serde_json::to_vec(&(home, &self.instance, &self.user, &self.task, self.revision))
                .unwrap();
        hex::encode(Sha256::digest(scope))
    }
    fn action_hash(&self) -> String {
        // Must match bridge.js exactly. The wire contract with the service
        // stays unchanged and no content or directory paths leave the device.
        let bytes = match (self.revision, self.mode) {
            (Some(revision), Some(mode)) => serde_json::to_vec(&(
                &self.instance,
                &self.user,
                &self.task,
                revision,
                mode,
                &self.action,
            ))
            .unwrap(),
            _ => format!("{}\n{}", self.task, self.action).into_bytes(),
        };
        hex::encode(Sha256::digest(bytes))
    }
    fn redeem(&self, home: &str, step: &Step) -> Result<(), String> {
        let payload = json!({"instance":self.instance,"user":self.user,"operations":step.permissions(),
            "action_hash":self.action_hash(),"proof":self.proof});
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| REJECT)?;
        let result = rt.block_on(async {
            let res = reqwest::Client::builder()
                .timeout(Duration::from_secs(7))
                .https_only(true)
                .retry(reqwest::retry::never())
                .redirect(reqwest::redirect::Policy::none())
                .build()?
                .post(format!("{home}api/operations/redeem"))
                .json(&payload)
                .send()
                .await?;
            if res.status() != reqwest::StatusCode::OK {
                return Ok::<bool, reqwest::Error>(false);
            }
            Ok(res.json::<Value>().await?["ok"] == true)
        });
        if !matches!(result, Ok(true)) {
            return Err(REJECT.into());
        }
        Ok(())
    }
}
struct Job {
    id: String,
    cancel: Arc<AtomicBool>,
    result: Receiver<Outcome>,
    started: Instant,
    grant: Option<approvals::Grant>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}
#[derive(Default)]
pub(super) struct Actions {
    session: Mutex<approvals::Session>,
    job: Mutex<Option<Job>>,
}
impl Actions {
    #[cfg(feature = "team-desktop")]
    pub(super) fn prepare(raw: &str) -> Outcome {
        let p: Payload = serde_json::from_str(raw).map_err(|_| REJECT)?;
        let step = p.validate()?;
        if p.mode.is_none() || p.proof != "0".repeat(64) {
            return Err(REJECT.into());
        }
        Ok(json!({"operations":step.permissions(),"action_hash":p.action_hash()}))
    }

    pub(super) fn dispatch(
        &self,
        owner: isize,
        home: &str,
        id: &str,
        data: &str,
        current: impl Fn() -> bool,
        browser: &mut Browser<'_>,
    ) -> Value {
        self.step(owner, home, id, data, current, browser)
            .unwrap_or_else(|error| json!({"error":error}))
    }
    fn step(
        &self,
        owner: isize,
        home: &str,
        id: &str,
        data: &str,
        current: impl Fn() -> bool,
        browser: &mut Browser<'_>,
    ) -> Outcome {
        let mut slot = self.job.try_lock().map_err(|_| "请等待当前操作结束。")?;
        let mut session = self.session.try_lock().map_err(|_| REJECT)?;
        if data == "stop" || data == "poll" {
            let job = slot
                .as_mut()
                .filter(|j| j.id == id)
                .ok_or("当前操作已结束。")?;
            if data == "stop" {
                job.cancel.store(true, Ordering::Release)
            }
            let result = match job.result.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return Ok(json!({"pending":true})),
                Err(TryRecvError::Disconnected) => Err("本机操作意外结束。".into()),
            };
            let cancelled = job.cancel.load(Ordering::Acquire);
            if cancelled || result.is_err() {
                session.revoke();
            } else if let Some(grant) = job.grant.take() {
                session.commit(grant);
            }
            *slot = None;
            if cancelled {
                return Err("本次操作已停止。".into());
            }
            return result;
        }
        if matches!(data, "resetApprovals" | "clear" | "logout") {
            if let Some(job) = slot.as_mut() {
                job.cancel.store(true, Ordering::Release);
                job.grant = None;
            }
            if data == "resetApprovals" {
                session.revoke();
                return Ok(json!({"cleared":true}));
            }
            *session = approvals::Session::default();
            if data == "logout" {
                return browser(None);
            }
            return Ok(json!({"cleared":true}));
        }
        let payload: Payload = serde_json::from_str(data).map_err(|_| REJECT)?;
        let action = payload.validate()?;
        // A draft may be dismissed or may target another task. Do not bind
        // its scope or change the current approval session before activation.
        #[cfg(feature = "team-desktop")]
        if matches!(action, Step::PickSource {} | Step::UseSource { .. }) {
            if slot.is_some() {
                return Err("本机已有操作正在运行。".into());
            }
            std::thread::scope(|s| s.spawn(|| payload.redeem(home, &action)).join())
                .map_err(|_| REJECT)??;
            return project::sources::apply(&mut session, home, &payload, &action, current, || {
                project::choose(owner)
            });
        }
        if let Some(job) = slot.as_ref() {
            if job.started.elapsed() < Duration::from_secs(660)
                && matches!(job.result.try_recv(), Err(TryRecvError::Empty))
            {
                return Err("本机已有操作正在运行。".into());
            }
            *slot = None;
            session.revoke();
        }
        session.bind(payload.identity(home), payload.mode);
        let root = session.directory().map(Path::to_owned);
        if matches!(action, Step::Choose {}) {
            session.revoke();
            let home = home.to_string();
            std::thread::spawn(move || payload.redeem(&home, &action))
                .join()
                .map_err(|_| REJECT)??;
            if !current() {
                return Err(REJECT.into());
            }
            let path = project::choose(owner)?;
            if !current() {
                return Err(REJECT.into());
            }
            let label = path.to_string_lossy().into_owned();
            session.choose(path);
            return Ok(json!({"root":label}));
        }
        let detail = action.describe(owner, root.as_deref())?;
        if !current() {
            return Err(REJECT.into());
        }
        let grant = session.approve(owner, &action, &detail, home)?;
        drop(session);
        if !current() {
            return Err("已取消，未执行。".into());
        }
        if let Step::Open { browser: app, url } = &action {
            if app == "内置浏览器" {
                let destination = web_url(app, url)?.to_string();
                let profile = format!("{}-{}", payload.instance, payload.user);
                let home = home.to_string();
                std::thread::spawn(move || payload.redeem(&home, &action))
                    .join()
                    .map_err(|_| REJECT)??;
                if !current() {
                    return Err(REJECT.into());
                }
                return browser(Some((&profile, &destination)));
            }
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let home = home.to_owned();
        std::thread::Builder::new()
            .name("local-task".into())
            .spawn(move || {
                let result = payload.redeem(&home, &action).and_then(|()| {
                    if cancelled.load(Ordering::Acquire) {
                        return Err("已停止。".into());
                    }
                    match action {
                        Step::Targets { browser } => {
                            let targets = windows::list(owner)?
                                .into_iter()
                                .filter(|w| w.browser == browser)
                                .collect::<Vec<_>>();
                            Ok(json!({"targets":targets}))
                        }
                        Step::Open { browser, url } => open_browser(&browser, &url),
                        Step::Mcp { action } => {
                            crate::desktop_automation::perform(&action, &cancelled)
                        }
                        Step::Git { action } => project::git::perform(
                            root.as_deref().ok_or("请先选择本机项目目录。")?,
                            &action,
                            &payload.instance,
                            &payload.user,
                            &cancelled,
                        ),
                        Step::Window {
                            browser,
                            id,
                            action,
                        } => windows::perform(owner, &id, browser, &action),
                        Step::Project { action } => project::perform(
                            root.as_deref().unwrap_or(Path::new("")),
                            &action,
                            &cancelled,
                        ),
                        Step::Choose {} => Err(REJECT.into()),
                        #[cfg(feature = "team-desktop")]
                        Step::PickSource {} | Step::UseSource { .. } => Err(REJECT.into()),
                    }
                });
                let _ = tx.send(result);
            })
            .map_err(|_| "无法启动本机操作。")?;
        *slot = Some(Job {
            id: id.to_owned(),
            cancel: stop,
            result: rx,
            started: Instant::now(),
            grant,
        });
        Ok(json!({"pending":true}))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn perms(data: Value) -> Vec<&'static str> {
        serde_json::from_value::<Step>(data).unwrap().permissions()
    }
    #[test]
    fn required_rights_are_computed_by_native_driver() {
        assert_eq!(
            perms(json!({"kind":"window","browser":true,"id":"id","action":{"type":"capture"}})),
            ["browser", "screenshot"]
        );
        assert_eq!(
            perms(
                json!({"kind":"window","browser":false,"id":"id","action":{"type":"click","x":1,"y":1}})
            ),
            ["desktop"]
        );
        assert_eq!(
            perms(json!({"kind":"project","action":{"type":"run","command":"npm test"}})),
            ["files", "terminal"]
        );
        assert_eq!(
            perms(json!({"kind":"project","action":{"type":"delete","path":"tmp"}})),
            ["files", "delete"]
        );
        assert_eq!(
            perms(json!({"kind":"project","action":{"type":"install","package":"Test.App"}})),
            ["install"]
        );
        assert!(serde_json::from_value::<Step>(json!({"kind":"choose","proof":"fake"})).is_err());
    }
    #[test]
    fn browser_rejects_commands_and_embedded_credentials() {
        for bad in [
            "file:///c:/test",
            "https://user@host/",
            "javascript:void(0)",
            "--flag",
            "http://example.org",
            "https://localhost/\n--flag",
        ] {
            assert!(web_url("Edge", bad).is_err())
        }
        assert!(web_url("other", "https://example.org").is_err());
        assert!(web_url("Chrome", "https://example.org").is_ok())
    }
}
