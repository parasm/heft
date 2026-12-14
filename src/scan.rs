//! Walks a folder on many threads and adds up what is in it.
//!
//! On Windows a directory listing already carries each file's size, so the walk costs one system
//! call per folder rather than one per file. Junctions and symbolic links are not followed: what
//! they point at is counted where it really lives.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use rayon::prelude::*;

use crate::kind::{self, Kind};
use crate::platform::{self, Entry, Listing};
use crate::tree::Tree;

/// Live counters a window can read while a scan runs, and the switch that stops it.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub unreadable: AtomicU64,
    pub cancel: AtomicBool,
    current: Mutex<String>,
}

impl Progress {
    /// A folder being read right now (sampled, so it skips most of them).
    pub fn current(&self) -> String {
        self.current.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

pub(crate) struct RawFile {
    pub size: u64,
    /// The file system's ID for the file; 0 when it could not be had.
    pub id: u64,
    /// Another name for a file already counted elsewhere (a hard link); its size is 0 here.
    pub linked: bool,
    /// End of this file's name in the folder's `names`; it starts where the previous one ended.
    pub name_end: u32,
    pub kind: Kind,
}

/// One folder as the walk found it. Totals include everything below.
pub(crate) struct RawDir {
    pub name: Box<str>,
    pub names: String,
    pub files: Vec<RawFile>,
    pub dirs: Vec<RawDir>,
    pub size: u64,
    pub file_count: u64,
    pub dir_count: u64,
    /// Bytes per coloured kind, indexed by `Kind as usize - 1`.
    pub kind_bytes: [u64; 3],
    pub unreadable: bool,
}

/// The path as it should be shown and joined onto: backslashes, no trailing one except `C:\`.
pub fn display_root(root: &Path) -> String {
    let mut s = root.to_string_lossy().into_owned();
    if cfg!(windows) {
        s = s.replace('/', "\\");
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            s = format!(r"\\{rest}");
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            s = rest.to_string();
        }
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        if s.len() == 2 && s.ends_with(':') {
            s.push('\\');
        }
    } else {
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
    }
    s
}

/// Scan `root` and everything under it. Returns `None` if `progress.cancel` was set on the way.
pub fn scan(root: &Path, progress: &Progress) -> Option<Tree> {
    let started = Instant::now();
    // The absolute, link-free form: what the listing calls need and what Explorer can open.
    let name = display_root(&std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
    let root = PathBuf::from(&name);
    // Scanning from inside a game library should still colour it as one.
    let inherited = root.components().find_map(|c| kind::folder_kind(&c.as_os_str().to_string_lossy()));
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get()).clamp(8, 24);
    let mut raw = match rayon::ThreadPoolBuilder::new().num_threads(threads).stack_size(8 << 20).thread_name(|i| format!("scan-{i}")).build() {
        Ok(pool) => pool.install(|| scan_dir(&root, name.into(), inherited, progress)),
        Err(_) => scan_dir(&root, name.into(), inherited, progress),
    };
    if progress.cancel.load(Relaxed) {
        return None;
    }
    count_links_once(&mut raw);
    Some(Tree::build(raw, started))
}

/// A file with several hard links shows up once per name, and adding them all up would count
/// its bytes several times over (the Windows component store and package caches are full of
/// these). Keep the bytes with the first name met, walking folders in listing order so the
/// result is the same on every run, and mark the other names as links worth nothing.
fn count_links_once(root: &mut RawDir) {
    // Directory records can lag behind for a link that wasn't the one written through, so the
    // largest size seen under any name is taken as the file's size.
    fn gather(dir: &RawDir, sizes: &mut HashMap<u64, u64>) {
        for file in dir.files.iter().filter(|f| f.id != 0) {
            let size = sizes.entry(file.id).or_insert(0);
            *size = (*size).max(file.size);
        }
        for sub in &dir.dirs {
            gather(sub, sizes);
        }
    }
    fn settle(dir: &mut RawDir, sizes: &mut HashMap<u64, u64>) {
        dir.size = 0;
        dir.kind_bytes = [0; 3];
        for file in &mut dir.files {
            if file.id != 0 {
                match sizes.remove(&file.id) {
                    Some(size) => file.size = size,
                    None => {
                        file.size = 0;
                        file.linked = true;
                    }
                }
            }
            dir.size += file.size;
            if file.kind != Kind::Other {
                dir.kind_bytes[file.kind as usize - 1] += file.size;
            }
        }
        for sub in &mut dir.dirs {
            settle(sub, sizes);
            dir.size += sub.size;
            for (total, part) in dir.kind_bytes.iter_mut().zip(sub.kind_bytes) {
                *total += part;
            }
        }
    }
    let mut sizes = HashMap::with_capacity(root.file_count as usize);
    gather(root, &mut sizes);
    settle(root, &mut sizes);
}

fn scan_dir(path: &Path, name: Box<str>, inherited: Option<Kind>, progress: &Progress) -> RawDir {
    let mut out = RawDir { name, names: String::new(), files: Vec::new(), dirs: Vec::new(), size: 0, file_count: 0, dir_count: 0, kind_bytes: [0; 3], unreadable: false };
    if progress.cancel.load(Relaxed) {
        return out;
    }
    let mut subdirs: Vec<OsString> = Vec::new();
    let listing = platform::list_dir(path, &mut |entry: Entry| {
        if entry.is_dir {
            subdirs.push(entry.name);
            return;
        }
        let file_name = entry.name.to_string_lossy();
        let kind = inherited.unwrap_or_else(|| kind::file_kind(&file_name));
        out.names.push_str(&file_name);
        out.files.push(RawFile { size: entry.size, id: entry.id, name_end: out.names.len() as u32, kind, linked: false });
        out.size += entry.size;
        if kind != Kind::Other {
            out.kind_bytes[kind as usize - 1] += entry.size;
        }
    });
    if matches!(listing, Listing::Unreadable) {
        progress.unreadable.fetch_add(1, Relaxed);
        out.unreadable = true;
        return out;
    }
    if progress.dirs.fetch_add(1, Relaxed).is_multiple_of(64)
        && let Ok(mut current) = progress.current.try_lock()
    {
        current.clear();
        current.push_str(&path.to_string_lossy());
    }
    out.names.shrink_to_fit();
    out.files.shrink_to_fit();
    out.file_count = out.files.len() as u64;
    progress.files.fetch_add(out.file_count, Relaxed);
    progress.bytes.fetch_add(out.size, Relaxed);

    out.dirs = subdirs
        .into_par_iter()
        .map(|os_name| {
            let child_name = os_name.to_string_lossy();
            let child_kind = inherited.or_else(|| kind::folder_kind(&child_name));
            scan_dir(&path.join(&os_name), child_name.as_ref().into(), child_kind, progress)
        })
        .collect();
    for dir in &out.dirs {
        out.size += dir.size;
        out.file_count += dir.file_count;
        out.dir_count += 1 + dir.dir_count;
        for (total, part) in out.kind_bytes.iter_mut().zip(dir.kind_bytes) {
            *total += part;
        }
    }
    out
}
