//! Windows-only storage. Never follow shortcuts, reparse points or hard
//! links. No recursive copy/delete, shell commands or executable extensions.
use super::{valid_content, valid_id, Item, Kind, Snapshot, MAX_BYTES, MAX_ITEMS};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{Error, ErrorKind, Read, Result, Seek, Write},
    mem::size_of,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, RawHandle},
    },
    path::{Path, PathBuf},
    process::Command,
};

const MARKER: &str = ".gpt-api.sha256";
const REPARSE_POINT: u32 = 0x400;
const OPEN_REPARSE: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const DELETE_ON_CLOSE: u32 = 0x0400_0000;
const READ: u32 = 0x8000_0000;
const WRITE: u32 = 0x4000_0000;
const DELETE: u32 = 0x0001_0000;

// FILE_STANDARD_INFO and FILE_DISPOSITION_INFO from winbase.h. The stable
// MetadataExt API doesn't expose the number of hard links on Windows.
#[repr(C)]
#[derive(Default)]
struct StandardInfo {
    allocation: i64,
    size: i64,
    links: u32,
    delete_pending: u8,
    directory: u8,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandleEx(
        handle: RawHandle,
        class: i32,
        info: *mut StandardInfo,
        size: u32,
    ) -> i32;
    fn SetFileInformationByHandle(handle: RawHandle, class: i32, info: *const u8, size: u32)
        -> i32;
    fn GetWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
}

fn deny<T>() -> Result<T> {
    Err(ErrorKind::PermissionDenied.into())
}

fn mark_deleted(file: &File, delete: bool) -> Result<()> {
    let disposition = u8::from(delete);
    // SAFETY: FileDispositionInfo = 4. FILE_DISPOSITION_INFO is one BOOLEAN.
    // Apply only to this already validated handle.
    if unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, &disposition, 1) } == 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

fn guard(path: &Path, delete: bool) -> Result<File> {
    // Pin each path component against rename/deletion while using children.
    let handle = OpenOptions::new()
        .access_mode(READ | if delete { DELETE } else { 0 })
        .custom_flags(OPEN_REPARSE | BACKUP_SEMANTICS)
        .share_mode(1) // FILE_SHARE_READ, no write/delete sharing
        .open(path)?;
    let meta = handle.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
        return deny();
    }
    Ok(handle)
}

fn ensure_directory(path: &Path) -> Result<File> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    guard(path, false)
}

fn regular(path: &Path, create: bool, edit: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(edit)
        .create_new(create)
        .access_mode(if edit { READ | WRITE | DELETE } else { READ })
        .custom_flags(OPEN_REPARSE)
        .share_mode(if edit { 0 } else { 1 })
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & REPARSE_POINT != 0 {
        return deny();
    }
    let mut info = StandardInfo::default();
    // SAFETY: FileStandardInfo = 1. Buffer is correctly sized and remains
    // writable for the entire call. The file cannot be replaced while open.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            1,
            &mut info,
            size_of::<StandardInfo>() as u32,
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    if info.links != 1 || info.delete_pending != 0 {
        return deny();
    }
    Ok(file)
}

fn write(file: &mut File, bytes: &[u8]) -> Result<()> {
    file.rewind()?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_data()
}

fn create_file(path: &Path, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let mut file = regular(path, true, true)?;
    let result = fill(&mut file);
    if result.is_err() {
        let _ = mark_deleted(&file, true);
    }
    result
}

struct Stored {
    parent: File,
    file: File,
    marker: File,
    text: String,
}

impl Stored {
    fn remove(self) -> Result<()> {
        mark_deleted(&self.marker, true)?;
        if let Err(err) = mark_deleted(&self.file, true) {
            let _ = mark_deleted(&self.marker, false);
            return Err(err);
        }
        drop(self.marker);
        drop(self.file);
        // If someone put their own files here, leave the folder in place.
        let _ = mark_deleted(&self.parent, true);
        Ok(())
    }
}

pub(super) struct Directory {
    path: PathBuf,
    key: String,
    _guards: Vec<File>,
}

impl Directory {
    pub(super) fn open(local: &Path, home: &str, scope: &str) -> Result<Self> {
        let key = hex::encode(Sha256::digest(format!("{home}\0{scope}")));
        let mut path = local.to_owned();
        let mut guards = vec![guard(local, false)?];
        for part in ["GPT-API", "workspaces", &key] {
            path.push(part);
            guards.push(ensure_directory(&path)?);
        }
        for kind in [Kind::Skill, Kind::Plugin] {
            guards.push(ensure_directory(&path.join(kind.directory()))?);
        }
        Ok(Self {
            path,
            key,
            _guards: guards,
        })
    }

    pub(super) fn explore(&self) -> Result<()> {
        // Windows' actual Explorer executable only. No PATH or shell lookup.
        let mut buffer = [0u16; 32768];
        // SAFETY: buffer is writable and sized in UTF-16 code units.
        let len =
            unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if len == 0 || len >= buffer.len() {
            return deny();
        }
        let windows = PathBuf::from(OsString::from_wide(&buffer[..len]));
        Command::new(windows.join("explorer.exe"))
            .arg(&self.path)
            .spawn()?;
        Ok(())
    }

    fn digest(&self, kind: Kind, id: &str, text: &str) -> String {
        hex::encode(Sha256::digest(format!(
            "{}\0{}\0{id}\0{text}",
            self.key,
            kind.directory()
        )))
    }

    fn stored(&self, kind: Kind, id: &str, edit: bool) -> Result<Stored> {
        if !valid_id(id) {
            return deny();
        }
        let folder = self.path.join(kind.directory()).join(id);
        let parent = guard(&folder, edit)?;
        let mut marker = regular(&folder.join(MARKER), false, edit)?;
        if marker.metadata()?.len() != 64 {
            return deny();
        }
        let mut recorded = [0; 64];
        marker.read_exact(&mut recorded)?;
        if !recorded.iter().all(u8::is_ascii_hexdigit) {
            return deny();
        }
        let mut file = regular(&folder.join(kind.filename()), false, edit)?;
        let mut text = String::new();
        Read::by_ref(&mut file)
            .take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut text)?;
        if !valid_content(&text) || recorded != self.digest(kind, id, &text).as_bytes() {
            return deny();
        }
        Ok(Stored {
            parent,
            file,
            marker,
            text,
        })
    }

    pub(super) fn snapshot(&self) -> Result<Snapshot> {
        let mut items = Vec::new();
        for kind in [Kind::Skill, Kind::Plugin] {
            for entry in fs::read_dir(self.path.join(kind.directory()))? {
                let entry = entry?;
                let Ok(id) = entry.file_name().into_string() else {
                    continue;
                };
                // Never adopt pre-existing, manually edited or linked files.
                let Ok(stored) = self.stored(kind, &id, false) else {
                    continue;
                };
                if items.len() == MAX_ITEMS {
                    return deny();
                }
                items.push(Item {
                    kind,
                    id,
                    content: Some(stored.text),
                });
            }
        }
        Ok(Snapshot {
            path: self.path.to_string_lossy().into_owned(),
            items,
        })
    }

    // 'previous' is what was known when the user was asked. Revalidate on
    // exclusive handles after confirmation, never overwrite an unknown file.
    pub(super) fn update(&self, item: &Item, previous: Option<&str>) -> Result<()> {
        let (kind, id) = (item.kind, item.id.as_str());
        if !valid_id(id) || item.content.as_deref().is_some_and(|s| !valid_content(s)) {
            return deny();
        }
        // Serialize writers across app instances. The lock can only be
        // newly created and is automatically released on process exit.
        let _lock = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(OPEN_REPARSE | DELETE_ON_CLOSE)
            .share_mode(0)
            .open(self.path.join(".gpt-api.lock"))?;
        if let Some(expected) = previous {
            let mut stored = self.stored(kind, id, true)?;
            if stored.text != expected {
                return deny();
            }
            let Some(content) = &item.content else {
                return stored.remove();
            };
            let next = self.digest(kind, id, content);
            if let Err(err) = write(&mut stored.file, content.as_bytes())
                .and_then(|_| write(&mut stored.marker, next.as_bytes()))
            {
                // If rollback also fails the digest no longer matches, so the
                // damaged file will stay local and cannot be overwritten.
                let _ = write(&mut stored.file, expected.as_bytes());
                let _ = write(
                    &mut stored.marker,
                    self.digest(kind, id, expected).as_bytes(),
                );
                return Err(err);
            }
            return Ok(());
        }
        let Some(content) = &item.content else {
            return deny();
        };
        if self.snapshot()?.items.len() >= MAX_ITEMS {
            return deny();
        }
        let folder = self.path.join(kind.directory()).join(id);
        fs::create_dir(&folder)?;
        let parent = guard(&folder, true)?;
        let result = create_file(&folder.join(MARKER), |marker| {
            create_file(&folder.join(kind.filename()), |file| {
                write(file, content.as_bytes())?;
                write(marker, self.digest(kind, id, content).as_bytes())
            })
        });
        if result.is_err() {
            let _ = mark_deleted(&parent, true);
        }
        result
    }
}
