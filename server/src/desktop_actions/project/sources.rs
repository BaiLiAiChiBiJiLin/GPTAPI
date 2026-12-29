//! Native-only project bookmarks. A bookmark is a picker result, never an
//! operation grant. Each selection still requires a fresh server files grant.
use super::files::Directory;
use crate::desktop_actions::{approvals::Session, Outcome, Payload, Step, REJECT};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as ENCODING, Engine};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    },
};
use zeroize::{Zeroize, Zeroizing};

const INVALID: &str = "源文件夹已变更或不可用，请重新添加。";
const PURPOSE: &[u8] = b"GPT-API/native-project-source/v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    home: String,
    instance: String,
    user: String,
    root: PathBuf,
    directory_id: [u32; 3],
}

fn dpapi(bytes: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    // Win32's DATA_BLOB uses mutable pointers even for input-only buffers.
    let blob = |data: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    };
    let input = blob(bytes);
    let entropy = blob(PURPOSE);
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads bounded, live input buffers only during these calls.
    // The output is a LocalAlloc block, copied and freed once on success.
    unsafe {
        if protect {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|_| INVALID)?;
        if output.pbData.is_null() {
            return Err(INVALID.into());
        }
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copied = Zeroizing::new(buffer.to_vec());
        buffer.zeroize();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(copied)
    }
}

pub(in crate::desktop_actions) fn validate(bookmark: &str) -> Result<(), String> {
    if !(128..=16384).contains(&bookmark.len())
        || !bookmark
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        || super::version(&bookmark[64..]) != bookmark[..64]
    {
        return Err(INVALID.into());
    }
    Ok(())
}

pub(in crate::desktop_actions) fn apply(
    session: &mut Session,
    home: &str,
    request: &Payload,
    step: &Step,
    current: impl Fn() -> bool,
    choose: impl FnOnce() -> Result<PathBuf, String>,
) -> Outcome {
    if !current() {
        return Err(REJECT.into());
    }
    match step {
        Step::PickSource {} => {
            let root = choose()?;
            let source = Source {
                home: home.to_owned(),
                instance: request.instance.clone(),
                user: request.user.clone(),
                directory_id: Directory::root(&root)?.directory_id()?,
                root,
            };
            let plain = Zeroizing::new(serde_json::to_vec(&source).map_err(|_| INVALID)?);
            // A file checksum detects accidental corruption of the whole
            // serialized blob, including its Windows metadata. Only DPAPI
            // and the scoped record below determine the accepted location.
            let data = ENCODING.encode(dpapi(&plain, true)?.as_slice());
            let bookmark = format!("{}{data}", super::version(&data));
            validate(&bookmark)?;
            if !current() {
                return Err(REJECT.into());
            }
            Ok(json!({"root":source.root, "bookmark":bookmark}))
        }
        Step::UseSource { bookmark } => {
            validate(bookmark)?;
            let bytes = ENCODING.decode(&bookmark[64..]).map_err(|_| INVALID)?;
            let plain = dpapi(&bytes, false)?;
            let source: Source = serde_json::from_slice(&plain).map_err(|_| INVALID)?;
            if source.home != home
                || source.instance != request.instance
                || source.user != request.user
            {
                return Err(INVALID.into());
            }
            let dir = Directory::root(&source.root).map_err(|_| INVALID)?;
            if dir.directory_id()? != source.directory_id || !current() {
                return Err(INVALID.into());
            }
            // Bind only at the commit point. choose() also revokes approval
            // groups when reselecting a folder inside an unchanged task.
            session.bind(request.identity(home), request.mode);
            session.choose(source.root);
            Ok(json!({"root":dir.path()}))
        }
        _ => Err(REJECT.into()),
    }
}
