//! Gives the Windows exe its icon and the details shown under Properties.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "Structure Topology Generator")
            .set("FileDescription", "Structure Topology Generator")
            .compile()
            .expect("couldn't embed the Windows icon");
    }
}
