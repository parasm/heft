# Heft

See what is filling your disks. Heft measures a drive or folder and shows it two ways at once:
a folder tree sorted largest-first, and a treemap where every block's area is its share of the space.
Pick anything in either view to get its full path and open it in Explorer.

It only reads sizes. It never changes, moves or deletes anything.

## Using it

Open **Heft** from the Desktop or Start menu (after `scripts\release.cmd`, below), then pick a drive
or a folder. You can also drop a folder onto the window, or run `heft.exe D:\Some\Folder`.

- **Folders** tab: the tree, biggest first. Click the arrow (or double-click) to open a folder.
  Arrow keys move around; Enter opens the selection in Explorer.
- **Largest files** tab: the 500 biggest files anywhere in the scan. Double-click one to find it in the tree.
- **Map**: click a block to select it and jump to it in the tree; double-click to zoom into a folder;
  Backspace or the path above the map zooms back out. Hovering shows name, size and path.
- **Bottom bar**: the selected item's size and path, with **Show in Explorer** and **Copy path**.
  Right-clicking any row or block offers the same.

### Colours

Three kinds of space hog are picked out; everything else is grey.

| Colour | Kind | How it is recognised |
|---|---|---|
| Blue | Games | anything inside a game library folder (`steamapps`, `Epic Games`, `XboxGames`, `Riot Games`, a folder named `Games`, ...) |
| Orange | AI models | anything inside `.ollama`, `huggingface`, `.lmstudio`, `ComfyUI`, `stable-diffusion-webui`, or any `.gguf`, `.safetensors`, `.ckpt`, `.pt`, `.pth`, `.onnx` file |
| Green | Photos, video & audio | by file extension |

A folder is coloured when at least 60% of its bytes are one kind. The lists are in `src/kind.rs`.

## What the numbers mean

- Sizes are what the files hold. Files whose listed size is not what they occupy (sparse, NTFS-compressed,
  and cloud-only OneDrive files) are counted at what they actually occupy.
- A file with several hard links is counted once, under the first name met; its other names show
  `0 B (hard link, counted where it first appears)`. Without this, package caches and the Windows
  component store are counted two or three times over.
- Junctions and symbolic links are not followed, so nothing is counted twice through them.
- Windows keeps some folders closed to ordinary programs (other accounts, `System Volume Information`,
  parts of `C:\Windows`). The top bar says how many could not be opened and, for a whole drive, how much
  space Windows reports as used beyond what Heft could see. Run Heft as administrator to include them.

A drive with about a million files takes roughly 5 to 15 seconds the first time and 2 to 3 seconds after that.

## Building and releasing

Needs the Rust toolchain (`rustup`), nothing else.

```
cargo test
cargo run --release
```

`scripts\release.cmd` (double-click it) runs the tests, builds the release exe, copies it to
`%LOCALAPPDATA%\Programs\Heft\Heft.exe`, refreshes the Desktop and Start-menu shortcuts, and runs
`git push` if a remote is configured. A plain `cargo build --release` does not update the installed copy.

Diagnostics, all without the window:

```
cargo run --release --example measure -- C:\           # totals and timing
cargo run --release --example measure -- C:\ --names   # plus the biggest folders and files
cargo run --release --example audit -- C:\ 2           # compare every file against the file system (slow)
```
