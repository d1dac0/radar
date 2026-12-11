// Puts the app icon into the Windows executable. GPUI loads icon resource 1
// for the window and the taskbar, and Explorer shows it for the file.

fn main() {
    println!("cargo:rerun-if-changed=assets/app/radar.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/app/radar.ico");
        resource.set("ProductName", "Radar");
        resource.set("FileDescription", "Radar");
        if let Err(error) = resource.compile() {
            // Without the Windows SDK's resource compiler the build still
            // works; the executable just keeps the default icon.
            println!("cargo:warning=Could not embed the app icon: {error}");
        }
    }
}
