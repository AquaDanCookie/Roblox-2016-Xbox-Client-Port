fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/roblox-2016-xbox.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("packaging/roblox-2016-xbox.ico")
            .set("ProductName", "Roblox 2016 Xbox Client")
            .set("FileDescription", "Roblox 2016 Xbox Client");
        resource.compile().expect("could not add the Windows icon");
    }
}
