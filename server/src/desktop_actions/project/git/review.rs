use super::{allowed, files, git, json, Repo, Tree, Value, DENIED, INVALID, STALE};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Change {
    path: String,
    status: String,
}

impl Repo<'_> {
    pub(super) fn files(&self, t: &Tree, committed: bool) -> Result<(Vec<Change>, usize), String> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=all",
            "--name-status",
            "-z",
            &t.base,
        ];
        if committed {
            args.push(&t.head);
        }
        args.push("--");
        let diff = git(&t.path, &args, self.cancel)?;
        let untracked = if committed {
            String::new()
        } else {
            git(
                &t.path,
                &["ls-files", "--others", "--exclude-standard", "-z", "--"],
                self.cancel,
            )?
        };
        let mut changes = Vec::new();
        let mut hidden = 0;
        let mut push = |path: &str, status: &str| {
            if !allowed(path) || files::sensitive(path) || !matches!(status, "A" | "M" | "D" | "?")
            {
                hidden += 1
            } else {
                changes.push(Change {
                    path: path.into(),
                    status: status.into(),
                })
            }
        };
        let mut split = diff.split_terminator('\0');
        while let Some(status) = split.next() {
            push(split.next().ok_or(INVALID)?, status)
        }
        for path in untracked.split_terminator('\0') {
            push(path, "?")
        }
        if changes.len() > 500 {
            return Err("变更超过 500 个文件，请拆分后再审查。".into());
        }
        Ok((changes, hidden))
    }

    fn selected(&self, id: &str) -> Result<(Tree, String), String> {
        let (mut trees, _) = self.trees()?;
        let target = trees[0].head.clone();
        let pos = trees.iter().position(|tree| tree.id == id).ok_or(DENIED)?;
        Ok((trees.swap_remove(pos), target))
    }
    pub(super) fn status(&self, id: &str) -> Result<Value, String> {
        let (mut tree, target) = self.selected(id)?;
        let _guard = self.check_link(&tree)?;
        let committed = tree.managed && super::cli::ensure_clean(&tree.path, self.cancel).is_ok();
        if committed {
            tree.base.clone_from(&target);
        }
        let (changes, hidden) = self.files(&tree, committed)?;
        Ok(
            json!({"selected":id,"target":target,"head":tree.head,"base":tree.base,"changes":changes,"hidden":hidden,"committed":committed}),
        )
    }
    pub(super) fn diff(&self, id: &str, path: &str, base: &str) -> Result<Value, String> {
        let (mut tree, target) = self.selected(id)?;
        let mut dir = self.check_link(&tree)?;
        let committed = tree.managed && super::cli::ensure_clean(&tree.path, self.cancel).is_ok();
        if committed {
            tree.base = target;
        }
        if tree.base != base {
            return Err(STALE.into());
        }
        let (changes, _) = self.files(&tree, committed)?;
        let entry = changes.iter().find(|item| item.path == path).ok_or(STALE)?;
        let patch = if entry.status == "?" {
            let content = dir.read(path)?;
            let mut new = format!(
                "--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
                content.lines().count()
            );
            for line in content.lines() {
                new.push('+');
                new.push_str(line);
                new.push('\n')
            }
            if !content.is_empty() && !content.ends_with('\n') {
                new.push_str("\\ No newline at end of file\n")
            }
            new
        } else {
            if entry.status != "D" {
                dir.read(path)?;
            }
            let mut args = vec![
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--no-color",
                "--ignore-submodules=all",
                base,
            ];
            if committed {
                args.push(&tree.head);
            }
            args.extend(["--", path]);
            git(&tree.path, &args, self.cancel)?
        };
        files::validate(&patch)?;
        if patch.lines().any(|s| s.starts_with("Binary files ")) {
            return Err("无法预览二进制文件。".into());
        }
        Ok(
            json!({"patch":patch,"selected":id,"head":tree.head,"base":tree.base,"committed":committed}),
        )
    }
}
