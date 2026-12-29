use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{
        Foundation::HWND,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        },
        UI::Shell::{
            FileOpenDialog, FileOperation, IFileOpenDialog, IFileOperation, IShellItem,
            SHCreateItemFromParsingName, SHQueryRecycleBinW, FOFX_EARLYFAILURE, FOFX_NOCOPYHOOKS,
            FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_FILESONLY, FOF_NORECURSEREPARSE,
            FOF_NORECURSION, FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, FOF_WANTNUKEWARNING,
            FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS,
            FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SHQUERYRBINFO, SIGDN_FILESYSPATH,
        },
    },
};

struct Apartment;
impl Apartment {
    fn start() -> Result<Self, String> {
        // SAFETY: Each successful initialization, including S_FALSE, is
        // balanced on this same thread after the local COM objects drop.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .ok()
            .map_err(|_| "Windows 文件对话框暂不可用。")?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) fn choose(owner: isize) -> Result<PathBuf, String> {
    let _com = Apartment::start()?;
    let unavailable = |_| "无法打开项目目录选择器。";
    // SAFETY: The owner is supplied by the native window, never by the page.
    // COM owns the dialog. GetDisplayName allocates one CoTaskMem string.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(unavailable)?;
        dialog
            .SetOptions(
                FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NODEREFERENCELINKS
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT,
            )
            .map_err(unavailable)?;
        dialog
            .SetTitle(w!("选择允许 GPT-API 操作的本机项目目录"))
            .map_err(unavailable)?;
        dialog
            .Show((owner != 0).then_some(HWND(owner as _)))
            .map_err(|_| "未选择项目目录。")?;
        let path: PWSTR = dialog
            .GetResult()
            .map_err(unavailable)?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(unavailable)?;
        let result = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(PathBuf::from(result.map_err(|_| "项目目录包含无效字符。")?))
    }
}

pub(super) fn recycle(path: &Path, cancelled: &AtomicBool) -> Result<(), String> {
    let _com = Apartment::start()?;
    let fail = |_| "Windows 无法将此文件移入回收站，请在资源管理器中核对。";
    let drive = path.ancestors().last().ok_or("项目目录无效。")?;
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Only a previously opened regular text file on a fixed local
    // volume reaches this function. No wildcards, recursion or companion
    // files. There is no fallback to remove_file or a shell command.
    unsafe {
        SHQueryRecycleBinW(&HSTRING::from(drive.as_os_str()), &mut info).map_err(fail)?;
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).map_err(fail)?;
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        operation
            .SetOperationFlags(
                FOFX_RECYCLEONDELETE
                    | FOF_ALLOWUNDO
                    | FOF_WANTNUKEWARNING
                    | FOF_NO_UI
                    | FOFX_EARLYFAILURE
                    | FOFX_NOCOPYHOOKS
                    | FOF_NORECURSEREPARSE
                    | FOF_NORECURSION
                    | FOF_NO_CONNECTED_ELEMENTS
                    | FOF_FILESONLY,
            )
            .map_err(fail)?;
        operation.DeleteItem(&item, None).map_err(fail)?;
        super::active(cancelled)?;
        operation.PerformOperations().map_err(fail)?;
        if operation.GetAnyOperationsAborted().map_err(fail)?.as_bool()
            || path.try_exists().unwrap_or(true)
        {
            return Err("回收未完成，请在资源管理器中核对文件。".into());
        }
    }
    Ok(())
}
