use super::*;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

fn git_test(path: &Path, args: &[&str]) {
    let output = Command::new(
        PathBuf::from(std::env::var_os("ProgramFiles").unwrap()).join("Git/cmd/git.exe"),
    )
    .current_dir(path)
    .env_clear()
    .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_CONFIG_GLOBAL", "NUL")
    .args([
        "-c",
        "init.defaultbranch=main",
        "-c",
        "user.name=Test",
        "-c",
        "user.email=git@example.invalid",
        "-c",
        "core.hooksPath=NUL",
    ])
    .args(args)
    .creation_flags(CREATE_NO_WINDOW.0)
    .output()
    .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Fixture {
    _temp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}
impl Fixture {
    fn repo() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = PathBuf::from(
            temp.path()
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
                .trim_start_matches(r"\\?\"),
        );
        let root = base.join("测试 project");
        fs::create_dir(&root).unwrap();
        git_test(&root, &["init", "-q"]);
        fs::write(root.join("demo.txt"), "one\n").unwrap();
        fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
        git_test(&root, &["add", "--", "demo.txt", ".gitignore"]);
        git_test(&root, &["commit", "-qm", "init"]);
        Self {
            _temp: temp,
            base,
            root,
        }
    }
    fn act(&self, action: Action) -> Result<Value, String> {
        perform_in(
            &self.root,
            &action,
            markers(&self.base, &self.root, "team", "user"),
            &AtomicBool::new(false),
        )
        .map(|v| v["git"].clone())
    }
    fn tree(&self) -> (String, PathBuf, String) {
        let v = self
            .act(Action::Create {
                name: "feature-1".into(),
            })
            .unwrap();
        let id = v["selected"].as_str().unwrap().to_owned();
        let head = v["trees"][0]["head"].as_str().unwrap().to_owned();
        assert_eq!(v["trees"][1]["id"], id);
        assert_eq!(v["trees"][1]["head"], head);
        let path = self.base.join(&id);
        assert_eq!(fs::read_to_string(path.join("demo.txt")).unwrap(), "one\n");
        (id, path, head)
    }
}

#[test]
fn worktree_edit_review_commit_merge_and_cleanup() {
    let f = Fixture::repo();
    super::super::commands::run(
        &Directory::root(&f.root).unwrap(),
        "git status --short",
        &AtomicBool::new(false),
    )
    .unwrap();
    let (id, path, base) = f.tree();
    fs::write(path.join("demo.txt"), "two\n").unwrap();
    assert_eq!(
        fs::read_to_string(f.root.join("demo.txt")).unwrap(),
        "one\n"
    );
    let report = f.act(Action::Status { tree: id.clone() }).unwrap();
    assert_eq!(report["committed"], false);
    assert_eq!(report["changes"], json!([{"path":"demo.txt","status":"M"}]));
    let delta = f
        .act(Action::Diff {
            tree: id.clone(),
            base: base.clone(),
            path: "demo.txt".into(),
        })
        .unwrap();
    assert!(delta["patch"].as_str().unwrap().contains("-one\n+two"));
    assert!(f
        .act(Action::Remove {
            tree: id.clone(),
            head: base.clone()
        })
        .is_err());
    git_test(&path, &["commit", "-qam", "worktree change"]);
    let committed = f.act(Action::Status { tree: id.clone() }).unwrap();
    assert_eq!(committed["committed"], true);
    let review = f
        .act(Action::Diff {
            tree: id.clone(),
            base: base.clone(),
            path: "demo.txt".into(),
        })
        .unwrap();
    assert_eq!(review["committed"], true);
    assert_eq!(review["patch"], delta["patch"]);
    let head = committed["head"].as_str().unwrap().to_owned();
    assert_ne!(head, base);
    assert_eq!(committed["base"], base);
    assert!(f
        .act(Action::Remove {
            tree: id.clone(),
            head: base.clone()
        })
        .is_err());
    f.act(Action::Merge {
        tree: id.clone(),
        head: head.clone(),
        target: base,
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(f.root.join("demo.txt")).unwrap(),
        "two\n"
    );
    let removed = f
        .act(Action::Remove {
            tree: id.clone(),
            head,
        })
        .unwrap();
    assert_eq!(removed["trees"].as_array().unwrap().len(), 1);
    assert!(!path.exists());
    git_test(
        &f.root,
        &["rev-parse", "--verify", &format!("refs/heads/gpt-api/{id}")],
    );
}

#[test]
fn deny_foreign_ignored_untracked_and_locked_worktrees() {
    let f = Fixture::repo();
    let (id, path, head) = f.tree();
    let remove = || Action::Remove {
        tree: id.clone(),
        head: head.clone(),
    };
    assert!(perform_in(
        &f.root,
        &remove(),
        markers(&f.base, &f.root, "team", "someone-else"),
        &AtomicBool::new(false)
    )
    .is_err());
    git_test(&f.root, &["worktree", "lock", as_str(&path).unwrap()]);
    assert!(f.act(remove()).is_err());
    git_test(&f.root, &["worktree", "unlock", as_str(&path).unwrap()]);
    fs::create_dir(path.join("empty")).unwrap();
    assert!(f.act(remove()).is_err());
    assert!(path.join("empty").is_dir());
    fs::remove_dir(path.join("empty")).unwrap();
    fs::write(path.join("ignored.txt"), "user data").unwrap();
    assert!(f.act(remove()).is_err());
    fs::rename(path.join("ignored.txt"), path.join("mine.txt")).unwrap();
    assert!(f.act(remove()).is_err());
    assert_eq!(
        fs::read_to_string(path.join("mine.txt")).unwrap(),
        "user data"
    );
}

#[test]
fn hide_restricted_paths_and_reject_credentials_and_stale_diffs() {
    let f = Fixture::repo();
    let root = &f.root;
    fs::write(root.join(".env"), "sensitive").unwrap();
    fs::write(root.join("secrets.txt"), "sensitive").unwrap();
    fs::write(root.join("new.txt"), "hello").unwrap();
    fs::write(root.join("demo.txt"), "password = ABC").unwrap();
    let changes = f.act(Action::Status { tree: MAIN.into() }).unwrap();
    assert_eq!(changes["hidden"], 2);
    assert!(!changes.to_string().contains("sensitive"));
    let diff = |path: &str| Action::Diff {
        tree: MAIN.into(),
        base: changes["base"].as_str().unwrap().into(),
        path: path.into(),
    };
    assert!(f.act(diff("demo.txt")).is_err());
    assert!(f.act(diff(".env")).is_err());
    assert!(f.act(diff("new.txt")).unwrap()["patch"]
        .as_str()
        .unwrap()
        .contains("+hello"));
    git_test(root, &["add", "--", "new.txt"]);
    git_test(root, &["commit", "-qm", "change head"]);
    assert!(f.act(diff("new.txt")).is_err());
}

#[test]
fn untrusted_configuration_and_canceled_actions_are_refused() {
    let f = Fixture::repo();
    let stop = AtomicBool::new(true);
    assert!(perform_in(&f.root, &Action::List {}, f.base.clone(), &stop).is_err());
    git_test(&f.root, &["config", "diff.test.textconv", "noop"]);
    assert!(f.act(Action::List {}).is_err());
    git_test(&f.root, &["config", "--unset", "diff.test.textconv"]);
    git_test(&f.root, &["config", "filter.test.clean", "noop"]);
    assert!(f.act(Action::List {}).is_err());
}
#[test]
fn invalid_names_and_parameters_are_never_commands() {
    for name in [
        "..",
        "-b",
        r"..\dir",
        "f.git",
        "new\nname",
        "task;whoami",
        "a:b",
        "",
    ] {
        assert!(Action::Create { name: name.into() }
            .describe(Path::new(r"C:\test"))
            .is_err());
    }
    for path in [
        "../project/a.rs",
        ".git/config",
        "prod.env",
        "secrets.txt",
        "src/private-key.txt",
        "src/file.bat",
        "src/src.rs\n",
    ] {
        assert!(!allowed(path));
    }
    assert!(allowed("src/main.rs"));
    assert!(serde_json::from_str::<Action>(r#"{"type":"list","path":"etc"}"#).is_err());
}
