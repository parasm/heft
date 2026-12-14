//! Checks the scanner against the file system, file by file, and prints where they disagree:
//! `cargo run --release --example audit -- C:\ 2`  (the number is how deep to group folders)
//! Slow (one extra system call per file); a diagnostic, not part of the app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use heft::fmt;
use heft::platform;
use heft::scan::{self, Progress};
use heft::tree::ROOT;
use rayon::prelude::*;

#[derive(Default)]
struct Group {
    counted: u64,
    allocated: u64,
    /// Allocated bytes of names skipped as hard links to files counted elsewhere.
    linked: u64,
    links: u64,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(args.first().map_or(".", String::as_str));
    let depth: usize = args.get(1).and_then(|d| d.parse().ok()).unwrap_or(1);
    let tree = scan::scan(&root, &Progress::default()).expect("not cancelled");
    let files: Vec<u32> = (0..tree.len() as u32).filter(|id| !tree.is_dir(*id)).collect();
    let rows: Vec<(u32, u32, u64)> = files
        .par_iter()
        .map(|&id| {
            let chain = tree.chain(id);
            let group = chain[depth.min(chain.len() - 1)];
            (group, id, platform::allocated(Path::new(&tree.path(id))).unwrap_or(tree.size(id)))
        })
        .collect();
    let mut groups: HashMap<u32, Group> = HashMap::new();
    let mut biggest_links: Vec<(u64, u32)> = Vec::new();
    for (group, id, allocated) in rows {
        let entry = groups.entry(group).or_default();
        if tree.is_link(id) {
            entry.linked += allocated;
            entry.links += 1;
            biggest_links.push((allocated, id));
        } else {
            entry.counted += tree.size(id);
            entry.allocated += allocated;
        }
    }
    let total = groups.values().fold(Group::default(), |mut acc, g| {
        acc.counted += g.counted;
        acc.allocated += g.allocated;
        acc.linked += g.linked;
        acc.links += g.links;
        acc
    });
    println!("{}: counted {}, those files occupy {}; {} hard-link names skipped, worth {}", tree.name(ROOT), fmt::bytes(total.counted), fmt::bytes(total.allocated), fmt::count(total.links), fmt::bytes(total.linked));

    let mut by_drift: Vec<_> = groups.iter().collect();
    by_drift.sort_by_key(|(_, g)| std::cmp::Reverse(g.counted.abs_diff(g.allocated)));
    println!("\nwhere counted and occupied differ most:");
    for (group, g) in by_drift.iter().take(6) {
        println!("  counted {:>9}  occupied {:>9}  {}", fmt::bytes(g.counted), fmt::bytes(g.allocated), tree.path(**group));
    }
    let mut by_links: Vec<_> = groups.iter().filter(|(_, g)| g.links > 0).collect();
    by_links.sort_by_key(|(_, g)| std::cmp::Reverse(g.linked));
    println!("\nwhere the skipped hard links are:");
    for (group, g) in by_links.iter().take(12) {
        println!("  {:>9} in {:>7} links  {}", fmt::bytes(g.linked), fmt::count(g.links), tree.path(**group));
    }
    biggest_links.sort_unstable_by_key(|l| std::cmp::Reverse(l.0));
    println!("\nlargest skipped links (check with: fsutil hardlink list <path>):");
    for (size, id) in biggest_links.iter().take(4) {
        println!("  {:>9}  {}", fmt::bytes(*size), tree.path(*id));
    }
}
