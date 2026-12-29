//! Access the chosen repository and only the linked working copies this
//! account created on this device. Neither absolute paths nor git arguments
//! come from the web view.
mod cli;
pub(super) use cli::check;
#[cfg(test)]
mod tests;

use super::files::{self, Directory};
use cli::{absent, git};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

const MAIN: &str = "main";
const INVALID: &str = "参数无效，请刷新 Git 工作树后重试。";
const DENIED: &str = "工作树归属或路径已改变，请从原仓库刷新后重试。";
const STALE: &str = "提交已变化，请重新检查差异。";
const NO_HEAD: &str = "需要已创建首个提交的 Git 主工作目录。";
const RECORDS: &str = "无法访问本人创建的工作树记录。";

#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::desktop_actions) enum Action {
    List {},
    Create {
        name: String,
    },
    Status {
        tree: String,
    },
    Diff {
        tree: String,
        path: String,
        base: String,
    },
    Merge {
        tree: String,
        head: String,
        target: String,
    },
    Remove {
        tree: String,
        head: String,
    },
}

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn label(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn work_id(name: &str) -> bool {
    name.strip_prefix("gpt-api-")
        .and_then(|v| v.rsplit_once('-'))
        .is_some_and(|(slug, suffix)| {
            label(slug) && suffix.len() == 12 && suffix.bytes().all(|b| b.is_ascii_hexdigit())
        })
}
fn allowed(path: &str) -> bool {
    let mut parts = path.split('/');
    path.len() <= 512
        && parts.next_back().is_some_and(files::allowed_text)
        && parts.all(files::allowed_name)
}

impl Action {
    pub(in crate::desktop_actions) fn permissions(&self) -> Vec<&'static str> {
        match self {
            Self::Remove { .. } | Self::Merge { .. } => vec!["files", "terminal", "delete"],
            _ => vec!["files", "terminal"],
        }
    }
    pub(in crate::desktop_actions) fn describe(&self, root: &Path) -> Result<String, String> {
        let text=match self {
            Self::List{}=>"列出本机当前仓库的 Git 工作树。".into(),
            Self::Create{name} if label(name)=>format!("从当前提交建立独立分支和相邻工作目录。\n新目录名 gpt-api-{name}-随机编号\n未提交的改动不会复制。"),
            Self::Status{tree} if tree==MAIN||work_id(tree)=>format!("读取工作树的分支和变更文件列表。\n工作树 {tree}"),
            Self::Diff{tree,path,base} if (tree==MAIN||work_id(tree))&&allowed(path)&&oid(base)=>format!("读取文件的本机差异。\n工作树 {tree}\n{path}"),
            Self::Merge{tree,head,target} if work_id(tree)&&oid(head)&&oid(target)=>format!("快进合入 {tree} 的提交，主目录已跟踪的文件可能被改写或移除。\n来源 {head}\n当前主目录提交 {target}\n确认已检查全部变更。不会推送。"),
            Self::Remove{tree,head} if work_id(tree)&&oid(head)=>format!("移除相邻的干净工作目录 {tree}，保留分支和提交。此操作不会移入回收站。\n提交 {head}"),
            _=>return Err(INVALID.into())
        };
        Ok(format!("Git 项目\n{}\n\n{text}", root.display()))
    }
}

#[derive(Serialize)]
struct Tree {
    id: String,
    branch: String,
    head: String,
    path: PathBuf,
    managed: bool,
    #[serde(skip)]
    base: String,
}
struct Repo<'a> {
    root: &'a Path,
    markers: PathBuf,
    cancel: &'a AtomicBool,
}

fn as_str(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| INVALID.into())
}
fn same_path(a: &str, b: &Path) -> bool {
    a.replace('/', r"\")
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

// The per-user record is outside the repository. The only value stored is
// the commit used to create the tree. Never trust a marker inside a checkout.
fn markers(base: &Path, root: &Path, instance: &str, user: &str) -> PathBuf {
    let scope = super::version(&format!(
        "{instance}\n{user}\n{}",
        root.to_string_lossy().to_ascii_lowercase()
    ));
    base.join("GPT-API").join("GitTrees").join(&scope[..32])
}

fn marker_filename(id: &str) -> String {
    format!("{}.txt", super::version(id))
}

impl Repo<'_> {
    fn record(&self, id: &str, head: &str) -> Result<(), String> {
        let mut guards = Vec::new();
        for p in self
            .markers
            .ancestors()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if absent(p) {
                fs::create_dir(p).map_err(|_| RECORDS)?
            }
            guards.push(Directory::root(p)?);
        }
        let mut store = Directory::root(&self.markers)?;
        if !store.write(&marker_filename(id), head, "new", self.cancel)? {
            return Err(RECORDS.into());
        }
        Ok(())
    }

    fn linked(&self, id: &str) -> Result<PathBuf, String> {
        if !work_id(id) {
            return Err(INVALID.into());
        }
        let parent = self.root.parent().ok_or(INVALID)?;
        Ok(parent.join(id))
    }

    fn trees(&self) -> Result<(Vec<Tree>, usize), String> {
        let report = git(
            self.root,
            &["worktree", "list", "--porcelain", "-z"],
            self.cancel,
        )?;
        let mut trees = Vec::new();
        let mut other = 0;
        for record in report.split("\0\0").filter(|s| !s.is_empty()) {
            let field = |p: &str| record.split('\0').find_map(|l| l.strip_prefix(p));
            let reported = field("worktree ").ok_or(INVALID)?;
            let head = field("HEAD ").unwrap_or("");
            let branch = field("branch refs/heads/").unwrap_or("");
            if trees.is_empty() {
                if !same_path(reported, self.root) || !oid(head) || head.bytes().all(|b| b == b'0')
                {
                    return Err(NO_HEAD.into());
                }
                if files::sensitive(branch) || branch.chars().any(char::is_control) {
                    return Err(INVALID.into());
                }
                trees.push(Tree {
                    id: MAIN.into(),
                    managed: false,
                    head: head.into(),
                    path: self.root.to_owned(),
                    branch: branch.into(),
                    base: head.into(),
                });
                continue;
            }
            other += 1;
            let Some(id) = branch.strip_prefix("gpt-api/").filter(|id| work_id(id)) else {
                continue;
            };
            let path = self.linked(id)?;
            if !same_path(reported, &path) || !oid(head) {
                continue;
            }
            let Ok(base) = Directory::root(&self.markers)
                .and_then(|mut store| store.read(&marker_filename(id)))
            else {
                continue;
            };
            if !oid(&base) {
                continue;
            }
            trees.push(Tree {
                id: id.into(),
                branch: branch.into(),
                head: head.into(),
                path,
                managed: true,
                base,
            });
            other -= 1;
        }
        if trees.is_empty() {
            return Err(NO_HEAD.into());
        }
        Ok((trees, other))
    }

    fn list(&self, selected: &str, message: &str) -> Result<Value, String> {
        let (trees, other) = self.trees()?;
        Ok(json!({"trees":trees,"selected":selected,"message":message,"other":other}))
    }

    fn create(&self, name: &str, head: &str) -> Result<Value, String> {
        cli::inspect_tree(self.root, head, self.cancel)?;
        let id = format!(
            "gpt-api-{name}-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        );
        let path = self.linked(&id)?;
        let branch = format!("gpt-api/{id}");
        if !absent(&path) || !absent(&self.root.join(".git").join("worktrees").join(&id)) {
            return Err(DENIED.into());
        }
        self.record(&id, head)?;
        git(
            self.root,
            &[
                "worktree",
                "add",
                "--no-track",
                "--no-guess-remote",
                "-b",
                &branch,
                "--",
                as_str(&path)?,
                head,
            ],
            self.cancel,
        )?;
        self.list(&id, "已建立独立工作树。可在项目文件中选择新目录进行编辑。")
    }

    fn check_link(&self, t: &Tree) -> Result<Directory, String> {
        let dir = Directory::root(&t.path)?;
        if t.managed {
            let admin = self.root.join(".git").join("worktrees").join(&t.id);
            let _guard = files::guard(&admin, true)?;
            let meta = |path: &Path| -> Result<String, String> {
                let mut s = String::new();
                // Git for Windows hides the linked .git pointer by default.
                // Only the three fixed metadata entries use this exception.
                let file = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ.0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .open(path)
                    .map_err(|_| DENIED)?;
                files::verify(&file, path, false, true)?;
                file.take(4096).read_to_string(&mut s).map_err(|_| DENIED)?;
                Ok(s.trim_end_matches(['\r', '\n']).into())
            };
            let link = t.path.join(".git");
            if !meta(&link)?
                .strip_prefix("gitdir: ")
                .is_some_and(|g| same_path(g, &admin))
                || !same_path(&meta(&admin.join("gitdir"))?, &link)
                || meta(&admin.join("commondir"))? != "../.."
                || !absent(&admin.join("config.worktree"))
                || !absent(&admin.join("locked"))
            {
                return Err(DENIED.into());
            }
        }
        Ok(dir)
    }
    fn locate(&self, id: &str) -> Result<(Tree, Tree), String> {
        let (mut items, _) = self.trees()?;
        let main = items.remove(0);
        let tree = items.into_iter().find(|t| t.id == id).ok_or(DENIED)?;
        Ok((tree, main))
    }
    fn merge(&self, id: &str, head: &str, target: &str) -> Result<Value, String> {
        let (mut tree, main) = self.locate(id)?;
        let _lock = self.check_link(&tree)?;
        if main.branch.is_empty() || main.head != target || tree.head != head || head == target {
            return Err(STALE.into());
        }
        for t in [&main, &tree] {
            cli::ensure_clean(&t.path, self.cancel)?;
            cli::inspect_tree(&t.path, &t.head, self.cancel)?;
        }
        let fork = git(self.root, &["merge-base", head, target], self.cancel)?;
        if fork.trim() != target {
            return Err("分支已分叉，不能快进。请在 Git 中手动处理。".into());
        }
        tree.base = target.into();
        let (changes, hidden) = self.files(&tree, true)?;
        if changes.is_empty() {
            return Err("没有可审查的文件差异。".into());
        }
        if hidden > 0 {
            return Err("差异中含受限制的路径，请在 Git 中手动核对并合入。".into());
        }
        let (source, dest) = self.locate(id)?;
        if source.head != head || dest.head != target || dest.branch != main.branch {
            return Err(STALE.into());
        }
        git(
            self.root,
            &[
                "merge",
                "--ff-only",
                "--no-edit",
                "--no-stat",
                "--no-autostash",
                "--no-overwrite-ignore",
                "--",
                head,
            ],
            self.cancel,
        )?;
        self.list(MAIN, "已快进合入主目录当前分支，未向远程仓库推送。")
    }
    fn remove(&self, id: &str, head: &str) -> Result<Value, String> {
        let (tree, _) = self.locate(id)?;
        let guard = self.check_link(&tree)?;
        if tree.head != head {
            return Err(STALE.into());
        }
        cli::ensure_clean(&tree.path, self.cancel)?;
        cli::inspect_tree(&tree.path, head, self.cancel)?;
        cli::check_removal(&tree.path, self.cancel)?;
        if self.locate(id)?.0.head != head {
            return Err(STALE.into());
        }
        drop(guard);
        git(
            self.root,
            &["worktree", "remove", "--", as_str(&tree.path)?],
            self.cancel,
        )?;
        self.list(MAIN, "已移除干净的工作目录，分支和提交已保留。")
    }
}

pub(in crate::desktop_actions) fn perform(
    root: &Path,
    action: &Action,
    instance: &str,
    user: &str,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let base = directories::BaseDirs::new().ok_or(RECORDS)?;
    perform_in(
        root,
        action,
        markers(base.data_local_dir(), root, instance, user),
        cancel,
    )
}

fn perform_in(
    root: &Path,
    action: &Action,
    markers: PathBuf,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    super::active(cancel)?;
    action.describe(root)?;
    let dir = Directory::root(root)?;
    let _meta = check(&dir, cancel)?;
    let repo = Repo {
        root,
        markers,
        cancel,
    };
    let value = match action {
        Action::List {} => repo.list(MAIN, "")?,
        Action::Create { name } => repo.create(name, &repo.trees()?.0[0].head)?,
        Action::Status { tree } => repo.status(tree)?,
        Action::Diff { tree, path, base } => repo.diff(tree, path, base)?,
        Action::Merge { tree, head, target } => repo.merge(tree, head, target)?,
        Action::Remove { tree, head } => repo.remove(tree, head)?,
    };
    Ok(json!({"git":value}))
}
mod review;
