//! Materialize a bounded copy. Never change a host ACL, follow a project
//! junction, or carry NTFS alternate data streams or hard-links into a job.
use super::super::{super::files, base};
use super::*;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
};

const LIMIT: &str = "沙箱项目超过 40,000 个条目、512 MiB、32 层或单文件 32 MiB。请缩小所选项目。";
const INVALID: &str = "沙箱无法复制项目。请检查文件占用、链接文件和目录权限。";
const RUST: &str = "沙箱需要本机默认路径中的 Rust stable x64 MSVC 工具链。";
const SDK: &str =
    "链接程序需要已安装的 Visual Studio Build Tools x64 MSVC 库及 Windows 10/11 SDK。";
const TRIPLE: &str = "x86_64-pc-windows-msvc";

fn mkdir(p: &Path) -> Result<(), String> {
    fs::create_dir(p).map_err(|_| SETUP.into())
}

struct CopyJob<'a> {
    cancel: &'a AtomicBool,
    until: Instant,
    count: u32,
    size: u64,
}

impl CopyJob<'_> {
    fn poll(&self) -> Result<(), String> {
        active(self.cancel)?;
        if Instant::now() >= self.until {
            return Err(TIMEOUT.into());
        }
        Ok(())
    }

    fn copy_project(
        &mut self,
        src: &Path,
        out: &Path,
        depth: u8,
        dependency: bool,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err(LIMIT.into());
        }
        mkdir(out)?;
        for entry in fs::read_dir(src).map_err(|_| INVALID)? {
            self.poll()?;
            self.count += 1;
            if self.count > 40_000 {
                return Err(LIMIT.into());
            }
            let entry = entry.map_err(|_| INVALID)?;
            let name = entry.file_name().into_string().map_err(|_| INVALID)?;
            let lower = name.to_ascii_lowercase();
            if matches!(lower.as_str(), "target" | "coverage" | "dist") && !dependency {
                continue;
            }
            let kind = entry.file_type().map_err(|_| INVALID)?;
            let ext = lower.rsplit_once('.').map(|p| p.1).unwrap_or_default();
            // npm dependencies often contain files like "env.js" or a
            // package such as "js-tokens". Permit ordinary code modules,
            // never hidden config files or secret-looking data files.
            let dep = dependency
                && files::component(&name)
                && ((!name.starts_with(['.', '$'])
                    && (kind.is_dir()
                        || matches!(
                            ext,
                            "node"
                                | "exe"
                                | "dll"
                                | "cmd"
                                | "ps1"
                                | "ts"
                                | "js"
                                | "mjs"
                                | "cjs"
                                | "tsx"
                                | "jsx"
                                | "css"
                        )))
                    || (kind.is_dir() && lower == ".bin"));
            if !dep && !files::allowed_name(&name) {
                continue;
            }
            let path = entry.path();
            let dst = out.join(&name);
            if kind.is_dir() {
                let _guard = files::guard(&path, false).map_err(|_| INVALID)?;
                self.copy_project(
                    &path,
                    &dst,
                    depth + 1,
                    dependency || lower == "node_modules",
                )?;
            } else if kind.is_file() {
                let asset = matches!(
                    ext,
                    "png" | "jpg" | "jpeg" | "gif" | "ico" | "webp" | "woff" | "woff2" | "wasm"
                );
                let source = matches!(
                    ext,
                    "svg"
                        | "mts"
                        | "cts"
                        | "scss"
                        | "sass"
                        | "less"
                        | "styl"
                        | "graphql"
                        | "lock"
                        | "snap"
                        | "conf"
                        | "map"
                        | "webmanifest"
                );
                if !asset && !source && !dep && !files::allowed_text(&name) {
                    continue;
                }
                let mut input = files::regular(&path, false, false, false).map_err(|_| INVALID)?;
                let len = input.metadata().map_err(|_| INVALID)?.len();
                if len > 32 * 1024 * 1024 || self.size + len > 512 * 1024 * 1024 {
                    return Err(LIMIT.into());
                }
                self.size += len;
                if !dependency && !asset {
                    let mut text = String::new();
                    input.read_to_string(&mut text).map_err(|_| INVALID)?;
                    if files::sensitive(&text) {
                        continue;
                    }
                    File::create_new(dst)
                        .and_then(|mut f| f.write_all(text.as_bytes()))
                        .map_err(|_| INVALID)?;
                } else {
                    copy(input, &dst)?;
                }
            } else {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }

    fn tool_tree(
        &self,
        src: &Path,
        dst: &Path,
        include: fn(&str) -> bool,
        depth: Option<u8>,
    ) -> Result<(), String> {
        if depth.is_some_and(|d| d > 32) {
            return Err(SETUP.into());
        }
        let _guard = files::guard(src, false).map_err(|_| SETUP)?;
        mkdir(dst)?;
        for entry in fs::read_dir(src).map_err(|_| SETUP)? {
            self.poll()?;
            let entry = entry.map_err(|_| SETUP)?;
            let name = entry.file_name().into_string().map_err(|_| SETUP)?;
            if !files::component(&name) || name.starts_with('.') {
                continue;
            }
            let kind = entry.file_type().map_err(|_| SETUP)?;
            if kind.is_dir() {
                if let Some(d) = depth {
                    self.tool_tree(&entry.path(), &dst.join(name), include, Some(d + 1))?;
                }
            } else if kind.is_file() && include(&name) {
                tool(&entry.path(), &dst.join(name))?;
            }
        }
        Ok(())
    }

    fn npm(&self, root: &Path) -> Result<Command, String> {
        let node = location("ProgramFiles")?.join("nodejs");
        let bin = root.join("bin");
        let exe = bin.join("node.exe");
        tool(&node.join("node.exe"), &exe)?;
        let modules = bin.join("node_modules");
        mkdir(&modules)?;
        let npm = modules.join("npm");
        self.tool_tree(
            &node.join("node_modules").join("npm"),
            &npm,
            |_| true,
            Some(0),
        )?;
        for name in ["npm.cmd", "npx.cmd"] {
            tool(&node.join(name), &bin.join(name))?
        }
        let mut cmd = environment(root, &exe)?;
        cmd.env("npm_config_cache", root.join("cache"))
            .env(
                "NODE_OPTIONS",
                "--preserve-symlinks --preserve-symlinks-main",
            )
            .env("npm_config_update_notifier", "false")
            .arg(npm.join("bin").join("npm-cli.js"))
            .args(["--offline", "--ignore-scripts", "--no-audit", "--no-fund"]);
        Ok(cmd)
    }

    fn cargo(&self, root: &Path, link: bool) -> Result<Command, String> {
        let rust = base()?
            .home_dir()
            .join(".rustup")
            .join("toolchains")
            .join(format!("stable-{TRIPLE}"));
        let bin = root.join("bin");
        let exe = bin.join("cargo.exe");
        self.tool_tree(
            &rust.join("bin"),
            &bin,
            |name| {
                matches!(name, "cargo.exe" | "rustc.exe" | "rustdoc.exe") || name.ends_with(".dll")
            },
            None,
        )
        .map_err(|_| RUST)?;
        let rlib = rust.join("lib").join("rustlib").join(TRIPLE);
        let inside = root.join("lib").join("rustlib").join(TRIPLE);
        fs::create_dir_all(&inside).map_err(|_| SETUP)?;
        self.tool_tree(
            &rlib.join("lib"),
            &inside.join("lib"),
            |name| !name.ends_with(".pdb"),
            Some(0),
        )?;
        let mut cmd = environment(root, &exe)?;
        cmd.env("CARGO_HOME", root.join("home"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_BUILD_JOBS", "4")
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env("CARGO_PROFILE_TEST_DEBUG", "0")
            .env("RUSTC", bin.join("rustc.exe"))
            .env("RUSTDOC", bin.join("rustdoc.exe"));
        if link {
            // The linker runs inside the same job. Provision only its
            // executable and import libraries, not user profiles or SDK config.
            let linker = bin.join("link.exe");
            let x86 = location("ProgramFiles(x86)")?;
            let sdk = latest(&x86.join(r"Windows Kits\10\Lib")).ok_or(SDK)?;
            let msvc = [x86, location("ProgramFiles")?]
                .into_iter()
                .find_map(|base| {
                    let vs = latest(&base.join("Microsoft Visual Studio"))?;
                    ["BuildTools", "Community", "Professional", "Enterprise"]
                        .iter()
                        .find_map(|v| latest(&vs.join(v).join(r"VC\Tools\MSVC")))
                })
                .ok_or(SDK)?;
            let host = msvc.join(r"bin\Hostx64\x64");
            for file in fs::read_dir(host).map_err(|_| SDK)? {
                let f = file.map_err(|_| SDK)?;
                let name = f.file_name().into_string().map_err(|_| SDK)?;
                if matches!(
                    name.as_str(),
                    "link.exe"
                        | "link.exe.config"
                        | "tbbmalloc.dll"
                        | "pgodb140.dll"
                        | "msvcdis140.dll"
                ) || name.starts_with("mspdb")
                    || name.starts_with("msobj")
                    || name.starts_with("vcruntime")
                    || name.starts_with("msvcp")
                {
                    tool(&f.path(), &bin.join(name))?;
                } else if name.len() == 4 && name.bytes().all(|c| c.is_ascii_digit()) {
                    let path = f.path().join("linkui.dll");
                    if path.is_file() {
                        mkdir(&bin.join(&name))?;
                        tool(&path, &bin.join(&name).join("linkui.dll"))?;
                    }
                }
            }
            let libs = root.join("libraries");
            mkdir(&libs)?;
            for src in [
                sdk.join(r"um\x64"),
                sdk.join(r"ucrt\x64"),
                msvc.join(r"lib\x64"),
            ] {
                for file in fs::read_dir(src).map_err(|_| SDK)? {
                    self.poll()?;
                    let f = file.map_err(|_| SDK)?;
                    let name = f.file_name().into_string().map_err(|_| SDK)?;
                    if !name.to_ascii_lowercase().ends_with(".lib") {
                        continue;
                    }
                    if f.metadata().map_err(|_| SDK)?.len() > 32 * 1024 * 1024 {
                        continue;
                    }
                    let dst = libs.join(&name);
                    if !dst.exists() {
                        tool(&f.path(), &dst)?
                    }
                }
            }
            cmd.env("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER", linker)
                .env("LIB", libs);
        }
        Ok(cmd)
    }
}

fn latest(base: &Path) -> Option<PathBuf> {
    fs::read_dir(base)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let v = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(|p| p.parse::<u32>().ok())
                .collect::<Option<Vec<_>>>()?;
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            Some((v, entry.path()))
        })
        .max()
        .map(|p| p.1)
}

fn copy(mut src: File, dst: &Path) -> Result<(), String> {
    let mut file = File::create_new(dst).map_err(|_| SETUP)?;
    io::copy(&mut src, &mut file).map_err(|_| SETUP)?;
    Ok(())
}

fn tool(src: &Path, dst: &Path) -> Result<(), String> {
    copy(
        files::regular(src, false, false, false).map_err(|_| SETUP)?,
        dst,
    )
}

pub(super) fn prepare(
    root: &Path,
    dir: &Directory,
    plan: &Plan,
    cancel: &AtomicBool,
    until: Instant,
) -> Result<Command, String> {
    if root
        .ancestors()
        .any(|p| p.as_os_str().eq_ignore_ascii_case(dir.path().as_os_str()))
    {
        return Err(INVALID.into());
    }
    let mut job = CopyJob {
        cancel,
        until,
        count: 0,
        size: 0,
    };
    job.poll()?;
    for name in ["temp", "home"] {
        mkdir(&root.join(name))?
    }
    let project = root.join("project");
    job.copy_project(dir.path(), &project, 0, false)?;
    if !project.join(plan.manifest.ok_or(SETUP)?).is_file() {
        return Err("清单中包含疑似凭据或不支持的内容，已拒绝执行。".into());
    }
    let mut cmd = match plan.executable {
        "npm" => {
            mkdir(&root.join("bin"))?;
            job.npm(root)?
        }
        "cargo" => job.cargo(
            root,
            plan.args.first() != Some(&"check") || project.join("build.rs").is_file(),
        )?,
        _ => return Err(SETUP.into()),
    };
    cmd.args(plan.args);
    job.poll()?;
    Ok(cmd)
}
