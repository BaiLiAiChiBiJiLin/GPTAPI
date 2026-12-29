//! One disposable AppContainer per invocation. The only writable paths we
//! prepare live in its own Windows profile. Never grant access to host paths.
use super::super::{active, display, drain, job, JOB_ERROR};
use std::{
    io,
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    process::Command,
    sync::{atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{
            DuplicateHandle, LocalFree, DUPLICATE_SAME_ACCESS, HANDLE, HLOCAL, WAIT_OBJECT_0,
            WAIT_TIMEOUT,
        },
        Security::{
            Authorization::ConvertSidToStringSidW,
            EqualSid, FreeSid, GetTokenInformation,
            Isolation::{
                CreateAppContainerProfile, DeleteAppContainerProfile, GetAppContainerFolderPath,
            },
            TokenAppContainerSid, TokenCapabilities, TokenIsAppContainer, PSID,
            SECURITY_CAPABILITIES, TOKEN_APPCONTAINER_INFORMATION, TOKEN_QUERY,
        },
        System::{
            Com::CoTaskMemFree,
            JobObjects::{
                JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation,
                SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_UI_RESTRICTIONS,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
                JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
                JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
                JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
                JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
                JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
            },
            Threading::{
                CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess,
                GetExitCodeProcess, InitializeProcThreadAttributeList, OpenProcessToken,
                ResumeThread, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW,
                CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT,
                LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_USESTDHANDLES, STARTUPINFOEXW,
                STARTUPINFOW,
            },
        },
    },
};

const ERROR: &str = "无法建立 Windows AppContainer 隔离，已阻止命令执行。";

fn win_err(e: windows::core::Error) -> String {
    format!("{ERROR} (0x{:08x})", e.code().0)
}

pub(super) struct Profile {
    name: HSTRING,
    sid: PSID,
}

impl Profile {
    pub(super) fn new() -> Result<Self, String> {
        let name = HSTRING::from(format!("GPTAPI.Job.{}", uuid::Uuid::new_v4().simple()));
        // SAFETY: Owned NUL-terminated name, no network, device or other
        // capabilities. Existing profiles are not reused or removed.
        let sid =
            unsafe { CreateAppContainerProfile(&name, &name, &name, None) }.map_err(win_err)?;
        Ok(Self { name, sid })
    }

    pub(super) fn directory(&self) -> Result<PathBuf, String> {
        let mut display = PWSTR::null();
        // SAFETY: API-owned strings use the two distinct allocators specified
        // by ConvertSidToStringSidW and GetAppContainerFolderPath.
        unsafe {
            ConvertSidToStringSidW(self.sid, &mut display).map_err(win_err)?;
            let result = GetAppContainerFolderPath(display);
            let _ = LocalFree(Some(HLOCAL(display.0.cast())));
            let path = result.map_err(win_err)?;
            let root = path.to_string();
            CoTaskMemFree(Some(path.0.cast()));
            let root = PathBuf::from(root.map_err(|_| ERROR)?);
            let name = self.name.to_string_lossy();
            if !root.is_absolute()
                || !root
                    .components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case(&name))
            {
                return Err(ERROR.into());
            }
            let task = root.join("Task");
            std::fs::create_dir(&task).map_err(|_| ERROR)?;
            Ok(task)
        }
    }

    pub(super) fn execute(
        &self,
        cmd: &Command,
        cancel: &AtomicBool,
        until: Instant,
    ) -> Result<String, String> {
        active(cancel)?;
        let job = job()?;
        let job_handle = HANDLE(job.as_raw_handle());
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation:
                windows::Win32::System::JobObjects::JOBOBJECT_BASIC_LIMIT_INFORMATION {
                    LimitFlags: JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                        | JOB_OBJECT_LIMIT_JOB_MEMORY
                        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
                        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                    ActiveProcessLimit: 32,
                    ..Default::default()
                },
            JobMemoryLimit: 2 * 1024 * 1024 * 1024,
            ..Default::default()
        };
        // SAFETY: the owned job handle remains live through child shutdown.
        unsafe {
            SetInformationJobObject(
                job_handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        }
        .map_err(win_err)?;
        // This is a non-interactive job. Do not let a project script touch the
        // system clipboard, windows belonging to the desktop or user settings.
        let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        unsafe {
            SetInformationJobObject(
                job_handle,
                JobObjectBasicUIRestrictions,
                (&raw const ui).cast(),
                size_of_val(&ui) as u32,
            )
        }
        .map_err(win_err)?;
        let (stdin, eof) = io::pipe().map_err(|_| JOB_ERROR)?;
        drop(eof);
        let (output, writer) = io::pipe().map_err(|_| JOB_ERROR)?;
        let (process, thread) =
            self.launch(cmd, job_handle, inherit(&stdin)?, inherit(&writer)?)?;
        drop(writer);
        let (tx, rx) = mpsc::channel();
        drain(output, tx)?;
        let proc = HANDLE(process.as_raw_handle());
        self.check_token(proc)?;
        active(cancel)?;
        if Instant::now() >= until {
            return Err(super::TIMEOUT.into());
        }
        // SAFETY: a suspended process, already in the job. Any error drops
        // the kill-on-close job before the profile is destroyed.
        if unsafe { ResumeThread(HANDLE(thread.as_raw_handle())) } != 1 {
            return Err(JOB_ERROR.into());
        }
        let result = loop {
            if let Err(e) = active(cancel) {
                break Err(e);
            }
            if Instant::now() >= until {
                break Err(super::TIMEOUT.to_string());
            }
            match unsafe { WaitForSingleObject(proc, 40) } {
                WAIT_OBJECT_0 => break Ok(()),
                WAIT_TIMEOUT => {}
                _ => break Err(JOB_ERROR.into()),
            }
        };
        // End any grandchildren, including ones that still own a pipe.
        unsafe {
            TerminateJobObject(job_handle, 1).map_err(win_err)?;
            if WaitForSingleObject(proc, 2000) != WAIT_OBJECT_0 {
                return Err(JOB_ERROR.into());
            }
        }
        let output = rx.recv_timeout(Duration::from_secs(2));
        result?;
        let mut code = 0;
        unsafe { GetExitCodeProcess(proc, &mut code) }.map_err(win_err)?;
        Ok(display(output.map_err(|_| JOB_ERROR)?, code as i32))
    }

    fn launch(
        &self,
        cmd: &Command,
        job: HANDLE,
        stdin: OwnedHandle,
        out: OwnedHandle,
    ) -> Result<(OwnedHandle, OwnedHandle), String> {
        let exe = HSTRING::from(cmd.get_program());
        let cwd = HSTRING::from(cmd.get_current_dir().ok_or(ERROR)?.as_os_str());
        // All arguments originate in a fixed allowlist or an internal tool
        // path. No shell, quotes, embedded NULs or trailing backslashes.
        let mut args = Vec::new();
        for part in std::iter::once(cmd.get_program()).chain(cmd.get_args()) {
            let s = part.to_str().ok_or(ERROR)?;
            if s.contains(['"', '\0']) || s.ends_with('\\') {
                return Err(ERROR.into());
            }
            args.push(format!("\"{s}\""));
        }
        let mut line: Vec<_> = args.join(" ").encode_utf16().chain([0]).collect();
        let mut env = Vec::new();
        for (key, value) in cmd.get_envs() {
            if let Some(value) = value {
                env.extend(key.encode_wide());
                env.push(b'=' as u16);
                env.extend(value.encode_wide());
                env.push(0);
            }
        }
        env.push(0);
        let caps = SECURITY_CAPABILITIES {
            AppContainerSid: self.sid,
            ..Default::default()
        };
        let handles = [HANDLE(stdin.as_raw_handle()), HANDLE(out.as_raw_handle())];
        let jobs = [job];
        // SAFETY: the buffers referenced by the attribute list all outlive
        // the CreateProcessW call. Only standard pipes are inheritable;
        // the process is created suspended AND in the job atomically.
        unsafe {
            let mut bytes = 0;
            let _ = InitializeProcThreadAttributeList(None, 3, None, &mut bytes);
            if bytes == 0 {
                return Err(ERROR.into());
            }
            let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 3, None, &mut bytes).map_err(win_err)?;
            struct List(LPPROC_THREAD_ATTRIBUTE_LIST);
            impl Drop for List {
                fn drop(&mut self) {
                    unsafe { DeleteProcThreadAttributeList(self.0) }
                }
            }
            let _cleanup = List(list);
            for (id, value, size) in [
                (
                    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                    (&raw const caps).cast(),
                    size_of_val(&caps),
                ),
                (
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                    handles.as_ptr().cast(),
                    size_of_val(&handles),
                ),
                (
                    PROC_THREAD_ATTRIBUTE_JOB_LIST,
                    jobs.as_ptr().cast(),
                    size_of_val(&jobs),
                ),
            ] {
                UpdateProcThreadAttribute(list, 0, id as usize, Some(value), size, None, None)
                    .map_err(win_err)?;
            }
            let startup = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of::<STARTUPINFOEXW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    hStdInput: handles[0],
                    hStdOutput: handles[1],
                    hStdError: handles[1],
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            let mut info = PROCESS_INFORMATION::default();
            CreateProcessW(
                &exe,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                CREATE_NO_WINDOW
                    | CREATE_SUSPENDED
                    | EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_UNICODE_ENVIRONMENT,
                Some(env.as_ptr().cast()),
                &cwd,
                &startup.StartupInfo,
                &mut info,
            )
            .map_err(win_err)?;
            Ok((
                OwnedHandle::from_raw_handle(info.hProcess.0),
                OwnedHandle::from_raw_handle(info.hThread.0),
            ))
        }
    }

    fn check_token(&self, proc: HANDLE) -> Result<(), String> {
        let mut raw = HANDLE::default();
        // SAFETY: the fixed aligned buffer fits a DWORD, a zero-capability
        // TOKEN_GROUPS, or a TOKEN_APPCONTAINER_INFORMATION plus one SID.
        // Oversize and unexpected results fail closed.
        unsafe {
            OpenProcessToken(proc, TOKEN_QUERY, &mut raw).map_err(win_err)?;
            let token = OwnedHandle::from_raw_handle(raw.0);
            let mut buf = [0usize; 64];
            let mut returned = 0;
            for cls in [TokenIsAppContainer, TokenCapabilities, TokenAppContainerSid] {
                buf.fill(0);
                GetTokenInformation(
                    HANDLE(token.as_raw_handle()),
                    cls,
                    Some(buf.as_mut_ptr().cast()),
                    size_of_val(&buf) as u32,
                    &mut returned,
                )
                .map_err(win_err)?;
                if returned < 4 {
                    return Err(ERROR.into());
                }
                if cls == TokenAppContainerSid {
                    if (returned as usize) < size_of::<TOKEN_APPCONTAINER_INFORMATION>() {
                        return Err(ERROR.into());
                    }
                    let actual =
                        (*buf.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer;
                    if actual.0.is_null() {
                        return Err(ERROR.into());
                    }
                    EqualSid(actual, self.sid).map_err(win_err)?;
                } else if buf[0] as u32 != u32::from(cls == TokenIsAppContainer) {
                    return Err(ERROR.into());
                }
            }
        }
        Ok(())
    }
}

fn inherit(pipe: &impl AsRawHandle) -> Result<OwnedHandle, String> {
    let mut raw = HANDLE::default();
    // SAFETY: duplicate within the current process. Only the new handle
    // gets the inheritable flag and it is closed right after spawn.
    unsafe {
        let proc = GetCurrentProcess();
        DuplicateHandle(
            proc,
            HANDLE(pipe.as_raw_handle()),
            proc,
            &mut raw,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )
        .map_err(win_err)?;
        Ok(OwnedHandle::from_raw_handle(raw.0))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: this profile belongs exclusively to the current run.
        unsafe { FreeSid(self.sid) };
        // Windows may release image sections after the job has signalled
        // exit. Give it time to do so, then retry partial profile deletion
        // as documented by DeleteAppContainerProfile. Never walk or follow
        // paths created by an untrusted process during teardown.
        for delay in [120, 150, 300, 600, 1200] {
            std::thread::sleep(Duration::from_millis(delay));
            // SAFETY: the unique name remains alive for the entire call.
            if unsafe { DeleteAppContainerProfile(&self.name) }.is_ok() {
                break;
            }
        }
    }
}
