mod sandbox;

use super::{
    active,
    files::{sensitive, Directory},
};
use std::{
    io::Read,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{ResumeThread, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_SUSPENDED},
    },
};

const DENIED: &str = "仅支持清单中的完整命令，不能追加参数或使用脚本。";
const START_ERROR: &str = "无法启动程序，请检查本机是否已安装对应工具并允许当前用户使用。";
const JOB_ERROR: &str = "无法限制进程树，命令已终止。";
const OUTPUT_LIMIT: usize = 32 * 1024;

fn base() -> Result<directories::BaseDirs, String> {
    directories::BaseDirs::new().ok_or_else(|| "无法获取本机 Windows 用户目录。".into())
}

fn location(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| START_ERROR.into())
}

// Never inherit application credentials, project-local PATH entries,
// interpreter startup options or arbitrary environment overrides.
pub(super) fn program(binary: &Path, cwd: &Path) -> Result<Command, String> {
    if !binary.is_absolute() || !cwd.is_absolute() {
        return Err(DENIED.into());
    }
    let windows = location("SystemRoot")?;
    let programs = location("ProgramFiles")?;
    let system = windows.join("System32");
    let trusted = std::env::join_paths([
        system.clone(),
        windows,
        programs.join("Git/cmd"),
        programs.join("nodejs"),
        base()?.home_dir().join(".cargo/bin"),
    ])
    .map_err(|_| START_ERROR)?;
    let mut cmd = Command::new(binary);
    cmd.current_dir(cwd).env_clear();
    for name in [
        "SystemRoot",
        "SystemDrive",
        "WINDIR",
        "TEMP",
        "TMP",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
        "CommonProgramFiles",
        "PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS",
        "OS",
    ] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.env("PATH", trusted)
        .env("PATHEXT", ".EXE;.COM;.CMD;.BAT")
        .env("COMSPEC", system.join("cmd.exe"))
        .env("NoDefaultCurrentDirectoryInExePath", "1")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("CARGO_NET_OFFLINE", "true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("NO_COLOR", "1");
    Ok(cmd)
}

struct Plan {
    executable: &'static str,
    args: &'static [&'static str],
    manifest: Option<&'static str>,
}

fn plan(command: &str) -> Result<Plan, String> {
    let (executable, args, manifest): (_, &'static [&str], _) = match command {
        "git --version" => ("git", &["--version"], None),
        "git status --short" => (
            "git",
            &[
                "--no-optional-locks",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=NUL",
                "status",
                "--short",
                "--ignore-submodules=all",
            ],
            Some(".git"),
        ),
        "cargo --version" => ("cargo", &["--version"], None),
        "rustc --version" => ("rustc", &["--version"], None),
        "cargo check" => (
            "cargo",
            &["check", "--locked", "--offline"],
            Some("Cargo.toml"),
        ),
        "cargo build" => (
            "cargo",
            &["build", "--locked", "--offline"],
            Some("Cargo.toml"),
        ),
        "cargo build --release" => (
            "cargo",
            &["build", "--release", "--locked", "--offline"],
            Some("Cargo.toml"),
        ),
        "cargo test" => (
            "cargo",
            &["test", "--locked", "--offline"],
            Some("Cargo.toml"),
        ),
        "cargo run" => (
            "cargo",
            &["run", "--locked", "--offline"],
            Some("Cargo.toml"),
        ),
        "node --version" => ("node", &["--version"], None),
        "npm --version" => ("npm", &["--version"], None),
        "npm run build" => ("npm", &["run", "build"], Some("package.json")),
        "npm run dev" => ("npm", &["run", "dev"], Some("package.json")),
        "npm test" => ("npm", &["test"], Some("package.json")),
        "npm start" => ("npm", &["start"], Some("package.json")),
        _ => return Err(DENIED.into()),
    };
    Ok(Plan {
        executable,
        args,
        manifest,
    })
}

pub(super) fn run(dir: &Directory, command: &str, cancel: &AtomicBool) -> Result<String, String> {
    let plan = plan(command)?;
    let _manifest = match (plan.executable, plan.manifest) {
        ("npm" | "cargo", Some(name)) => {
            let _lock = dir.manifest(name)?;
            return sandbox::run(dir, &plan, cancel);
        }
        ("git", Some(".git")) => super::git::check(dir, cancel)?,
        (_, None) => Vec::new(),
        _ => return Err(DENIED.into()),
    };
    let programs = location("ProgramFiles")?;
    let binary = match plan.executable {
        "cargo" | "rustc" => base()?
            .home_dir()
            .join(".cargo/bin")
            .join(format!("{}.exe", plan.executable)),
        "git" => programs.join("Git/cmd/git.exe"),
        "node" | "npm" => programs.join("nodejs/node.exe"),
        _ => return Err(DENIED.into()),
    };
    // A version query must not select Rust toolchains, npm configuration or
    // DLLs from the project. Git status alone needs the real repository.
    let system = location("SystemRoot")?.join("System32");
    let cwd = if plan.manifest.is_some() {
        dir.path()
    } else {
        &system
    };
    let mut cmd = program(&binary, cwd)?;
    if plan.executable == "npm" {
        // Run the known npm CLI via node.exe, never resolve npm.cmd in a shell.
        cmd.arg(programs.join("nodejs/node_modules/npm/bin/npm-cli.js"))
            .args(["--offline", "--ignore-scripts", "--no-audit", "--no-fund"]);
    }
    cmd.args(plan.args);
    execute(cmd, false, Duration::from_secs(120), cancel)
}

fn installer(package: &str) -> Result<Command, String> {
    if !package.contains('.')
        || package.len() > 128
        || !package.split('.').all(|part| {
            part.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
    {
        return Err("请输入准确的 WinGet 软件包 ID，例如 Microsoft.VisualStudioCode。".into());
    }
    let binary = base()?
        .data_local_dir()
        .join("Microsoft/WindowsApps/winget.exe");
    let mut cmd = program(&binary, &location("SystemRoot")?.join("System32"))?;
    cmd.args([
        "install",
        "--id",
        package,
        "--exact",
        "--source",
        "winget",
        "--scope",
        "user",
        "--interactive",
        "--no-upgrade",
    ]);
    Ok(cmd)
}

pub(super) fn install(package: &str, cancel: &AtomicBool) -> Result<String, String> {
    execute(installer(package)?, true, Duration::from_secs(600), cancel)
}

// The first thread starts suspended. Do not permit even a short-lived command
// to launch an untracked child before joining our kill-on-close Windows job.
pub(super) fn job() -> Result<OwnedHandle, String> {
    unsafe {
        let raw = CreateJobObjectW(None, None).map_err(|_| JOB_ERROR)?;
        // SAFETY: CreateJobObjectW returned a fresh owned handle.
        let owned = OwnedHandle::from_raw_handle(raw.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
        .map_err(|_| JOB_ERROR)?;
        Ok(owned)
    }
}

fn drain(mut pipe: impl Read + Send + 'static, tx: mpsc::Sender<Vec<u8>>) -> Result<(), String> {
    thread::Builder::new()
        .spawn(move || {
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n.min(OUTPUT_LIMIT + 1 - data.len())]);
            }
            let _ = tx.send(data);
        })
        .map_err(|_| JOB_ERROR)?;
    Ok(())
}

fn display(mut bytes: Vec<u8>, code: i32) -> String {
    let truncated = bytes.len() > OUTPUT_LIMIT;
    bytes.truncate(OUTPUT_LIMIT);
    let text = String::from_utf8_lossy(&bytes);
    if sensitive(&text) {
        return format!("退出码 {code}。输出可能包含凭据，已隐藏。");
    }
    let mut value = format!("退出码 {code}\n");
    for c in text.chars() {
        // Leave room for the truncation marker and isolation status.
        if value.len() + c.len_utf8() > OUTPUT_LIMIT - 128 {
            value.push_str("\n[输出已截断]");
            return value;
        }
        if !c.is_control() || matches!(c, '\n' | '\t') {
            value.push(c);
        }
    }
    if truncated {
        value.push_str("\n[输出已截断]");
    }
    value
}

fn execute(
    mut cmd: Command,
    interactive: bool,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, String> {
    active(cancel)?;
    let job = job()?;
    let flags = if interactive {
        CREATE_NEW_CONSOLE
    } else {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        CREATE_NO_WINDOW
    };
    let mut child = cmd
        .creation_flags((flags | CREATE_SUSPENDED).0)
        .spawn()
        .map_err(|_| START_ERROR)?;
    // SAFETY: all handles are borrowed from live owners. On any failure
    // before assignment the suspended process must be terminated explicitly.
    let assigned = unsafe {
        AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
    };
    if assigned.is_err() {
        let _ = child.kill();
        return Err(JOB_ERROR.into());
    }
    let (tx, rx) = mpsc::channel();
    if !interactive {
        drain(child.stdout.take().ok_or(JOB_ERROR)?, tx.clone())?;
        drain(child.stderr.take().ok_or(JOB_ERROR)?, tx.clone())?;
    }
    drop(tx);
    active(cancel)?;
    // SAFETY: this is the sole initial thread of our suspended child.
    if unsafe { ResumeThread(HANDLE(child.main_thread_handle().as_raw_handle())) } != 1 {
        return Err(JOB_ERROR.into());
    }
    let started = Instant::now();
    let status = loop {
        active(cancel)?;
        if let Some(result) = child.try_wait().map_err(|_| JOB_ERROR)? {
            break result;
        }
        if started.elapsed() >= timeout {
            return Err("执行超时，已停止进程树。请核对已产生的文件和安装状态。".into());
        }
        thread::sleep(Duration::from_millis(40));
    };
    drop(job);
    if interactive {
        return if status.success() {
            Ok("WinGet 已完成，请在 Windows 中核对安装结果。".into())
        } else {
            Err("WinGet 未完成安装，请检查软件包 ID、用户级安装支持和许可确认。".into())
        };
    }
    let mut output = Vec::new();
    for _ in 0..2 {
        let data = rx
            .recv_timeout(Duration::from_secs(1))
            .map_err(|_| JOB_ERROR)?;
        output.extend(data);
        output.push(b'\n');
    }
    Ok(display(output, status.code().unwrap_or(-1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn commands_have_no_argument_or_shell_escape() {
        for raw in [
            "",
            "cmd /c echo 1",
            "cargo run -- --delete",
            "cargo test & whoami",
            "cargo build\ncargo install",
            "npm install",
            "npm run other",
            "winget install Test.App",
            "git status --short -C ..",
            "node -e alert",
            "rustc --version ",
            "cargo +nightly run",
        ] {
            assert!(plan(raw).is_err(), "{raw:?}");
        }
        assert_eq!(
            plan("cargo run").unwrap().args,
            ["run", "--locked", "--offline"]
        );
        assert_eq!(plan("npm run dev").unwrap().manifest, Some("package.json"));
        let folder = tempfile::tempdir().unwrap();
        assert!(program(Path::new("node.exe"), folder.path()).is_err());
    }

    #[test]
    fn winget_arguments_are_exact_user_scoped_and_interactive_without_launching() {
        for invalid in [
            "test",
            "../app",
            "bad..id",
            "-s.winget",
            "test.app/other",
            "test.exe --silent",
            "test.app\n",
            "Test.App&calc",
            "one.my*",
            "App.Name;",
        ] {
            assert!(installer(invalid).is_err());
        }
        let cmd = installer("Microsoft.VisualStudioCode").unwrap();
        assert!(Path::new(cmd.get_program()).ends_with("Microsoft/WindowsApps/winget.exe"));
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "install",
                "--id",
                "Microsoft.VisualStudioCode",
                "--exact",
                "--source",
                "winget",
                "--scope",
                "user",
                "--interactive",
                "--no-upgrade"
            ]
        );
    }

    // The subprocess fixture runs just this test in our own test binary.
    #[test]
    fn child_fixture() {
        match std::env::var("GPT_API_TEST_FIXTURE").as_deref() {
            Ok("sleep") => thread::sleep(Duration::from_secs(15)),
            Ok("output") => {
                println!("{}", "x".repeat(OUTPUT_LIMIT * 3));
                eprintln!("{}", "y".repeat(OUTPUT_LIMIT * 3));
            }
            _ => {}
        }
    }

    fn fixture(mode: &str) -> Command {
        let exe = std::env::current_exe().unwrap();
        let mut child = program(&exe, exe.parent().unwrap()).unwrap();
        child
            .args([
                "--exact",
                "desktop_actions::project::commands::tests::child_fixture",
                "--nocapture",
            ])
            .env("GPT_API_TEST_FIXTURE", mode);
        child
    }

    #[test]
    fn process_output_is_drained_limited_and_redacted() {
        let text = execute(
            fixture("output"),
            false,
            Duration::from_secs(10),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(
            text.starts_with("退出码 0") && text.contains("截断") && text.len() <= OUTPUT_LIMIT
        );
        let secret = display(b"authorization: Bearer do-not-display".to_vec(), 1);
        assert!(secret.contains("已隐藏") && !secret.contains("do-not-display"));
    }

    #[test]
    fn process_timeout_and_cancellation_stop_suspended_job_tree() {
        let started = Instant::now();
        let cancel = AtomicBool::new(false);
        let timeout =
            execute(fixture("sleep"), false, Duration::from_millis(150), &cancel).unwrap_err();
        assert!(timeout.contains("超时"));
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(150));
                cancel.store(true, Ordering::Release);
            });
            let stopped =
                execute(fixture("sleep"), false, Duration::from_secs(5), &cancel).unwrap_err();
            assert!(stopped.contains("停止"));
        });
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
