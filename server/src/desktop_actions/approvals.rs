//! Only local policy decisions live here. Every step still needs a fresh
//! server permit and a user gesture. Nothing is persisted across views.
mod dialog;
#[cfg(test)]
mod tests;

use super::{ProjectAction, Step, WindowAction};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Mode {
    Ask,
    Auto,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    List,
    Read,
    Versions,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::List => "列出所选项目内的文件和目录",
            Self::Read => "读取或预览所选项目内的文本文件",
            Self::Versions => "查询 Git、Node、npm、Cargo、rustc 的版本",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    Single,
    Project(Group),
    Window,
}

pub(super) fn version(command: &str) -> bool {
    matches!(
        command,
        "git --version"
            | "node --version"
            | "npm --version"
            | "cargo --version"
            | "rustc --version"
    )
}

fn inside_project(path: &str) -> bool {
    !path.is_empty()
        && path.split(['/', '\\']).all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.contains(':')
                && !part.chars().any(char::is_control)
        })
}

// This is an exact subset of the driver's checks, never a command parser.
// All path restrictions, UIA checks and permissions remain enforced later.
fn classify(step: &Step) -> Rule {
    match step {
        Step::Project { action } => match action {
            ProjectAction::List { path } if path.is_empty() || inside_project(path) => {
                Rule::Project(Group::List)
            }
            ProjectAction::Read { path } | ProjectAction::Preview { path }
                if inside_project(path) =>
            {
                Rule::Project(Group::Read)
            }
            ProjectAction::Run { command } if version(command) => Rule::Project(Group::Versions),
            _ => Rule::Single,
        },
        Step::Targets { .. } => Rule::Window,
        Step::Window { id, action, .. }
            if id.len() == 64 && id.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f')) =>
        {
            match action {
                WindowAction::Capture => Rule::Window,
                WindowAction::Scroll { delta, x, y }
                    if *x >= 0 && *y >= 0 && matches!(*delta,-6..=-1|1..=6) =>
                {
                    Rule::Window
                }
                WindowAction::Key { key }
                    if matches!(key.as_str(), "left" | "right" | "up" | "down") =>
                {
                    Rule::Window
                }
                _ => Rule::Single,
            }
        }
        _ => Rule::Single,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prompt {
    Single,
    Category(Group),
    Enable(Mode),
    Approved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Cancel,
    Once,
    Remember,
}

#[derive(Debug)]
pub(super) struct Grant {
    scope: String,
    mode: Mode,
    root: Option<PathBuf>,
    group: Option<Group>,
}

#[derive(Default)]
pub(super) struct Session {
    scope: String,
    mode: Option<Mode>,
    root: Option<PathBuf>,
    groups: Vec<Group>,
    enabled: bool,
}

impl Session {
    pub(super) fn bind(&mut self, scope: String, mode: Option<Mode>) {
        if self.scope != scope {
            *self = Self {
                scope,
                mode,
                ..Self::default()
            };
        } else if self.mode != mode {
            self.revoke();
            self.mode = mode;
        }
    }

    pub(super) fn revoke(&mut self) {
        self.groups.clear();
        self.enabled = false;
    }

    pub(super) fn choose(&mut self, path: PathBuf) {
        self.revoke();
        self.root = Some(path);
    }

    pub(super) fn directory(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    fn prompt(&self, step: &Step) -> Prompt {
        match (self.mode, classify(step)) {
            // A legacy request (mode omitted) never gets reusable approval.
            (None, _) | (_, Rule::Single) => Prompt::Single,
            (_, Rule::Project(_)) if self.root.is_none() => Prompt::Single,
            (Some(Mode::Ask), Rule::Project(group)) => {
                if self.groups.contains(&group) {
                    Prompt::Approved
                } else {
                    Prompt::Category(group)
                }
            }
            (Some(Mode::Full), _) | (Some(Mode::Auto), Rule::Project(_)) => {
                if self.enabled {
                    Prompt::Approved
                } else {
                    Prompt::Enable(self.mode.unwrap())
                }
            }
            _ => Prompt::Single,
        }
    }

    fn candidate(&self, prompt: Prompt, choice: Choice) -> Result<Option<Grant>, String> {
        let group = match (prompt, choice) {
            (Prompt::Single | Prompt::Category(_), Choice::Once) => return Ok(None),
            (Prompt::Category(group), Choice::Remember) if self.mode == Some(Mode::Ask) => {
                Some(group)
            }
            (Prompt::Enable(mode), Choice::Remember) if self.mode == Some(mode) => None,
            _ => return Err("已取消，未执行。".into()),
        };
        Ok(Some(Grant {
            scope: self.scope.clone(),
            mode: self.mode.ok_or(super::REJECT)?,
            root: self.root.clone(),
            group,
        }))
    }

    pub(super) fn approve(
        &self,
        owner: isize,
        step: &Step,
        detail: &str,
        home: &str,
    ) -> Result<Option<Grant>, String> {
        let prompt = self.prompt(step);
        if prompt == Prompt::Approved {
            return Ok(None);
        }
        self.candidate(prompt, dialog::confirm(owner, prompt, detail, home)?)
    }

    // Called only for a completed, successful job. A refused, revoked,
    // cancelled or failed request never installs a pending grant.
    pub(super) fn commit(&mut self, grant: Grant) {
        if self.scope != grant.scope || self.mode != Some(grant.mode) || self.root != grant.root {
            return;
        }
        match grant.group {
            Some(group) => {
                if !self.groups.contains(&group) {
                    self.groups.push(group);
                }
            }
            None => self.enabled = true,
        }
    }
}
