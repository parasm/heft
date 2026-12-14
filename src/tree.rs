//! The finished scan: every file and folder in one flat array, children next to each other and
//! sorted largest first, so the window can show any part of it without further work.

use std::ops::Range;
use std::time::{Duration, Instant};

use crate::kind::Kind;
use crate::scan::RawDir;

const DIR: u8 = 1;
const UNREADABLE: u8 = 2;
const LINK: u8 = 4;

/// How many of the largest files are kept for the "Largest files" list.
pub const LARGEST: usize = 500;

/// A folder counts as one kind when at least this share of its bytes is that kind.
const DOMINANT_PERCENT: u64 = 60;

/// 32 bytes per file or folder; a drive with three million files fits in about 100 MB.
pub struct Node {
    pub size: u64,
    pub parent: u32,
    first_child: u32,
    child_count: u32,
    /// Files at or below this node (1 for a file).
    pub files: u32,
    name_off: u32,
    name_len: u16,
    flags: u8,
    kind: u8,
}

pub struct Tree {
    nodes: Vec<Node>,
    names: String,
    /// Bytes per kind over the whole scan, indexed by `Kind as usize`.
    pub kind_totals: [u64; 4],
    /// The largest files, biggest first.
    pub largest: Vec<u32>,
    /// Folders that could not be opened (no permission).
    pub unreadable: u32,
    pub folders: u64,
    pub elapsed: Duration,
}

pub const ROOT: u32 = 0;

impl Tree {
    pub(crate) fn build(raw: RawDir, started: Instant) -> Tree {
        let coloured: u64 = raw.kind_bytes.iter().sum();
        let kind_totals = [raw.size.saturating_sub(coloured), raw.kind_bytes[0], raw.kind_bytes[1], raw.kind_bytes[2]];
        let folders = raw.dir_count;
        let mut nodes: Vec<Node> = Vec::with_capacity((raw.file_count + raw.dir_count + 1) as usize);
        let mut names = String::new();
        let mut unreadable = 0u32;

        let push = |nodes: &mut Vec<Node>, names: &mut String, name: &str, parent: u32, size: u64, files: u64, flags: u8, kind: Kind| {
            // A name longer than the field (never the case for a real file name) is cut on a
            // character boundary; only a very long scan root could reach this.
            let mut end = name.len().min(u16::MAX as usize);
            while !name.is_char_boundary(end) {
                end -= 1;
            }
            nodes.push(Node { size, parent, first_child: 0, child_count: 0, files: files.min(u32::MAX as u64) as u32, name_off: names.len() as u32, name_len: end as u16, flags, kind: kind as u8 });
            names.push_str(&name[..end]);
        };

        push(&mut nodes, &mut names, &raw.name, u32::MAX, raw.size, raw.file_count, dir_flags(&raw), dominant(&raw));
        let mut stack = vec![(raw, ROOT)];
        let mut order: Vec<(u64, u32)> = Vec::new();
        while let Some((dir, id)) = stack.pop() {
            if dir.unreadable {
                unreadable += 1;
            }
            let RawDir { names: file_names, files, dirs, .. } = dir;
            let dir_n = dirs.len() as u32;
            order.clear();
            order.extend(dirs.iter().enumerate().map(|(i, d)| (d.size, i as u32)));
            order.extend(files.iter().enumerate().map(|(i, f)| (f.size, dir_n + i as u32)));
            order.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));

            let first = nodes.len() as u32;
            let mut dir_ids = vec![0u32; dirs.len()];
            for (slot, &(_, index)) in order.iter().enumerate() {
                if index < dir_n {
                    let d = &dirs[index as usize];
                    dir_ids[index as usize] = first + slot as u32;
                    push(&mut nodes, &mut names, &d.name, id, d.size, d.file_count, dir_flags(d), dominant(d));
                } else {
                    let i = (index - dir_n) as usize;
                    let start = if i == 0 { 0 } else { files[i - 1].name_end as usize };
                    push(&mut nodes, &mut names, &file_names[start..files[i].name_end as usize], id, files[i].size, 1, if files[i].linked { LINK } else { 0 }, files[i].kind);
                }
            }
            nodes[id as usize].first_child = first;
            nodes[id as usize].child_count = order.len() as u32;
            for (d, child_id) in dirs.into_iter().zip(dir_ids) {
                stack.push((d, child_id));
            }
        }
        names.shrink_to_fit();

        let mut largest: Vec<u32> = (0..nodes.len() as u32).filter(|&i| nodes[i as usize].flags & DIR == 0).collect();
        let by_size = |a: &u32, b: &u32| nodes[*b as usize].size.cmp(&nodes[*a as usize].size).then(a.cmp(b));
        if largest.len() > LARGEST {
            largest.select_nth_unstable_by(LARGEST - 1, by_size);
            largest.truncate(LARGEST);
        }
        largest.sort_unstable_by(by_size);
        largest.shrink_to_fit();

        Tree { nodes, names, kind_totals, largest, unreadable, folders, elapsed: started.elapsed() }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn node(&self, id: u32) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn size(&self, id: u32) -> u64 {
        self.nodes[id as usize].size
    }

    pub fn name(&self, id: u32) -> &str {
        let n = &self.nodes[id as usize];
        &self.names[n.name_off as usize..n.name_off as usize + n.name_len as usize]
    }

    pub fn is_dir(&self, id: u32) -> bool {
        self.nodes[id as usize].flags & DIR != 0
    }

    pub fn is_unreadable(&self, id: u32) -> bool {
        self.nodes[id as usize].flags & UNREADABLE != 0
    }

    /// Another name (hard link) for a file whose bytes are counted where it was first met.
    pub fn is_link(&self, id: u32) -> bool {
        self.nodes[id as usize].flags & LINK != 0
    }

    /// A file's own kind, or for a folder the kind most of its bytes belong to.
    pub fn kind(&self, id: u32) -> Kind {
        Kind::from_u8(self.nodes[id as usize].kind)
    }

    pub fn parent(&self, id: u32) -> Option<u32> {
        let p = self.nodes[id as usize].parent;
        (p != u32::MAX).then_some(p)
    }

    /// Children, largest first.
    pub fn children(&self, id: u32) -> Range<u32> {
        let n = &self.nodes[id as usize];
        n.first_child..n.first_child + n.child_count
    }

    /// Whether `node` is `ancestor` or lies somewhere below it.
    pub fn is_within(&self, node: u32, ancestor: u32) -> bool {
        let mut at = Some(node);
        while let Some(id) = at {
            if id == ancestor {
                return true;
            }
            at = self.parent(id);
        }
        false
    }

    /// The child of `ancestor` on the way down to `node`, if `node` is strictly below it.
    pub fn child_towards(&self, ancestor: u32, node: u32) -> Option<u32> {
        let mut at = node;
        loop {
            let parent = self.parent(at)?;
            if parent == ancestor {
                return Some(at);
            }
            at = parent;
        }
    }

    /// From the root down to `node`, both included.
    pub fn chain(&self, node: u32) -> Vec<u32> {
        let mut chain = vec![node];
        let mut at = node;
        while let Some(parent) = self.parent(at) {
            chain.push(parent);
            at = parent;
        }
        chain.reverse();
        chain
    }

    /// The full path, ready to paste into Explorer.
    pub fn path(&self, id: u32) -> String {
        let sep = std::path::MAIN_SEPARATOR;
        let mut path = String::new();
        for part in self.chain(id) {
            if !path.is_empty() && !path.ends_with(sep) {
                path.push(sep);
            }
            path.push_str(self.name(part));
        }
        path
    }
}

fn dir_flags(dir: &RawDir) -> u8 {
    if dir.unreadable { DIR | UNREADABLE } else { DIR }
}

fn dominant(dir: &RawDir) -> Kind {
    for kind in Kind::COLOURED {
        let bytes = dir.kind_bytes[kind as usize - 1];
        if bytes > 0 && bytes * 100 >= dir.size * DOMINANT_PERCENT {
            return kind;
        }
    }
    Kind::Other
}
