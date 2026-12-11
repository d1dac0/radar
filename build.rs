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
            // A release build must carry the icon, so it fails here rather
            // than ship without one. A debug build without the Windows SDK's
            // resource compiler still works, with the default icon.
            if std::env::var("PROFILE").as_deref() == Ok("release") {
                panic!("Could not embed the app icon: {error}");
            }
            println!("cargo:warning=Could not embed the app icon: {error}");
        }
    }
}
