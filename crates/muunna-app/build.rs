//! On Windows: puts the WinUI 3 files next to the program, and the icon and version inside it.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/icon/muunna.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        windows_reactor_setup::as_self_contained();
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../packaging/icon/muunna.ico").set("ProductName", "Muunna").set("FileDescription", "Muunna");
        r.compile().expect("icon and version");
    }
}
