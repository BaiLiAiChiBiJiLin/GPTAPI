//! Local-only project actions. The parent owns the native confirmation and
//! account checks. Never accept the project root from an IPC payload.
mod commands;
mod files;
pub(super) mod git;
mod shell;
#[cfg(feature = "team-desktop")]
pub(super) mod sources;

#[cfg(test)]
mod tests;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
fn version(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(serde::Serialize, serde::Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ProjectAction {
    List {
        path: String,
    },
    Read {
        path: String,
    },
    Preview {
        path: String,
    },
    Write {
        path: String,
        text: String,
        expected: String,
    },
    Delete {
        path: String,
    },
    Run {
        command: String,
    },
    Install {
        package: String,
    },
}

fn active(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) {
        Err("操作已停止。".into())
    } else {
        Ok(())
    }
}

pub(super) fn choose(owner: isize) -> Result<PathBuf, String> {
    let root = shell::choose(owner)?;
    files::Directory::root(&root)?;
    Ok(root)
}

pub(super) fn perform(
    root: &Path,
    action: &ProjectAction,
    cancelled: &AtomicBool,
) -> Result<Value, String> {
    active(cancelled)?;
    if let ProjectAction::Install { package } = action {
        let message = commands::install(package, cancelled)?;
        return Ok(json!({"message":message}));
    }
    let mut dir = files::Directory::root(root)?;
    match action {
        ProjectAction::List { path } => dir.list(path, cancelled),
        ProjectAction::Read { path } => {
            let text = dir.read(path)?;
            active(cancelled)?;
            Ok(json!({"version":version(&text),"text":text}))
        }
        ProjectAction::Preview { path } => {
            let previous = dir.preview(path)?;
            active(cancelled)?;
            Ok(match previous {
                Some(text) => json!({"version":version(&text),"text":text}),
                None => json!({"version":"new","text":""}),
            })
        }
        ProjectAction::Write {
            path,
            text,
            expected,
        } => {
            let created = dir.write(path, text, expected, cancelled)?;
            Ok(
                json!({"version":version(text),"message": if created { "已新建文本文件。" } else { "已更新文本文件。" }}),
            )
        }
        ProjectAction::Delete { path } => {
            dir.recycle(path, cancelled)?;
            Ok(json!({"message":"文件已移入 Windows 回收站。"}))
        }
        ProjectAction::Run { command } => {
            let text = commands::run(&dir, command, cancelled)?;
            Ok(json!({"text":text}))
        }
        ProjectAction::Install { .. } => unreachable!(),
    }
}
