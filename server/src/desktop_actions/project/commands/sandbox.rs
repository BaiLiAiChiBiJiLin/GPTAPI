//! Execute npm and Cargo project code only in a disposable Windows AppContainer.
mod native;
mod stage;

use super::{active, location, Directory, Plan};
use native::Profile;
use std::{
    path::Path,
    process::Command,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const TIMEOUT: &str = "沙箱已超时，已停止执行。";
const SETUP: &str = "无法准备项目沙箱。请确认所需的本地工具已安装，并检查项目大小及受限文件。";
fn environment(root: &Path, exe: &Path) -> Result<Command, String> {
    let win = location("SystemRoot")?;
    let system = win.join("System32");
    let bin = root.join("bin");
    let temp = root.join("temp");
    let home = root.join("home");
    let path = std::env::join_paths([bin, system.clone(), win]).map_err(|_| SETUP)?;
    let mut cmd = Command::new(exe);
    cmd.env_clear().current_dir(root.join("project"));
    for key in [
        "SystemRoot",
        "SystemDrive",
        "WINDIR",
        "PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS",
        "OS",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.env("PATH", path)
        .env("PATHEXT", ".EXE;.COM;.CMD;.BAT")
        .env("COMSPEC", system.join("cmd.exe"))
        .env("NoDefaultCurrentDirectoryInExePath", "1")
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("TMP", &temp)
        .env("TEMP", &temp)
        // Windows appends Packages/<SID name>/AC to LOCALAPPDATA for
        // AppContainer children, including link.exe's temporary files.
        .env("APPDATA", &home)
        .env("LOCALAPPDATA", super::base()?.data_local_dir())
        .env("NO_COLOR", "1")
        .env("CI", "true");
    Ok(cmd)
}

pub(super) fn run(dir: &Directory, plan: &Plan, cancel: &AtomicBool) -> Result<String, String> {
    active(cancel)?;
    let until = Instant::now() + Duration::from_secs(120);
    let profile = Profile::new()?;
    let root = profile.directory()?;
    let cmd = stage::prepare(&root, dir, plan, cancel, until)?;
    let result = profile.execute(&cmd, cancel, until)?;
    Ok(format!(
        "{result}\n[Windows AppContainer · 无网络能力 · 项目副本未回写]"
    ))
}

#[cfg(test)]
mod tests;
