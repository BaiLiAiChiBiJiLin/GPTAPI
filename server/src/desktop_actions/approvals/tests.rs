use super::*;
use crate::desktop_actions::{Actions, Job, Payload};
use serde_json::{json, Value};
use std::{
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::Instant,
};

const HOME: &str = "https://team.invalid/";
const INSTANCE: &str = "80a702e3-9154-48a3-b030-d412538782a0";
const USER: &str = "a5b5000f-6a90-48bd-8c46-6a971c543ac0";
const TASK: &str = "e0ed837f-013e-4c85-8a55-430e5c34907d";

fn wire() -> Value {
    json!({"proof":"a".repeat(64),"instance":INSTANCE,"user":USER,"task":TASK,
        "action":r#"{"kind":"project","action":{"type":"read","path":"src/工作台.ts"}}"#,
        "revision":7,"mode":"auto"})
}

fn parse(v: Value) -> Payload {
    serde_json::from_value(v).unwrap()
}
fn step(v: Value) -> Step {
    serde_json::from_value(v).unwrap()
}
fn project(action: Value) -> Step {
    step(json!({"kind":"project","action":action}))
}
fn window(action: Value) -> Step {
    step(json!({"kind":"window","id":"a".repeat(64),"browser":true,"action":action}))
}
fn read() -> Step {
    project(json!({"type":"read","path":"notes.txt"}))
}
fn session(mode: Mode) -> Session {
    let mut session = Session::default();
    session.bind("task".into(), Some(mode));
    session.choose(PathBuf::from(r"X:\test"));
    session
}
fn remember(session: &mut Session, action: &Step) {
    let grant = session
        .candidate(session.prompt(action), Choice::Remember)
        .unwrap()
        .unwrap();
    session.commit(grant);
}

#[test]
fn digest_agrees_with_the_bridge_and_legacy_steps_never_reuse_grants() {
    let payload = parse(wire());
    assert!(payload.validate().is_ok());
    // Precomputed in JS with JSON.stringify and UTF-8, including Chinese text.
    assert_eq!(
        payload.action_hash(),
        "9da56261fe8b015745029c6e41038b58cca9fc2aa120807f60d80b884572ecc0"
    );
    for (key, value) in [
        ("instance", json!(USER)),
        ("user", json!(INSTANCE)),
        ("task", json!(INSTANCE)),
        ("revision", json!(8)),
        ("mode", json!("ask")),
    ] {
        let mut change = wire();
        change[key] = value;
        let other = parse(change);
        assert_ne!(payload.action_hash(), other.action_hash());
        if key != "mode" {
            assert_ne!(payload.identity(HOME), other.identity(HOME));
        }
    }
    assert_ne!(
        payload.identity(HOME),
        payload.identity("https://other.invalid/")
    );
    for key in ["revision", "mode"] {
        let mut invalid = wire();
        invalid.as_object_mut().unwrap().remove(key);
        assert!(parse(invalid).validate().is_err());
        let mut null = wire();
        null[key] = Value::Null;
        assert!(serde_json::from_value::<Payload>(null).is_err());
    }
    let mut legacy = wire();
    legacy.as_object_mut().unwrap().remove("mode");
    legacy.as_object_mut().unwrap().remove("revision");
    let legacy = parse(legacy);
    assert_eq!(
        legacy.action_hash(),
        "35dfc3e85cf3fdddfc175824b190000c37c21753219d7cb0b4f29a97cb92f9c8"
    );
    let mut state = session(Mode::Auto);
    remember(&mut state, &read());
    state.bind(legacy.identity(HOME), legacy.mode);
    assert_eq!(state.prompt(&legacy.validate().unwrap()), Prompt::Single);
}

#[test]
fn ask_categories_are_independent_and_expire_on_all_scope_changes() {
    let mut state = session(Mode::Ask);
    let preview = project(json!({"type":"preview","path":"src/work.ts"}));
    let list = project(json!({"type":"list","path":""}));
    let version = project(json!({"type":"run","command":"git --version"}));
    let prompt = state.prompt(&read());
    assert_eq!(prompt, Prompt::Category(Group::Read));
    assert!(state.candidate(prompt, Choice::Cancel).is_err());
    assert!(state.candidate(prompt, Choice::Once).unwrap().is_none());
    assert_eq!(state.prompt(&preview), prompt);
    remember(&mut state, &preview);
    assert_eq!(state.prompt(&read()), Prompt::Approved);
    assert_eq!(state.prompt(&list), Prompt::Category(Group::List));
    assert_eq!(state.prompt(&version), Prompt::Category(Group::Versions));
    state.choose(PathBuf::from(r"X:\other"));
    assert_eq!(state.prompt(&read()), prompt);
    remember(&mut state, &read());
    state.bind("task".into(), Some(Mode::Auto));
    state.bind("task".into(), Some(Mode::Ask));
    assert_eq!(state.prompt(&read()), prompt);
    remember(&mut state, &read());
    state.bind("different".into(), Some(Mode::Ask));
    state.bind("task".into(), Some(Mode::Ask));
    assert!(state.directory().is_none());
    assert_ne!(state.prompt(&read()), Prompt::Approved);
}

#[test]
fn auto_and_full_only_allow_the_documented_subset() {
    for mode in [Mode::Auto, Mode::Full] {
        let mut state = session(mode);
        assert_eq!(state.prompt(&read()), Prompt::Enable(mode));
        remember(&mut state, &read());
        for verb in ["git", "node", "npm", "cargo", "rustc"] {
            let command = format!("{verb} --version");
            assert_eq!(
                state.prompt(&project(json!({"type":"run","command":command}))),
                Prompt::Approved
            );
        }
        for step in [
            step(json!({"kind":"targets","browser":true})),
            step(json!({"kind":"targets","browser":false})),
            window(json!({"type":"capture"})),
            window(json!({"type":"scroll","x":1,"y":1,"delta":-2})),
            window(json!({"type":"key","key":"left"})),
        ] {
            assert_eq!(
                state.prompt(&step),
                if mode == Mode::Full {
                    Prompt::Approved
                } else {
                    Prompt::Single
                }
            );
        }
        for step in [
            window(json!({"type":"click","x":1,"y":1})),
            window(json!({"type":"key","key":"backspace"})),
            window(json!({"type":"type_text","text":"test"})),
            window(json!({"type":"scroll","x":1,"y":1,"delta":100})),
            step(json!({"kind":"open","browser":"Chrome","url":"https://example.invalid/"})),
            project(json!({"type":"write","path":"test","text":"test","expected":"new"})),
            project(json!({"type":"delete","path":"test"})),
            project(json!({"type":"install","package":"Test.App"})),
            project(json!({"type":"read","path":"../other"})),
            project(json!({"type":"read","path":"C:\\other"})),
            project(json!({"type":"run","command":"git --version && echo unsafe"})),
            project(json!({"type":"run","command":"git status --short"})),
            project(json!({"type":"run","command":"cargo build"})),
        ] {
            assert_eq!(state.prompt(&step), Prompt::Single, "{step:?}");
            assert!(state.candidate(Prompt::Single, Choice::Remember).is_err());
        }
    }
}

#[test]
fn only_a_successful_job_can_commit_a_confirmation() {
    for command in [
        "poll",
        "stop",
        "resetApprovals",
        "clear",
        "logout",
        "failed",
    ] {
        let state = session(Mode::Auto);
        let grant = state
            .candidate(state.prompt(&read()), Choice::Remember)
            .unwrap();
        assert_ne!(state.prompt(&read()), Prompt::Approved);
        let actions = Actions::default();
        *actions.session.lock().unwrap() = state;
        let (tx, rx) = mpsc::channel();
        *actions.job.lock().unwrap() = Some(Job {
            id: "test".into(),
            cancel: Arc::new(AtomicBool::new(false)),
            result: rx,
            started: Instant::now(),
            grant,
        });
        let dispatch = |s| actions.dispatch(0, HOME, "test", s, || true, &mut |_| Ok(json!({})));
        if matches!(command, "clear" | "logout" | "resetApprovals") {
            dispatch(command);
        }
        tx.send(if command == "failed" {
            Err("mock denial".into())
        } else {
            Ok(json!({}))
        })
        .unwrap();
        dispatch(if command == "stop" { "stop" } else { "poll" });
        let state = actions.session.lock().unwrap();
        assert_eq!(
            state.prompt(&read()) == Prompt::Approved,
            command == "poll",
            "{command}"
        );
        assert_eq!(
            state.directory().is_none(),
            matches!(command, "clear" | "logout")
        );
    }
}
