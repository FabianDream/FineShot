fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = tauri_winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "FineShot");
        res.set(
            "FileDescription",
            "Ultra-lightweight native Rust screenshotting and annotation utility",
        );
        res.compile().expect("failed to compile Windows resources");
    }
}
