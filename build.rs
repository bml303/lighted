//! On Windows: lighted's icon, and its name and version, as resources in
//! lighted.exe, for Explorer, the taskbar and the Start menu (the window
//! takes its icon from there too: see `app`). The icon is made from the
//! SVG by `platform::tests::make_the_windows_icon`.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/windows/lighted.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resources = winresource::WindowsResource::new();
        // (Its resource number is 1: the window asks for it by that.)
        resources.set_icon("assets/windows/lighted.ico");
        resources.set("FileDescription", "lighted");
        resources.set("ProductName", "lighted");
        resources
            .compile()
            .expect("lighted.exe's resources (the icon) could not be compiled");
    }
}
