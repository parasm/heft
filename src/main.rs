//! Heft: double-click to open, or `heft <folder>` to start measuring that folder straight away.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use heft::gui::{self, Dev};

fn main() {
    let mut dev = Dev::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            // Hidden switches for building and testing; see CLAUDE.md.
            "--write-icon" => {
                let Some(path) = args.next() else { fail("--write-icon needs a file name") };
                if let Err(e) = heft::icon::write_ico(&PathBuf::from(path)) {
                    fail(&format!("could not write the icon: {e}"));
                }
                return;
            }
            "--snapshot" => dev.snapshot = args.next().map(PathBuf::from),
            "--scan" => dev.scan = args.next().map(PathBuf::from),
            "--largest" => dev.largest_tab = true,
            "--select" => dev.select = true,
            "--during" => dev.during = true,
            _ => dev.scan = Some(PathBuf::from(arg)),
        }
    }
    if let Err(e) = gui::run(dev) {
        fail(&format!("Heft could not open its window: {e}"));
    }
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(1);
}
