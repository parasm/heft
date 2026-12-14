//! Scans a small folder made for the test and checks the totals, ordering, paths and map.

use std::fs;
use std::path::{Path, PathBuf};

use heft::kind::Kind;
use heft::scan::{self, Progress};
use heft::tree::{ROOT, Tree};
use heft::treemap::{self, Rect, TileKind};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        // Tests run side by side in one process, so each needs a folder of its own.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("heft-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // The scanner reports the real, link-free path; compare against the same form.
        let dir = PathBuf::from(scan::display_root(&fs::canonicalize(&dir).unwrap()));
        TempDir(dir)
    }

    fn file(&self, rel: &str, size: usize) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7u8; size]).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn child(tree: &Tree, parent: u32, name: &str) -> u32 {
    tree.children(parent).find(|c| tree.name(*c) == name).unwrap_or_else(|| panic!("no '{name}' under '{}'", tree.name(parent)))
}

fn sample() -> (TempDir, Tree) {
    let dir = TempDir::new("sample");
    dir.file("steamapps/common/Game/data.pak", 50_000);
    dir.file("steamapps/common/Game/intro.mp4", 5_000);
    dir.file("models/llama.gguf", 30_000);
    dir.file("videos/holiday.MP4", 20_000);
    dir.file("videos/notes.txt", 100);
    dir.file("docs/report.pdf", 4_000);
    dir.file("readme.txt", 10);
    fs::create_dir_all(dir.0.join("empty")).unwrap();
    let tree = scan::scan(&dir.0, &Progress::default()).expect("not cancelled");
    (dir, tree)
}

#[test]
fn totals_and_order() {
    let (dir, tree) = sample();
    assert_eq!(tree.size(ROOT), 109_110);
    assert_eq!(tree.node(ROOT).files, 7);
    assert_eq!(tree.folders, 7);
    assert_eq!(tree.unreadable, 0);
    assert_eq!(tree.name(ROOT), scan::display_root(&dir.0));

    // Children come largest first.
    let names: Vec<&str> = tree.children(ROOT).map(|c| tree.name(c)).collect();
    assert_eq!(names, ["steamapps", "models", "videos", "docs", "readme.txt", "empty"]);
    let sizes: Vec<u64> = tree.children(ROOT).map(|c| tree.size(c)).collect();
    assert_eq!(sizes, [55_000, 30_000, 20_100, 4_000, 10, 0]);

    // Every folder's size is the sum of what is in it.
    for id in 0..tree.len() as u32 {
        if tree.is_dir(id) {
            assert_eq!(tree.size(id), tree.children(id).map(|c| tree.size(c)).sum::<u64>(), "{}", tree.path(id));
        }
    }
}

#[test]
fn paths_and_ancestry() {
    let (dir, tree) = sample();
    let game = child(&tree, child(&tree, child(&tree, ROOT, "steamapps"), "common"), "Game");
    let pak = child(&tree, game, "data.pak");
    let expected = dir.0.join("steamapps").join("common").join("Game").join("data.pak");
    assert_eq!(Path::new(&tree.path(pak)), expected);
    assert!(Path::new(&tree.path(pak)).is_file(), "the path must open in Explorer");
    assert!(tree.is_within(pak, game) && tree.is_within(pak, ROOT) && !tree.is_within(game, pak));
    assert_eq!(tree.child_towards(ROOT, pak), Some(child(&tree, ROOT, "steamapps")));
    assert_eq!(tree.child_towards(pak, ROOT), None);
    assert_eq!(tree.chain(pak).len(), 5);
}

#[test]
fn kinds() {
    let (_dir, tree) = sample();
    let steam = child(&tree, ROOT, "steamapps");
    let game = child(&tree, child(&tree, steam, "common"), "Game");
    // Everything in a game library is a game, even a video.
    assert_eq!(tree.kind(steam), Kind::Games);
    assert_eq!(tree.kind(child(&tree, game, "intro.mp4")), Kind::Games);
    assert_eq!(tree.kind(child(&tree, child(&tree, ROOT, "models"), "llama.gguf")), Kind::Models);
    let videos = child(&tree, ROOT, "videos");
    assert_eq!(tree.kind(videos), Kind::Media, "a folder takes the kind of most of its bytes");
    assert_eq!(tree.kind(child(&tree, videos, "notes.txt")), Kind::Other);
    assert_eq!(tree.kind(child(&tree, ROOT, "docs")), Kind::Other);
    assert_eq!(tree.kind_totals[Kind::Games as usize], 55_000);
    assert_eq!(tree.kind_totals[Kind::Models as usize], 30_000);
    assert_eq!(tree.kind_totals[Kind::Media as usize], 20_000);
    assert_eq!(tree.kind_totals[Kind::Other as usize], 4_110);
    assert_eq!(tree.kind_totals.iter().sum::<u64>(), tree.size(ROOT));
}

#[test]
fn largest_files_are_sorted() {
    let (_dir, tree) = sample();
    let names: Vec<&str> = tree.largest.iter().map(|f| tree.name(*f)).collect();
    assert_eq!(names, ["data.pak", "llama.gguf", "holiday.MP4", "intro.mp4", "report.pdf", "notes.txt", "readme.txt"]);
}

#[test]
fn map_tiles_match_sizes() {
    let (_dir, tree) = sample();
    let area = Rect { x: 0.0, y: 0.0, w: 800.0, h: 600.0 };
    let tiles = treemap::layout(&tree, ROOT, area);
    assert!(!tiles.is_empty());
    for tile in &tiles {
        let r = tile.rect;
        assert!(r.w >= 0.0 && r.h >= 0.0 && r.x >= -0.01 && r.y >= -0.01 && r.x + r.w <= 800.01 && r.y + r.h <= 600.01, "{r:?} outside the map");
    }
    // Top-level tiles are sized in proportion to their folders.
    let scale = area.area() / tree.size(ROOT) as f32;
    for tile in tiles.iter().filter(|t| t.depth == 1 && t.kind != TileKind::Rest) {
        let want = tree.size(tile.node) as f32 * scale;
        assert!((tile.rect.area() - want).abs() <= want * 0.02 + 4.0, "{} covers {} px, expected {want}", tree.name(tile.node), tile.rect.area());
    }
    // The biggest file is on the map and can be hit.
    let pak = tree.largest[0];
    let tile = tiles.iter().find(|t| t.node == pak).expect("largest file has a tile");
    let hit = treemap::hit(&tiles, tile.rect.x + tile.rect.w / 2.0, tile.rect.y + tile.rect.h / 2.0).unwrap();
    assert_eq!(hit.node, pak);
}

#[test]
fn hard_links_are_counted_once() {
    let dir = TempDir::new("links");
    dir.file("a/big.bin", 10_000);
    dir.file("b/other.bin", 300);
    fs::hard_link(dir.0.join("a/big.bin"), dir.0.join("b/same-file.bin")).unwrap();
    let tree = scan::scan(&dir.0, &Progress::default()).unwrap();
    assert_eq!(tree.size(ROOT), 10_300, "the linked file's bytes exist once on disk");
    assert_eq!(tree.node(ROOT).files, 3);
    let (a, b) = (child(&tree, ROOT, "a"), child(&tree, ROOT, "b"));
    let (first, second) = (child(&tree, a, "big.bin"), child(&tree, b, "same-file.bin"));
    assert_eq!((tree.size(first), tree.is_link(first)), (10_000, false));
    assert_eq!((tree.size(second), tree.is_link(second)), (0, true));
    assert_eq!(tree.size(b), 300);
}

#[test]
fn long_and_odd_names() {
    let dir = TempDir::new("odd");
    // Deeper than the classic 260-character limit, with a comma, spaces and non-ASCII letters.
    let deep: String = (0..12).map(|i| format!("folder number {i:02}, with a long name")).collect::<Vec<_>>().join("/");
    dir.file(&format!("{deep}/señor café.bin"), 1234);
    let tree = scan::scan(&dir.0, &Progress::default()).unwrap();
    assert_eq!(tree.size(ROOT), 1234);
    let file = tree.largest[0];
    assert_eq!(tree.name(file), "señor café.bin");
    assert!(tree.path(file).len() > 300);
    assert_eq!(heft::platform::allocated(Path::new(&tree.path(file))).is_some(), cfg!(windows));
}

#[test]
fn cancelling_returns_nothing() {
    let dir = TempDir::new("cancel");
    dir.file("a/b.bin", 10);
    let progress = Progress::default();
    progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(scan::scan(&dir.0, &progress).is_none());
}

#[test]
fn a_missing_folder_is_reported_not_fatal() {
    let tree = scan::scan(Path::new(r"C:\this\folder\does\not\exist-heft"), &Progress::default()).unwrap();
    assert_eq!(tree.size(ROOT), 0);
    assert_eq!(tree.unreadable, 1);
    assert!(tree.is_unreadable(ROOT));
}
