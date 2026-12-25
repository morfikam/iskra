fn main() {
    println!("cargo:rerun-if-changed=assets/qenix.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/qenix.ico")
            .set("FileDescription", "Qenix")
            .set("ProductName", "Qenix");
        if let Err(error) = resource.compile() {
            println!("cargo:warning=значок не встроен: {error}");
        }
    }
}
