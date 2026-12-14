//! Scan a folder without the window and print what was found and how long it took:
//! `cargo run --release --example measure -- C:\`

use std::path::PathBuf;
use std::time::Instant;

use heft::fmt;
use heft::kind::Kind;
use heft::scan::{self, Progress};
use heft::tree::ROOT;
use heft::treemap::{self, Rect};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(args.first().map_or(".", String::as_str));
    // `--names` also lists the biggest folders and files; without it only totals are printed.
    let names = args.iter().any(|a| a == "--names");
    let started = Instant::now();
    let tree = scan::scan(&root, &Progress::default()).expect("not cancelled");
    println!("{}: {} in {} files, {} folders", tree.name(ROOT), fmt::bytes(tree.size(ROOT)), fmt::count(u64::from(tree.node(ROOT).files)), fmt::count(tree.folders));
    println!("walk {:.2} s, total {:.2} s, {} folders unreadable, {} entries held", tree.elapsed.as_secs_f64(), started.elapsed().as_secs_f64(), tree.unreadable, fmt::count(tree.len() as u64));
    for kind in [Kind::Games, Kind::Models, Kind::Media, Kind::Other] {
        println!("  {:<22} {}", kind.label(), fmt::bytes(tree.kind_totals[kind as usize]));
    }
    let laid = Instant::now();
    let tiles = treemap::layout(&tree, ROOT, Rect { x: 0.0, y: 0.0, w: 700.0, h: 640.0 });
    println!("map: {} tiles in {:.1} ms", tiles.len(), laid.elapsed().as_secs_f64() * 1000.0);
    if names {
        println!("largest folders at the top level:");
        for child in tree.children(ROOT).take(12) {
            println!("  {:>9}  {}", fmt::bytes(tree.size(child)), tree.name(child));
        }
        println!("largest files:");
        for &file in tree.largest.iter().take(10) {
            println!("  {:>9}  {}", fmt::bytes(tree.size(file)), tree.path(file));
        }
    }
}
