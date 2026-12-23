/// Windows: icon and file details of stlink-forward.exe (the window's icon is set in main.rs).
fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    // (the target, not the host: the exe is usually cross-compiled on Linux)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("FileDescription", "ST-LINK server forwarder")
            .compile()
            .expect("cannot compile the Windows resources (is windres installed?)");
    }
}
