//! A file's identity on Windows, for the model check's [`FileId`](crate::check::FileId)
//! (#471). std gives no inode and no change time there, so a same-size rewrite that restores
//! the modification time, or a file replaced by renaming another over it, looked unchanged.
//!
//! This is the only `unsafe` in dn-models (owner's decision on #471, 2026-11-30):
//! `scripts/check-unsafe.py` allows exactly this one function, on Windows, with one
//! `unsafe` block holding the two `GetFileInformationByHandleEx` calls, and nothing else in
//! the crate.

use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_ID_INFO, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
};

/// The volume serial number, the 128-bit file id on that volume, and the change time
/// (100 ns units since 1601), as Windows keeps them for the open file.
pub(crate) struct WindowsFileId {
    pub volume: u64,
    pub file_id: u128,
    pub changed: i64,
}

#[allow(unsafe_code)]
pub(crate) fn windows_file_identity(file: &std::fs::File) -> std::io::Result<WindowsFileId> {
    let handle = file.as_raw_handle();
    let mut id = FILE_ID_INFO::default();
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: `handle` is the open handle of `file`, borrowed for these two calls only, and
    // `file` outlives them. Each buffer is an initialised, writable, properly aligned struct
    // of exactly the size passed, and it's the struct the information class fills
    // (FileIdInfo: FILE_ID_INFO, FileBasicInfo: FILE_BASIC_INFO). Nothing is read from a
    // buffer unless its call succeeded.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) != 0
            && GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) != 0
    };
    if !ok {
        return Err(std::io::Error::last_os_error());
    }
    Ok(WindowsFileId {
        volume: id.VolumeSerialNumber,
        file_id: u128::from_le_bytes(id.FileId.Identifier),
        changed: basic.ChangeTime,
    })
}
