use super::*;
use serde_json::{json, Value};
use std::{fs, path::Path};

const HOME: &str = "https://team.invalid/";
const INSTANCE: &str = "80a702e3-9154-48a3-b030-d412538782a0";
const USER: &str = "a5b5000f-6a90-48bd-8c46-6a971c543ac0";
// crypto.subtle.digest('SHA-256', UTF8(JSON.stringify([instance, user])))
const SCOPE: &str = "b090952d88f5c084a5ede5e5b30b00939d0ba642dfb40705d49192d20eec00a4";

fn request(action: &str, input: Value) -> Request {
    let mut data = json!({"instance": INSTANCE, "user": USER, "scope": SCOPE, "action": action});
    if !input.is_null() {
        data["input"] = input;
    }
    Request {
        actions: None,
        home: HOME.into(),
        id: Uuid::new_v4().to_string(),
        data: data.to_string(),
    }
}

fn list(local: &Path) -> Snapshot {
    request("list", Value::Null)
        .process(local, |_| panic!("list prompted the user"))
        .unwrap()
}

fn install(text: &str) -> Request {
    request(
        "install",
        json!({"kind":"skill","id":"demo","content":text}),
    )
}

fn remove() -> Request {
    request("remove", json!({"kind":"skill","id":"demo"}))
}

#[test]
fn source_capability_and_session_are_all_required() {
    let data = request("list", Value::Null).data;
    let raw = format!("secret{USER}:{data}");
    let decode = |from: &str, msg: &str| Request::decode(HOME, from, "secret", msg);
    assert!(decode(HOME, &raw).is_some());
    for source in [
        "about:blank",
        "https://other.invalid/",
        "https://team.invalid/a",
        "https://team.invalid/?p",
        "https://team.invalid:8443/",
    ] {
        assert!(decode(source, &raw).is_none());
    }
    assert!(decode(HOME, &data).is_none());
    assert!(decode(HOME, &raw.replace(USER, "abc')")).is_none());
    assert!(decode(HOME, &raw.replace("secret", "wrong")).is_none());
    assert!(decode(HOME, &raw.repeat(3000)).is_none());
    assert!(Payload::parse(&data).is_some());
    for replacement in ["../foo", &"0".repeat(64), &SCOPE.to_uppercase()] {
        assert!(Payload::parse(&data.replace(SCOPE, replacement)).is_none());
    }
    assert!(Payload::parse(&data.replace(USER, INSTANCE)).is_none());
    assert!(Payload::parse(&data.replace(INSTANCE, USER)).is_none());
}

#[test]
fn only_fixed_actions_and_windows_safe_ids_are_accepted() {
    for id in [
        "",
        ".",
        "..",
        "../test",
        r"a\b",
        "a/b",
        "a.b",
        "id:stream",
        "_abc",
        "A",
        "id ",
        "com0",
        "lpt9",
        "nul",
        "aux",
        "prn",
        "con",
        "中文",
        &"a".repeat(49),
    ] {
        assert!(!valid_id(id), "{id}");
        assert!(Payload::parse(&install("abc").data.replace("demo", id)).is_none());
    }
    for id in ["0", "com10", "nul_1", "a-b_c", &"z".repeat(48)] {
        assert!(valid_id(id))
    }
    for req in [
        request("exec", Value::Null),
        request("open", json!({"kind":"skill","id":"demo"})),
        request("list", json!({"path":"c:/"})),
        request(
            "install",
            json!({"kind":"skill","id":"test","content":"a","path":"x"}),
        ),
        request(
            "install",
            json!({"kind":"script","id":"test","content":"a"}),
        ),
        request("remove", json!({"kind":"plugin","id":"test","content":"a"})),
        request("install", Value::Null),
        install("a\0b"),
        install(" "),
        install(&"汉".repeat(MAX_BYTES / 3 + 1)),
    ] {
        assert!(Payload::parse(&req.data).is_none());
    }
    assert!(Payload::parse(&install(&"a".repeat(MAX_BYTES)).data).is_some());
}

#[test]
fn real_directories_are_isolated_behind_native_confirmation() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let local = temp.path();
    let root = Path::new(&list(local).path).to_owned();
    assert_eq!(root.parent().unwrap(), local.join("GPT-API/workspaces"));
    assert!(root.join("skills").is_dir() && root.join("plugins").is_dir());
    let file = root.join("skills/demo/SKILL.md");
    assert!(request("open", Value::Null)
        .process(local, |_| false)
        .is_err());
    assert!(install("中文").process(local, |_| false).is_err());
    assert!(!file.exists());
    assert!(install("中文")
        .process(local, |q| q.contains("安装技能"))
        .is_ok());
    assert_eq!(fs::read_to_string(&file)?, "中文");
    let plugin = request(
        "install",
        json!({"kind":"plugin","id":"demo","content":"{\"id\":\"demo\"}"}),
    );
    assert!(plugin.process(local, |_| true).is_ok());
    assert_eq!(
        fs::read_to_string(root.join("plugins/demo/plugin.json"))?,
        "{\"id\":\"demo\"}"
    );
    assert_eq!(list(local).items.len(), 2);
    let other = directory::Directory::open(local, "https://team.invalid:8443/", SCOPE)?;
    let second = directory::Directory::open(local, HOME, &"b".repeat(64))?;
    assert!(other.snapshot()?.items.is_empty() && second.snapshot()?.items.is_empty());
    assert!(install("短")
        .process(local, |q| q.contains("替换技能"))
        .is_ok());
    assert_eq!(fs::read_to_string(&file)?, "短");
    assert!(remove().process(local, |_| false).is_err());
    assert_eq!(fs::read_to_string(&file)?, "短");
    assert!(remove().process(local, |q| q.contains("移除技能")).is_ok());
    assert!(!file.parent().unwrap().exists());
    assert_eq!(list(local).items.len(), 1);
    Ok(())
}

#[test]
fn manual_files_and_siblings_are_never_read_replaced_or_removed() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let local = temp.path();
    let root = Path::new(&list(local).path).to_owned();
    let folder = root.join("skills/demo");
    let file = folder.join("SKILL.md");
    let lock = root.join(".gpt-api.lock");
    fs::write(&lock, "occupied")?;
    assert!(install("replace").process(local, |_| true).is_err());
    assert_eq!(fs::read_to_string(&lock)?, "occupied");
    fs::remove_file(&lock)?;
    fs::create_dir(&folder)?;
    fs::write(&file, "private")?;
    assert!(list(local).items.is_empty());
    assert!(install("replace").process(local, |_| true).is_err());
    assert!(remove().process(local, |_| true).is_err());
    assert_eq!(fs::read_to_string(&file)?, "private");
    fs::rename(&folder, root.join("skills/private"))?;
    install("one").process(local, |_| true).unwrap();
    assert!(!lock.exists());
    let extra = folder.join("user.md");
    fs::write(&extra, "other")?;
    remove().process(local, |_| true).unwrap();
    assert_eq!(fs::read_to_string(extra)?, "other");
    assert!(!file.exists());
    Ok(())
}

#[test]
fn revalidate_content_after_consent_and_refuse_hardlinks() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let local = temp.path();
    let snapshot = install("one").process(local, |_| true).unwrap();
    let file = Path::new(&snapshot.path).join("skills/demo/SKILL.md");
    let alias = local.join("outside.md");
    fs::hard_link(&file, &alias)?;
    assert!(list(local).items.is_empty());
    assert!(install("two").process(local, |_| true).is_err());
    assert!(remove().process(local, |_| true).is_err());
    assert_eq!(fs::read_to_string(&alias)?, "one");
    fs::remove_file(alias)?;
    assert!(remove()
        .process(local, |_| {
            fs::write(&file, "manual").unwrap();
            true
        })
        .is_err());
    assert!(list(local).items.is_empty());
    assert!(install("three").process(local, |_| true).is_err());
    assert_eq!(fs::read_to_string(file)?, "manual");
    Ok(())
}

#[test]
fn reject_windows_reparse_points() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let local = temp.path();
    let root = Path::new(&list(local).path).to_owned();
    let target = local.join("external");
    fs::create_dir(&target)?;
    let alias = root.join("skills/demo");
    if let Err(err) = std::os::windows::fs::symlink_dir(&target, &alias) {
        if err.raw_os_error() == Some(1314) {
            // Creating symlinks requires Developer Mode or SeCreateSymbolicLinkPrivilege.
            return Ok(());
        }
        return Err(err.into());
    }
    assert!(install("test").process(local, |_| true).is_err());
    assert!(target.read_dir()?.next().is_none());
    fs::remove_dir(&alias)?;
    fs::remove_dir(root.join("skills"))?;
    std::os::windows::fs::symlink_dir(&target, root.join("skills"))?;
    assert!(directory::Directory::open(local, HOME, SCOPE).is_err());
    Ok(())
}

#[cfg(feature = "team-desktop")]
#[test]
#[ignore = "offline WebView2 integration, requires an interactive Windows session"]
fn isolated_webview_resources() -> anyhow::Result<()> {
    use axum::{response::Html, routing::get, Json, Router};
    use std::time::{Duration, Instant};
    use tao::{
        event::Event,
        event_loop::{ControlFlow, EventLoopBuilder},
        platform::{run_return::EventLoopExtRunReturn, windows::EventLoopBuilderExtWindows},
        window::WindowBuilder,
    };
    enum TestEvent {
        Request(Request),
        Finished(String),
    }

    // Use an ephemeral loopback stub and a fresh WebView profile. This test
    // cannot connect to a configured team or access the actual workspace.
    let temp = tempfile::tempdir()?;
    let local = temp.path().join("mock-local");
    fs::create_dir(&local)?;
    let mut events = EventLoopBuilder::<TestEvent>::with_user_event()
        .with_any_thread(true)
        .build();
    let done = events.create_proxy();
    let server = Router::new()
        .route("/", get(|| async {
            ([("Content-Security-Policy","default-src 'self'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'")],
             Html("<!doctype html><meta charset=utf-8><script src=/check.js></script>"))
        }))
        .route("/api/session", get(|| async {
            Json(json!({"instance_id": INSTANCE, "user": {"id": USER,"must_change":false,"key_bound":false},
                        "initialized":true, "team_available":false, "mock":true }))
        }))
        .route("/check.js", get(|| async {
            ([("Content-Type","text/javascript; charset=utf-8")], r#"
              (async () => {
                const api = window.__GPT_API_RESOURCES__
                if (!api) return 'missing-bridge'
                try { await api.request('SCOPE', 'open'); return 'gesture-bypass' }
                catch (error) { if (!error.message.includes('点击')) return 'unexpected-gesture' }
                const {items, path} = await api.request('SCOPE','list')
                if (items.length || !path.includes('mock-local')) return 'bad-directory'
                try { await api.request('0'.repeat(64),'list'); return 'wrong-account' }
                catch (error) { if (!error.message.includes('无效')) return 'unexpected-validation' }
                return typeof window.showDirectoryPicker === 'function' ? 'ok-picker' : 'ok-fallback'
              })().catch(() => 'failure').then(code => fetch('/done/' + code))
            "#.replace("SCOPE", SCOPE))
        }))
        .route("/done/{code}", get(move |axum::extract::Path(code): axum::extract::Path<String>| async move {
            let _ = done.send_event(TestEvent::Finished(code));
        }));
    let rt = tokio::runtime::Runtime::new()?;
    let socket = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let home = format!("http://{}/", socket.local_addr()?);
    rt.spawn(async move {
        let _ = axum::serve(socket, server).await;
    });
    let window = WindowBuilder::new().with_visible(false).build(&events)?;
    let mut context = wry::WebContext::new(Some(temp.path().join("mock-profile")));
    let sender = events.create_proxy();
    let view = super::super::workspace_builder(&mut context, &home, move |request| {
        let _ = sender.send_event(TestEvent::Request(request));
    })
    .with_navigation_handler(move |url| url == home)
    .with_visible(false)
    .with_focused(false)
    .build(&window)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut outcome = None;
    let mut requests = 0;
    events.run_return(|event, _, flow| {
        match event {
            Event::UserEvent(TestEvent::Request(request)) => {
                requests += 1;
                // No native confirmation, Explorer, or real user data path.
                let result = request.process(&local, |_| false);
                request.reply(&view, result);
            }
            Event::UserEvent(TestEvent::Finished(code)) => outcome = Some(code),
            _ => {}
        }
        *flow = if outcome.is_some() || Instant::now() >= deadline {
            ControlFlow::Exit
        } else {
            ControlFlow::WaitUntil(deadline)
        };
    });
    println!("WebView2 response: {outcome:?}, requests: {requests}");
    assert!(matches!(
        outcome.as_deref(),
        Some("ok-picker" | "ok-fallback")
    ));
    assert_eq!(requests, 2);
    Ok(())
}
