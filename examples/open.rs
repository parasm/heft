//! Opens a path in Explorer exactly as the app's button does (a file is shown selected in its
//! folder): `cargo run --example open -- "C:\some folder\file.bin"`

fn main() {
    let path = std::env::args().nth(1).expect("a path");
    heft::platform::open_in_explorer(&path, std::path::Path::new(&path).is_dir());
}
