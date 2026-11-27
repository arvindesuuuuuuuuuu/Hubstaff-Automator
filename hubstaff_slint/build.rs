fn main() {
    println!("cargo:rerun-if-changed=app_icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winres::WindowsResource::new();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
        && std::env::var("HOST") != std::env::var("TARGET")
    {
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let arch = if arch == "x86" { "i686" } else { &arch };
        res.set_windres_path(&format!("{arch}-w64-mingw32-windres"));
        res.set_ar_path(&format!("{arch}-w64-mingw32-ar"));
    }
    res.set_icon("app_icon.ico");
    res.set("ProductName", "Hubstaff Automator");
    res.set("FileDescription", "Hubstaff Automation Desktop Widget");
    res.set("LegalCopyright", "Copyright (C) 2026");
    res.compile()
        .expect("Could not embed Windows application resources");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        // The resource archive has no referenced symbols when the package also has a library.
        // Link its object directly into the desktop executable so GNU does not discard the icon.
        let resource =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("resource.o");
        println!("cargo:rustc-link-arg-bins={}", resource.display());
    }
}
