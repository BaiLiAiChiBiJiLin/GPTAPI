use super::{active, shell};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
            FILE_SHARE_DELETE, FILE_SHARE_READ,
        },
    },
};

const MAX_TEXT: usize = 128 * 1024;
const MAX_LIST: usize = 300;
const INVALID: &str = "请选择本机项目目录下的普通文件或子目录，不能使用绝对路径、链接或特殊名称。";
const UNAVAILABLE: &str = "文件无法访问，请检查路径、文件占用和权限。";
const PRIVATE: &str = "不能访问隐藏文件、凭据、密钥或非文本文件。";
const TOO_LARGE: &str = "仅支持不超过 128 KiB 的 UTF-8 文本。";

pub(super) struct Directory {
    path: PathBuf,
    // Keep every ancestor open without delete or write sharing while using
    // any of its descendants. A junction cannot be swapped into the walk.
    guards: Vec<File>,
}

fn invalid_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

pub(super) fn component(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 768
        || name.trim() != name
        || name.ends_with('.')
        || name.contains(['\\', '/', ':', '<', '>', '"', '|', '?', '*', '~'])
        || name.chars().any(invalid_char)
    {
        return false;
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    !matches!(
        base.as_str(),
        "prn" | "aux" | "nul" | "con" | "conin$" | "conout$" | "clock$"
    ) && !["com", "lpt"].iter().any(|p| {
        base.strip_prefix(p).is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(super) fn allowed_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    component(name)
        && !name.starts_with(['.', '$'])
        && !lower
            .split(['.', '_', '-'])
            .any(|p| matches!(p, "key" | "keys" | "env" | "vault" | "credentials"))
        && !matches!(
            lower.as_str(),
            "appdata"
                | "system volume information"
                | "windows"
                | "programdata"
                | "program files"
                | "program files (x86)"
                | "ssh"
                | "keychain"
                | "vault"
        )
        // Protect connection profiles in common project configuration formats.
        && !lower.split("connection.").skip(1).any(|suffix| {
            ["json", "toml", "ini", "yaml", "yml"].iter().any(|ext| suffix.starts_with(ext))
        })
        && ![
            "credential",
            "secret",
            "privatekey",
            "private-key",
            "private_key",
            "apikey",
            "api-key",
            "api_key",
            "member-key",
            "master-key",
            "token",
            "passw",
            "passwd",
            "cookie",
            "id_rsa",
            "id_dsa",
            "id_ed25519",
            "id_ecdsa",
            ".env",
            "appsettings",
            "keyring",
            "keystore",
            "wallet",
            "auth.json",
            "keys.json",
            "login data",
            "user data",
            "keychain",
        ]
        .iter()
        .any(|x| lower.contains(x))
}

pub(super) fn allowed_text(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    allowed_name(name)
        && (matches!(
            lower.as_str(),
            "readme" | "license" | "changelog" | "makefile" | "dockerfile" | "cargo.lock"
        ) || lower.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "txt"
                    | "md"
                    | "mdx"
                    | "markdown"
                    | "csv"
                    | "rst"
                    | "json"
                    | "jsonc"
                    | "yaml"
                    | "yml"
                    | "toml"
                    | "xml"
                    | "html"
                    | "htm"
                    | "css"
                    | "scss"
                    | "less"
                    | "ts"
                    | "tsx"
                    | "js"
                    | "jsx"
                    | "mjs"
                    | "cjs"
                    | "vue"
                    | "svelte"
                    | "rs"
                    | "py"
                    | "go"
                    | "java"
                    | "kt"
                    | "swift"
                    | "c"
                    | "cpp"
                    | "cc"
                    | "h"
                    | "hpp"
                    | "cs"
                    | "sql"
                    | "php"
                    | "rb"
                    | "dart"
            )
        }))
}

// Reject whole files rather than returning fragments of recognised credentials.
// This is a backstop, not a substitute for the user's per-action approval.
pub(super) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "-----begin private key",
        "-----begin rsa private key",
        "-----begin openssh private key",
        "-----begin ec private key",
        "bearer ",
        "gho_",
        "ghs_",
        "github_pat_",
        "ghp_",
        "xoxb-",
        "sk-proj-",
        "sk-admin-",
        "aws_secret_access_key",
        "-----begin encrypted private key",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    if lower.split("sk-").skip(1).any(|s| {
        s.bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            .count()
            >= 13
    }) {
        return true;
    }
    lower.lines().any(|line| {
        let normalized: String = line
            .chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '_' | '-'))
            .collect();
        [
            "password",
            "passwd",
            "apikey",
            "accesstoken",
            "refreshtoken",
            "clientsecret",
            "privatekey",
            "secretkey",
            "authorization",
            "connectionstring",
            "databaseurl",
            "masterkey",
            "token",
            "secret",
        ]
        .iter()
        .any(|key| {
            normalized
                .split(key)
                .skip(1)
                .any(|tail| tail.starts_with([':', '=']))
        })
    })
}

pub(super) fn validate(text: &str) -> Result<(), String> {
    if text.len() > MAX_TEXT
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(TOO_LARGE.into());
    }
    if sensitive(text) {
        return Err(PRIVATE.into());
    }
    Ok(())
}

// Verify both the handle and the normalized Win32 path. Reject 8.3 aliases,
// path substitutions and special files even if filename filtering missed them.
pub(super) fn verify(
    file: &File,
    path: &Path,
    directory: bool,
    selected: bool,
) -> Result<(), String> {
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut final_path = [0u16; 1024];
    // SAFETY: The borrowed file owns the handle; both output buffers have
    // exactly the sizes expected by these Win32 calls.
    let n = unsafe {
        GetFileInformationByHandle(handle, &mut info).map_err(|_| UNAVAILABLE)?;
        GetFinalPathNameByHandleW(handle, &mut final_path, FILE_NAME_NORMALIZED)
    } as usize;
    if n == 0 || n >= final_path.len() {
        return Err(INVALID.into());
    }
    let resolved = String::from_utf16(&final_path[..n]).map_err(|_| INVALID)?;
    if !resolved
        .strip_prefix(r"\\?\")
        .is_some_and(|s| s.eq_ignore_ascii_case(&path.to_string_lossy()))
    {
        return Err(INVALID.into());
    }
    let attr = info.dwFileAttributes;
    if attr & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE).0 != 0
        || !selected && attr & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM).0 != 0
        || (attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != directory
        || !directory && (info.nNumberOfLinks != 1 || !file.metadata().is_ok_and(|m| m.is_file()))
    {
        return Err(INVALID.into());
    }
    Ok(())
}

pub(super) fn guard(path: &Path, selected: bool) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)
        .map_err(|_| UNAVAILABLE)?;
    verify(&file, path, true, selected)?;
    Ok(file)
}

pub(super) fn regular(
    path: &Path,
    edit: bool,
    create: bool,
    recycle: bool,
) -> Result<File, String> {
    let share = if edit {
        0
    } else if recycle {
        (FILE_SHARE_READ | FILE_SHARE_DELETE).0
    } else {
        FILE_SHARE_READ.0
    };
    let file = OpenOptions::new()
        .read(true)
        .write(edit)
        .create_new(create)
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|_| UNAVAILABLE)?;
    verify(&file, path, false, false)?;
    Ok(file)
}

fn read_text(file: &mut File) -> Result<String, String> {
    let mut text = String::new();
    Read::by_ref(file)
        .take(MAX_TEXT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| TOO_LARGE)?;
    validate(&text)?;
    Ok(text)
}

fn replace(file: &mut File, data: &[u8]) -> std::io::Result<()> {
    file.rewind()?;
    file.write_all(data)?;
    file.set_len(data.len() as u64)?;
    file.sync_data()
}

impl Directory {
    pub(super) fn root(root: &Path) -> Result<Self, String> {
        let raw = root.to_str().ok_or(INVALID)?;
        if raw.len() <= 3
            || !raw.as_bytes()[0].is_ascii_alphabetic()
            || raw.as_bytes()[1..3] != *b":\\"
        {
            return Err(INVALID.into());
        }
        // SAFETY: a three-character local drive path followed by a NUL.
        if unsafe { GetDriveTypeW(&HSTRING::from(&raw[..3])) } != 3 {
            return Err("请选择本机固定磁盘上的项目目录。".into());
        }
        let mut dir = Self {
            path: PathBuf::from(&raw[..3]),
            guards: vec![],
        };
        for part in raw[3..].split('\\') {
            if !component(part)
                || matches!(
                    part.to_ascii_lowercase().as_str(),
                    ".ssh"
                        | ".aws"
                        | ".azure"
                        | ".gnupg"
                        | ".kube"
                        | ".git"
                        | ".codex"
                        | ".config"
                        | ".docker"
                        | ".npm"
                        | ".cargo"
                        | ".rustup"
                        | ".env"
                        | "user data"
                        | "keychain"
                        | "credentials"
                        | "secrets"
                        | "vault"
                        | "windows"
                        | "programdata"
                        | "program files"
                        | "program files (x86)"
                        | "system volume information"
                        | "$recycle.bin"
                )
            {
                return Err(INVALID.into());
            }
            dir.path.push(part);
            dir.guards.push(guard(&dir.path, true)?);
        }
        let user = directories::BaseDirs::new().ok_or(INVALID)?;
        if [user.home_dir(), user.data_local_dir(), user.data_dir()]
            .iter()
            .any(|path| path.as_os_str().eq_ignore_ascii_case(dir.path.as_os_str()))
            || dir
                .path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("users"))
        {
            return Err(INVALID.into());
        }
        Ok(dir)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(feature = "team-desktop")]
    pub(super) fn directory_id(&self) -> Result<[u32; 3], String> {
        let file = self.guards.last().ok_or(INVALID)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: The guard owns this directory handle throughout the call.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(|_| UNAVAILABLE)?;
        Ok([
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ])
    }

    pub(super) fn manifest(&self, name: &str) -> Result<Vec<File>, String> {
        if name == ".git" {
            let git = self.path.join(name);
            let folder = guard(&git, true).map_err(|_| "请先选择普通 Git 项目根目录。")?;
            let mut config = regular(&git.join("config"), false, false, false)?;
            // Even git status may trigger clean filters or external monitors.
            // No configuration includes, alternate worktrees or filters.
            let text = read_text(&mut config)?.to_ascii_lowercase();
            if [
                "[include",
                "[filter",
                "worktree",
                "fsmonitor",
                "hookspath",
                "sshcommand",
            ]
            .iter()
            .any(|part| text.contains(part))
            {
                return Err("此仓库的 Git 配置可能调用外部程序，无法运行状态检查。".into());
            }
            return Ok(vec![folder, config]);
        }
        regular(&self.path.join(name), false, false, false)
            .map(|file| vec![file])
            .map_err(|_| format!("请先选择包含普通 {name} 文件的项目根目录。"))
    }

    fn descend(&mut self, relative: &str) -> Result<(), String> {
        if matches!(relative, "" | ".") {
            return Ok(());
        }
        for part in relative.split(['/', '\\']) {
            if !allowed_name(part) || self.guards.len() >= 64 {
                return Err(INVALID.into());
            }
            self.path.push(part);
            self.guards.push(guard(&self.path, false)?);
        }
        Ok(())
    }

    fn target(&mut self, path: &str) -> Result<PathBuf, String> {
        let name = if let Some((parent, name)) = path.rsplit_once(['/', '\\']) {
            if parent.is_empty() || parent == "." {
                return Err(INVALID.into());
            }
            self.descend(parent)?;
            name
        } else {
            path
        };
        if !allowed_text(name) {
            return Err(PRIVATE.into());
        }
        let target = self.path.join(name);
        if target.to_string_lossy().encode_utf16().count() > 1019 {
            return Err(INVALID.into());
        }
        Ok(target)
    }

    pub(super) fn list(&mut self, path: &str, cancelled: &AtomicBool) -> Result<Value, String> {
        self.descend(path)?;
        let mut entries = Vec::new();
        for item in fs::read_dir(&self.path).map_err(|_| UNAVAILABLE)? {
            active(cancelled)?;
            let item = item.map_err(|_| UNAVAILABLE)?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if !allowed_name(&name) {
                continue;
            }
            let Ok(kind) = item.file_type() else { continue };
            let dir = kind.is_dir();
            if dir {
                if guard(&item.path(), false).is_err() {
                    continue;
                }
            } else if !kind.is_file()
                || !allowed_text(&name)
                || regular(&item.path(), false, false, false).is_err()
            {
                continue;
            }
            if entries.len() == MAX_LIST {
                return Err("目录中可访问的条目超过 300 个，请指定更小的子目录。".into());
            }
            entries.push((!dir, name));
        }
        entries.sort_unstable();
        let entries: Vec<_> = entries
            .into_iter()
            .map(|(file, name)| json!({"name":name,"dir":!file}))
            .collect();
        Ok(json!({"entries":entries}))
    }

    pub(super) fn read(&mut self, path: &str) -> Result<String, String> {
        read_text(&mut regular(&self.target(path)?, false, false, false)?)
    }

    pub(super) fn preview(&mut self, path: &str) -> Result<Option<String>, String> {
        let target = self.target(path)?;
        match fs::symlink_metadata(&target) {
            Ok(_) => read_text(&mut regular(&target, false, false, false)?).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }

    pub(super) fn write(
        &mut self,
        path: &str,
        text: &str,
        expected: &str,
        cancelled: &AtomicBool,
    ) -> Result<bool, String> {
        const CONFLICT: &str = "文件自预览后已变化，未写入。请重新预览并核对差异。";
        validate(text)?;
        let target = self.target(path)?;
        // try_exists follows a symbolic link, which could itself target an
        // external network path. Never follow the untrusted final component.
        let create = match fs::symlink_metadata(&target) {
            Ok(_) => false,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => return Err(UNAVAILABLE.into()),
        };
        if create != (expected == "new") {
            return Err(CONFLICT.into());
        }
        active(cancelled)?;
        // CREATE_NEW for new files, no truncation before validating existing
        // content. The exclusive handle is retained through any rollback.
        let mut file = regular(&target, true, create, false)?;
        let old = if create {
            String::new()
        } else {
            let old = read_text(&mut file)?;
            if super::version(&old) != expected {
                return Err(CONFLICT.into());
            }
            active(cancelled)?;
            old
        };
        if replace(&mut file, text.as_bytes()).is_err() {
            if replace(&mut file, old.as_bytes()).is_err() {
                return Err("写入失败且原文恢复失败，请检查磁盘空间和文件。".into());
            }
            return Err("写入失败，请检查磁盘空间和文件。".into());
        }
        Ok(create)
    }

    pub(super) fn recycle(&mut self, path: &str, cancelled: &AtomicBool) -> Result<(), String> {
        let target = self.target(path)?;
        let mut file = regular(&target, false, false, true)?;
        read_text(&mut file)?;
        active(cancelled)?;
        shell::recycle(&target, cancelled)?;
        // The specific opened file must have moved, not merely a name that
        // was swapped between the validation and the Shell operation.
        if verify(&file, &target, false, false).is_ok() {
            return Err("文件位置未变化，请检查回收站。".into());
        }
        Ok(())
    }
}
