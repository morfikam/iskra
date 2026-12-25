fn main() {
    println!("cargo:rerun-if-changed=assets/iskra.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/iskra.ico")
            .set("FileDescription", "Искра")
            .set("ProductName", "Искра");
        if let Err(error) = resource.compile() {
            println!("cargo:warning=значок не встроен: {error}");
        }
    }
}
