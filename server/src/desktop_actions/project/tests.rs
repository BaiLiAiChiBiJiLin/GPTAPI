use super::{perform, ProjectAction::*};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn temporary() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let canonical = dir.path().canonicalize().unwrap();
    let path = PathBuf::from(canonical.to_str().unwrap().trim_start_matches(r"\\?\"));
    (dir, path)
}

#[test]
fn local_utf8_roundtrip_only_under_selected_root() {
    let (_temp, root) = temporary();
    fs::create_dir(root.join("src")).unwrap();
    let cancel = AtomicBool::new(false);
    let mut expected = "new".to_owned();
    for text in ["第一版内容", "改写"] {
        let path = "src/测试.txt".to_string();
        let write = Write {
            expected,
            path: path.clone(),
            text: text.into(),
        };
        let result = perform(&root, &write, &cancel).unwrap();
        expected = result["version"].as_str().unwrap().to_owned();
        assert!(result["message"].is_string());
        assert_eq!(
            perform(&root, &Read { path }, &cancel).unwrap()["text"],
            text
        );
    }
    let list = perform(&root, &List { path: ".".into() }, &cancel).unwrap();
    assert_eq!(
        list,
        serde_json::json!({"entries":[{"name":"src","dir":true}]})
    );
    assert!(perform(&root, &Delete { path: "src".into() }, &cancel).is_err());
    assert_eq!(
        fs::read_to_string(root.join("src/测试.txt")).unwrap(),
        "改写"
    );
}

#[test]
fn preview_rejects_concurrent_creates_changes_deletes_and_unsafe_undo() {
    let (_temp, root) = temporary();
    let cancel = AtomicBool::new(false);
    let path = "memo.md".to_string();
    let file = root.join(&path);
    let preview = || perform(&root, &Preview { path: path.clone() }, &cancel).unwrap();
    let write = |text: &str, expected: &str| {
        perform(
            &root,
            &Write {
                path: path.clone(),
                text: text.into(),
                expected: expected.into(),
            },
            &cancel,
        )
    };
    assert_eq!(preview()["version"], "new");
    let original = "原文\r\n";
    let base = write(original, "new").unwrap();
    assert_eq!(preview()["text"], original);
    assert_eq!(preview()["version"], base["version"]);
    assert!(write("不能覆盖", "new").is_err());
    let modified = write("改写", base["version"].as_str().unwrap()).unwrap();
    assert!(write("基于旧版的编辑", base["version"].as_str().unwrap()).is_err());
    let expected = modified["version"].as_str().unwrap();
    write(original, expected).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    fs::write(&file, "另一程序改写").unwrap();
    assert!(write(original, expected).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "另一程序改写");
    fs::remove_file(&file).unwrap();
    assert!(write("不能重建", expected).is_err());
    assert!(!file.exists());
}

#[test]
fn rejects_windows_path_tricks_binary_and_unbound_actions() {
    let (_temp, root) = temporary();
    let cancel = AtomicBool::new(false);
    for name in [
        "../test.txt",
        "a/../test.txt",
        "C:temp.txt",
        r"C:\temp.txt",
        r"\\server\share\test.txt",
        r"\\?\C:\test.txt",
        "a.txt:other.txt",
        "bad./x.txt",
        "com1.txt",
        "NUL.txt",
        "lpt².txt",
        "PRN .txt",
        "CONOUT$.txt",
        "SHORT~1.txt",
        ".ssh/config.txt",
        ".git/config.txt",
        "x.env.txt",
        "a\u{202e}txt.txt",
        "file.bat",
        "file.lnk",
        "API_key.json",
        "connection.json",
        "prod.Connection.YAML",
        ".env",
        "file.exe",
        "test.txt ",
        "bad//test.txt",
    ] {
        assert!(
            perform(
                &root,
                &Write {
                    expected: "new".to_owned(),
                    path: name.into(),
                    text: "test".into()
                },
                &cancel
            )
            .is_err(),
            "{name}"
        );
    }
    assert!(fs::read_dir(root).unwrap().next().is_none());
    assert!(perform(Path::new(""), &List { path: "".into() }, &cancel).is_err());
    assert!(serde_json::from_str::<super::ProjectAction>(
        r#"{"type":"read","path":"x.txt","root":"C:"}"#
    )
    .is_err());
}

#[test]
fn never_follows_links_or_overwrites_sensitive_files() {
    let (_temp, root) = temporary();
    let (_external, other) = temporary();
    let cancel = AtomicBool::new(false);
    fs::write(other.join("a.txt"), "outside").unwrap();
    fs::hard_link(other.join("a.txt"), root.join("hard.txt")).unwrap();
    fs::write(root.join("private.txt"), "token = abc123").unwrap();
    fs::write(root.join("large.txt"), vec![b'T'; 128 * 1024 + 1]).unwrap();
    fs::write(root.join("binary.txt"), [0, 1, 2]).unwrap();
    let mut blocked = vec!["hard.txt", "private.txt", "large.txt", "binary.txt"];
    if std::os::windows::fs::symlink_dir(&other, root.join("linked")).is_ok() {
        blocked.push("linked/a.txt");
    }
    if std::os::windows::fs::symlink_file(other.join("a.txt"), root.join("link.txt")).is_ok() {
        blocked.push("link.txt");
    }
    for name in blocked {
        assert!(
            perform(&root, &Read { path: name.into() }, &cancel).is_err(),
            "{name}"
        );
        assert!(
            perform(
                &root,
                &Write {
                    expected: super::version("outside"),
                    path: name.into(),
                    text: "replace".into()
                },
                &cancel
            )
            .is_err(),
            "{name}"
        );
    }
    assert_eq!(fs::read_to_string(other.join("a.txt")).unwrap(), "outside");
    assert_eq!(
        fs::read_to_string(root.join("private.txt")).unwrap(),
        "token = abc123"
    );
    let list = perform(&root, &List { path: "".into() }, &cancel)
        .unwrap()
        .to_string();
    assert!(!list.contains("hard.txt") && !list.contains("link"));
}

#[test]
fn stops_before_side_effects_and_refuses_secrets() {
    let (_temp, root) = temporary();
    let cancel = AtomicBool::new(true);
    let action = Write {
        expected: "new".to_owned(),
        path: "new.txt".into(),
        text: "safe".into(),
    };
    assert!(perform(&root, &action, &cancel).is_err());
    let active = AtomicBool::new(false);
    for text in [
        "sk-proj-invalid-demo-only",
        "-----BEGIN PRIVATE KEY-----",
        "x\0y",
        r#"{"apiKey":"example"}"#,
        "authorization: Bearer demo",
    ] {
        assert!(perform(
            &root,
            &Write {
                expected: "new".to_owned(),
                path: "new.txt".into(),
                text: text.into()
            },
            &active
        )
        .is_err());
    }
    assert!(!root.join("new.txt").exists());
}
