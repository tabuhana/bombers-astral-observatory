//! Puts the finished files of the website's page into the program, once there are some.

use std::path::Path;
use std::{env, fs, io};

fn main() -> io::Result<()> {
    let folder = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("page");
    println!("cargo::rerun-if-changed={}", folder.display());
    let mut names = Vec::new();
    if folder.is_dir() {
        for file in fs::read_dir(&folder)? {
            let name = file?.file_name().into_string();
            names.push(name.expect("a file of the page has an odd name"));
        }
    }
    names.sort();
    let files = names.iter().map(|name| {
        let file = folder.join(name);
        format!("({name:?}, include_bytes!({:?})),", file.display())
    });
    let list = format!("&[{}]", files.collect::<String>());
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("page.rs"),
        list,
    )
}
