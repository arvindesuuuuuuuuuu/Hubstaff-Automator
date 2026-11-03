#[cfg(windows)]
fn main() {
    let mut res = winres::WindowsResource::new();
    res.set_icon("app_icon.ico");
    res.set("ProductName", "Hubstaff Automator");
    res.set("FileDescription", "Hubstaff Automation Desktop Widget");
    res.set("LegalCopyright", "Copyright (C) 2026");
    if let Err(e) = res.compile() {
        eprintln!("Warning: failed to compile Windows resources: {:?}", e);
    }
}

#[cfg(not(windows))]
fn main() {}
