//! The few things that need Windows itself: drive list, true size of special files, Explorer.

use std::ffi::OsString;
use std::fs::Metadata;
use std::path::Path;

/// A drive that can be scanned.
#[derive(Clone, Debug)]
pub struct Drive {
    /// Root path such as `C:\`.
    pub root: String,
    /// Volume label; may be empty.
    pub label: String,
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::process::CommandExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCompressedFileSizeW(name: *const u16, high: *mut u32) -> u32;
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        fn GetVolumeInformationW(root: *const u16, name: *mut u16, name_len: u32, serial: *mut u32, max_component: *mut u32, flags: *mut u32, fs_name: *mut u16, fs_name_len: u32) -> i32;
        fn GetLastError() -> u32;
        fn SetErrorMode(mode: u32) -> u32;
    }

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const SEM_FAILCRITICALERRORS: u32 = 1;
    const INVALID_FILE_SIZE: u32 = u32::MAX;

    // Files whose listed size is not what they occupy: sparse, NTFS-compressed, and cloud
    // placeholders (OneDrive "online-only" files list their full size but hold no data).
    const SPARSE: u32 = 0x200;
    const COMPRESSED: u32 = 0x800;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    const SPECIAL: u32 = SPARSE | COMPRESSED | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS;

    /// A NUL-terminated wide path. Full drive paths get the `\\?\` prefix, which lifts the
    /// 260-character limit and stops Windows from "tidying" names that end in a dot or space.
    fn wide(path: &Path) -> Vec<u16> {
        let os = path.as_os_str();
        let mut out: Vec<u16> = Vec::with_capacity(os.len() + 8);
        let plain: Vec<u16> = os.encode_wide().collect();
        let is_drive_path = plain.len() > 2 && plain[1] == b':' as u16 && plain[2] == b'\\' as u16;
        if is_drive_path {
            out.extend(r"\\?\".encode_utf16());
        }
        out.extend(plain);
        out.push(0);
        out
    }

    const FILE_LIST_DIRECTORY: u32 = 1;
    const FILE_SHARE_ALL: u32 = 7;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_ID_BOTH_DIRECTORY_INFO: u32 = 10;
    const ERROR_NO_MORE_FILES: u32 = 18;
    const ATTR_DIRECTORY: u32 = 0x10;
    const ATTR_REPARSE_POINT: u32 = 0x400;
    /// Set in the tag of reparse points that stand for another path: symbolic links and junctions.
    const NAME_SURROGATE: u32 = 0x2000_0000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const c_void, disposition: u32, flags: u32, template: *const c_void) -> *mut c_void;
        fn GetFileInformationByHandleEx(handle: *mut c_void, class: u32, buffer: *mut c_void, size: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateFileW and is closed exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }

    thread_local! {
        /// 64 KB of listing buffer per scanning thread, 8-byte aligned as the records require.
        static BUFFER: RefCell<Vec<u64>> = RefCell::new(vec![0u64; 8192]);
    }

    /// Lists a folder straight from the file system's own records. Compared with the standard
    /// library's listing this also yields each file's ID (which is how hard links are told
    /// apart) and its allocated size, still at one system call per few hundred entries.
    pub fn list_dir(path: &Path, each: &mut dyn FnMut(Entry)) -> Listing {
        let name = wide(path);
        // SAFETY: `name` is NUL-terminated; the other arguments are plain values or null.
        let raw = unsafe { CreateFileW(name.as_ptr(), FILE_LIST_DIRECTORY, FILE_SHARE_ALL, std::ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, std::ptr::null()) };
        if raw as isize == -1 {
            return Listing::Unreadable;
        }
        let handle = Handle(raw);
        BUFFER.with_borrow_mut(|buffer| {
            let bytes = buffer.len() * 8;
            let base = buffer.as_mut_ptr().cast::<u8>();
            let mut first = true;
            loop {
                // SAFETY: the buffer is valid for `bytes` bytes and the handle is open.
                if unsafe { GetFileInformationByHandleEx(handle.0, FILE_ID_BOTH_DIRECTORY_INFO, base.cast(), bytes as u32) } == 0 {
                    // SAFETY: no arguments; read straight after the call it describes.
                    let error = unsafe { GetLastError() };
                    // Some file systems (FAT, a few network shares) can't answer this query at all.
                    return if first && error != ERROR_NO_MORE_FILES { Listing::Unsupported } else { Listing::Done };
                }
                first = false;
                let mut offset = 0usize;
                loop {
                    // FILE_ID_BOTH_DIR_INFO: next@0, end-of-file@40, allocation@48, attributes@56,
                    // name bytes@60, reparse tag@64, file id@96, name@104.
                    if offset + 104 > bytes {
                        break;
                    }
                    // SAFETY: the system filled the buffer with well-formed records; every read
                    // below stays inside it (checked against `bytes`), and unaligned reads are used.
                    let (next, size, allocated, attributes, name_bytes, tag, id) = unsafe {
                        let p = base.add(offset);
                        (
                            p.cast::<u32>().read_unaligned() as usize,
                            p.add(40).cast::<u64>().read_unaligned(),
                            p.add(48).cast::<u64>().read_unaligned(),
                            p.add(56).cast::<u32>().read_unaligned(),
                            p.add(60).cast::<u32>().read_unaligned() as usize,
                            p.add(64).cast::<u32>().read_unaligned(),
                            p.add(96).cast::<u64>().read_unaligned(),
                        )
                    };
                    if offset + 104 + name_bytes > bytes {
                        break;
                    }
                    // SAFETY: the name lies inside the buffer (just checked) and records are
                    // 8-byte aligned, so the UTF-16 units at +104 are aligned too.
                    let name = unsafe { std::slice::from_raw_parts(base.add(offset + 104).cast::<u16>(), name_bytes / 2) };
                    let dot = b'.' as u16;
                    let is_link = attributes & ATTR_REPARSE_POINT != 0 && tag & NAME_SURROGATE != 0;
                    if !is_link && name != [dot] && name != [dot, dot] {
                        let is_dir = attributes & ATTR_DIRECTORY != 0;
                        let size = if attributes & SPECIAL != 0 { allocated } else { size };
                        each(Entry { name: OsString::from_wide(name), is_dir, size: if is_dir { 0 } else { size }, id: if is_dir { 0 } else { id } });
                    }
                    if next == 0 {
                        break;
                    }
                    offset += next;
                }
            }
        })
    }

    pub fn size_on_disk(meta: &Metadata, path: impl FnOnce() -> std::path::PathBuf) -> u64 {
        let logical = meta.file_size();
        if meta.file_attributes() & SPECIAL == 0 || logical == 0 {
            return logical;
        }
        allocated(&path()).unwrap_or(logical)
    }

    pub fn allocated(path: &Path) -> Option<u64> {
        let name = wide(path);
        let mut high = 0u32;
        // SAFETY: `name` is NUL-terminated and `high` outlives the call.
        let low = unsafe { GetCompressedFileSizeW(name.as_ptr(), &mut high) };
        // SAFETY: no arguments; read straight after the call it describes.
        if low == INVALID_FILE_SIZE && unsafe { GetLastError() } != 0 {
            return None;
        }
        Some((u64::from(high) << 32) | u64::from(low))
    }

    pub fn drives() -> Vec<Drive> {
        let mut out = Vec::new();
        // SAFETY: plain calls; every buffer passed below is valid for the length given.
        unsafe {
            // An empty card reader should be skipped quietly, not raise a "no disk" dialog.
            SetErrorMode(SEM_FAILCRITICALERRORS);
            let mask = GetLogicalDrives();
            for i in 0..26u32 {
                if mask & (1 << i) == 0 {
                    continue;
                }
                let root = format!("{}:\\", (b'A' + i as u8) as char);
                let wroot: Vec<u16> = root.encode_utf16().chain([0]).collect();
                let kind = GetDriveTypeW(wroot.as_ptr());
                if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
                    continue;
                }
                let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
                if GetDiskFreeSpaceExW(wroot.as_ptr(), &mut avail, &mut total, &mut free) == 0 || total == 0 {
                    continue;
                }
                let mut label = [0u16; 64];
                let ok = GetVolumeInformationW(wroot.as_ptr(), label.as_mut_ptr(), label.len() as u32, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0);
                let label = if ok != 0 { String::from_utf16_lossy(&label[..label.iter().position(|c| *c == 0).unwrap_or(0)]) } else { String::new() };
                out.push(Drive { root, label, total, free });
            }
        }
        out
    }

    pub fn open_in_explorer(path: &str, is_dir: bool) {
        // Explorer splits its command line on commas itself, so the path is always quoted here
        // rather than left to the usual rules, which only quote for spaces. (A Windows path
        // can't contain a quote.)
        let mut cmd = std::process::Command::new("explorer.exe");
        cmd.raw_arg(if is_dir { format!("\"{path}\"") } else { format!("/select,\"{path}\"") });
        let _ = cmd.spawn();
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn size_on_disk(meta: &Metadata, _path: impl FnOnce() -> std::path::PathBuf) -> u64 {
        meta.len()
    }

    pub fn allocated(path: &Path) -> Option<u64> {
        std::fs::metadata(path).ok().map(|m| m.len())
    }

    pub fn list_dir(_path: &Path, _each: &mut dyn FnMut(Entry)) -> Listing {
        Listing::Unsupported
    }

    pub fn drives() -> Vec<Drive> {
        Vec::new()
    }

    pub fn open_in_explorer(path: &str, is_dir: bool) {
        let target = if is_dir { Path::new(path) } else { Path::new(path).parent().unwrap_or(Path::new(path)) };
        let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(target).spawn();
    }
}

/// Bytes the file really occupies. `path` is only asked for when the file is one of the rare
/// kinds (sparse, compressed, cloud placeholder) whose listed size can't be trusted.
pub fn size_on_disk(meta: &Metadata, path: impl FnOnce() -> std::path::PathBuf) -> u64 {
    imp::size_on_disk(meta, path)
}

/// One thing found in a folder. Symbolic links and junctions are never reported.
pub struct Entry {
    pub name: OsString,
    pub is_dir: bool,
    /// Bytes the file holds (what it occupies, for sparse, compressed and cloud-only files).
    pub size: u64,
    /// The file system's ID for the file, the same for every hard link to it; 0 when unknown.
    pub id: u64,
}

pub enum Listing {
    Done,
    /// The folder could not be opened (usually: no permission).
    Unreadable,
    /// This file system can't be listed this way; nothing was reported, use `list_dir_plain`.
    Unsupported,
}

/// Report everything in `path` to `each`.
pub fn list_dir(path: &Path, each: &mut dyn FnMut(Entry)) -> Listing {
    match imp::list_dir(path, each) {
        Listing::Unsupported => list_dir_plain(path, each),
        other => other,
    }
}

/// The same through the standard library: works everywhere, but can't tell hard links apart.
fn list_dir_plain(path: &Path, each: &mut dyn FnMut(Entry)) -> Listing {
    let Ok(entries) = std::fs::read_dir(path) else { return Listing::Unreadable };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else { continue };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            each(Entry { name: entry.file_name(), is_dir: true, size: 0, id: 0 });
        } else if let Ok(meta) = entry.metadata() {
            each(Entry { name: entry.file_name(), is_dir: false, size: size_on_disk(&meta, || entry.path()), id: 0 });
        }
    }
    Listing::Done
}

/// Bytes a file occupies according to the file system, asked for directly (one system call).
pub fn allocated(path: &Path) -> Option<u64> {
    imp::allocated(path)
}

/// Fixed and removable drives that currently hold a readable volume.
pub fn drives() -> Vec<Drive> {
    imp::drives()
}

/// Open a folder in Explorer, or open a file's folder with the file selected.
pub fn open_in_explorer(path: &str, is_dir: bool) {
    imp::open_in_explorer(path, is_dir)
}

/// The drive a path sits on, if it is one of `drives` and the path is exactly its root.
pub fn drive_for_root<'a>(drives: &'a [Drive], root: &str) -> Option<&'a Drive> {
    drives.iter().find(|d| d.root.eq_ignore_ascii_case(root))
}
