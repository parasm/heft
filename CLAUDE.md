# Heft

Disk-usage viewer for Windows (WizTree-style): parallel folder scan, size-sorted tree, squarified
treemap, "open in Explorer". Rust, eframe/egui 0.38 (glow). Read-only by design: it must never
modify, move or delete the user's files.

## Commands

- `cargo test` — unit tests plus `tests/scan.rs`, which scans small temp folders it creates.
- `cargo build --release`, then `scripts\release.ps1` (or double-click `scripts\release.cmd`) to test,
  build, install to `%LOCALAPPDATA%\Programs\Heft\Heft.exe`, refresh shortcuts and `git push` if a
  remote exists. Finish any "prod" build with the release script; a bare build does not deploy.
  `cargo build --release --examples` does NOT rebuild `heft.exe`.
- `cargo run --release --example measure -- <path> [--names]` — headless totals and timing.
- `cargo run --release --example audit -- <path> [depth]` — checks every file's counted size against
  `GetCompressedFileSizeW` and lists where hard links were skipped. Run it after touching the scanner.
- `cargo run --release --example open -- <path>` — what the Explorer button does.

## Checking the window

Never screen-capture the desktop. The app renders itself to a PNG and exits:

```
heft.exe --scan <folder> [--select] [--largest] [--during] --snapshot out.png
```

`--select` selects the largest file, `--largest` opens that tab, `--during` snapshots the progress
screen mid-scan. Without `--scan` the snapshot is the start screen. `--write-icon assets\icon.ico`
regenerates the icon (drawn in `src/icon.rs`, embedded by `build.rs`).

## Layout

- `src/platform.rs` — all Windows FFI (hand-declared, no `windows` crate): `list_dir` reads
  `FILE_ID_BOTH_DIR_INFO` records via `GetFileInformationByHandleEx`, which gives size, allocated
  size, attributes and file ID at one system call per few hundred entries. Falls back to
  `std::fs::read_dir` on file systems that refuse that query. Also drives, Explorer.
- `src/scan.rs` — rayon walk producing `RawDir`s, then `count_links_once` (hard-link dedupe by file ID,
  deterministic: first name in listing order keeps the bytes).
- `src/tree.rs` — flat arena, 32 bytes per node, children contiguous and sorted largest first.
- `src/treemap.rs` — squarified layout, pure and tested; folds single-child folder runs into one frame.
- `src/kind.rs` — the three coloured kinds. `src/gui.rs` — the window. `src/fmt.rs` — number formatting.

## Things that are deliberate

- Exactly three kind colours plus neutral grey. In a treemap any two tiles can touch, and three is the
  most hues from the palette that pass the all-pairs colour-blindness check (verified with the dataviz
  skill's `validate_palette.js --pairs all`). Don't add a fourth hue; fold new kinds into existing ones.
- Sizes are logical size, except files flagged sparse/compressed/offline/recall, which use allocated size.
- Junctions and symlinks are skipped (reparse tag with the name-surrogate bit); cloud folders are walked.
- The scan root is canonicalised, and drive paths get the `\\?\` prefix in FFI calls, so long paths and
  names ending in a dot or space work.
- Explorer is launched with `raw_arg` and explicit quotes, because Explorer splits on commas itself.
