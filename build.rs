//! Embeds every picture in assets/covers, and the icon on Windows.

use std::{env, fmt::Write, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=assets/covers");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let mut covers: Vec<_> = fs::read_dir(Path::new(&root).join("assets/covers"))
        .expect("assets/covers")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "png" || e == "jpg"))
        .collect();
    covers.sort();
    let mut code = String::from("pub static COVERS: &[(&str, &[u8])] = &[\n");
    for path in covers {
        let id = path.file_stem().unwrap().to_str().unwrap();
        writeln!(code, "    ({id:?}, include_bytes!({:?})),", path.to_str().unwrap()).unwrap();
    }
    code.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("covers.rs"), code).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "Lily Launcher")
            .set("FileDescription", "Lily Launcher")
            .compile()
            .expect("the Windows resources");
    }
}
