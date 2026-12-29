//! Fixed Git operations only. No shell, user flags, terminal prompts, external
//! hooks, config includes, filters or remote transports.
use super::super::{active, commands, files};
use std::{
    fs::File,
    io::Read,
    os::windows::{
        fs::OpenOptionsExt,
        io::AsRawHandle,
        process::{ChildExt, CommandExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::{
        JobObjects::AssignProcessToJobObject,
        Threading::{ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED},
    },
};

const FAIL: &str = "Git 操作失败。请检查提交、分支、工作树锁定状态和磁盘空间，再刷新列表。";
const CONFIG: &str = "仅支持可信的普通本机仓库。请检查 Git 配置、钩子、外部过滤器、链接或子模块。";
const TOOL: &str = "请在标准位置安装新版 Git for Windows。";
const LIMIT: u64 = 2 * 1024 * 1024;

pub(super) fn git(root: &Path, args: &[&str], cancel: &AtomicBool) -> Result<String, String> {
    active(cancel)?;
    let path = PathBuf::from(std::env::var_os("ProgramFiles").ok_or(TOOL)?).join("Git/cmd/git.exe");
    let mut cmd = commands::program(&path, root)?;
    cmd.env("GIT_CONFIG_SYSTEM", "NUL")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "--no-lazy-fetch",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "core.symlinks=false",
            "-c",
            "protocol.allow=never",
            "-c",
            "submodule.recurse=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.quotePath=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let job = commands::job()?;
    let mut child = cmd
        .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED).0)
        .spawn()
        .map_err(|_| TOOL)?;
    // SAFETY: Borrowed handles to the live, suspended child and its kill-on-close job.
    if unsafe {
        AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
    }
    .is_err()
    {
        let _ = child.kill();
        return Err(FAIL.into());
    }
    let pipe = child.stdout.take().ok_or(FAIL)?;
    let reader = thread::Builder::new()
        .spawn(move || {
            let mut bytes = Vec::new();
            pipe.take(LIMIT + 1).read_to_end(&mut bytes).map(|_| bytes)
        })
        .map_err(|_| FAIL)?;
    active(cancel)?;
    // SAFETY: The process was created suspended and assigned to our job.
    if unsafe { ResumeThread(HANDLE(child.main_thread_handle().as_raw_handle())) } != 1 {
        return Err(FAIL.into());
    }
    let start = Instant::now();
    let mutating = matches!(args, ["worktree", "add" | "remove", ..] | ["merge", ..]);
    let status = loop {
        // Once a native Git transaction has started, finish it before honoring a stop.
        if !mutating {
            active(cancel)?;
        }
        if let Some(exit) = child.try_wait().map_err(|_| FAIL)? {
            break exit;
        }
        if start.elapsed() >= Duration::from_secs(90) {
            return Err("Git 操作超时，请核对仓库状态。".into());
        }
        thread::sleep(Duration::from_millis(10));
    };
    drop(job);
    let bytes = reader.join().map_err(|_| FAIL)?.map_err(|_| FAIL)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Git 输出超过 2 MiB，请缩小工作目录或差异。".into());
    }
    if !status.success() {
        return Err(FAIL.into());
    }
    String::from_utf8(bytes).map_err(|_| "仅支持 UTF-8 的文件名和文本差异。".into())
}

pub(super) fn absent(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn safe_key(key: &str) -> bool {
    matches!(
        key,
        "core.repositoryformatversion"
            | "core.filemode"
            | "core.bare"
            | "core.logallrefupdates"
            | "core.symlinks"
            | "core.ignorecase"
            | "core.autocrlf"
            | "core.eol"
            | "core.safecrlf"
            | "user.name"
            | "user.email"
            | "extensions.objectformat"
            | "init.defaultbranch"
            | "push.default"
    ) || key.starts_with("remote.") && key.ends_with(".url")
        || key.starts_with("remote.") && key.ends_with(".fetch")
        || key.starts_with("remote.") && key.ends_with(".pushurl")
        || key.starts_with("branch.")
            && (key.ends_with(".remote")
                || key.ends_with(".merge")
                || key.ends_with(".vscode-merge-base"))
}

fn metadata_guard(meta: &Path) -> Result<File, String> {
    // Git for Windows requests directory write access when atomically updating
    // ORIG_HEAD and refs. Pin the directory against replacement nonetheless.
    let meta_dir = std::fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(meta)
        .map_err(|_| CONFIG)?;
    files::verify(&meta_dir, meta, true, true)?;
    Ok(meta_dir)
}

pub(in crate::desktop_actions::project) fn check(
    dir: &files::Directory,
    cancel: &AtomicBool,
) -> Result<Vec<File>, String> {
    let mut locks = dir.manifest(".git")?;
    let meta = dir.path().join(".git");
    locks[0] = metadata_guard(&meta)?;
    for name in [
        "commondir",
        "config.worktree",
        "objects/info/alternates",
        "objects/info/http-alternates",
        "info/sparse-checkout",
    ] {
        if !absent(&meta.join(name)) {
            return Err(CONFIG.into());
        }
    }
    for d in [
        "objects",
        "refs",
        "objects/info",
        "worktrees",
        "info",
        "refs/heads",
        "refs/heads/gpt-api",
    ] {
        let path = meta.join(d.replace('/', r"\"));
        if !absent(&path) {
            locks.push(metadata_guard(&path)?)
        }
    }
    let keys = git(
        dir.path(),
        &[
            "config",
            "--file",
            ".git/config",
            "--no-includes",
            "--name-only",
            "--list",
            "-z",
        ],
        cancel,
    )?;
    if keys.split_terminator('\0').any(|key| !safe_key(key)) {
        return Err(CONFIG.into());
    }
    let check = git(
        dir.path(),
        &["rev-parse", "--is-inside-work-tree", "--show-prefix"],
        cancel,
    )?;
    if check.trim() != "true" {
        return Err(CONFIG.into());
    }
    Ok(locks)
}

pub(super) fn inspect_tree(path: &Path, head: &str, cancel: &AtomicBool) -> Result<(), String> {
    let entries = git(path, &["ls-tree", "-r", "-z", head], cancel)?;
    if entries
        .split_terminator('\0')
        .any(|e| !e.starts_with("100644 blob ") && !e.starts_with("100755 blob "))
    {
        return Err("仓库包含符号链接或子模块，无法安全检出。".into());
    }
    Ok(())
}

pub(super) fn ensure_clean(path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let state = git(
        path,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignored=matching",
            "--ignore-submodules=none",
        ],
        cancel,
    )?;
    if !state.is_empty() {
        return Err("工作树含改动、未跟踪或已忽略的文件，请先自行处理这些内容。".into());
    }
    let tags = git(path, &["ls-files", "-v", "-z"], cancel)?;
    if tags
        .split_terminator('\0')
        .any(|entry| !entry.starts_with("H "))
    {
        return Err("暂不支持稀疏检出、跳过检查或存在冲突的工作树。".into());
    }
    Ok(())
}

// Git omits empty directories from its status output. Don't let worktree
// removal erase any extra entries, including junctions or empty folders.
pub(super) fn check_removal(path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    use std::collections::HashSet;
    const EXTRA: &str = "目录包含未跟踪的条目、空目录或链接，无法移除。";
    let files = git(path, &["ls-files", "-z", "--"], cancel)?;
    let mut tracked = HashSet::new();
    for name in files.split_terminator('\0') {
        let file = path.join(name.replace('/', r"\"));
        if !file.starts_with(path) {
            return Err(EXTRA.into());
        }
        for item in file.ancestors().take_while(|p| *p != path) {
            if !tracked.insert(item.to_path_buf()) {
                break;
            }
        }
    }
    let mut pending = vec![path.to_owned()];
    while let Some(directory) = pending.pop() {
        active(cancel)?;
        let _guard = files::guard(&directory, true)?;
        for entry in std::fs::read_dir(&directory).map_err(|_| EXTRA)? {
            let entry = entry.map_err(|_| EXTRA)?;
            let child = entry.path();
            if directory == path && entry.file_name() == ".git" {
                continue;
            }
            if !tracked.remove(&child) {
                return Err(EXTRA.into());
            }
            if entry.file_type().map_err(|_| EXTRA)?.is_dir() {
                pending.push(child);
            } else {
                files::regular(&child, false, false, false).map_err(|_| EXTRA)?;
            }
        }
    }
    if !tracked.is_empty() {
        return Err(EXTRA.into());
    }
    Ok(())
}
