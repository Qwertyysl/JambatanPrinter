fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        let mut r = winresource::WindowsResource::new();
        r.set_icon_with_id("assets/icon.ico", "1");
        r.set("ProductName", "Jambatan");
        r.set("FileDescription", "Jambatan");
        r.set("CompanyName", env!("CARGO_PKG_AUTHORS").split(" (").next().unwrap_or_default());
        if let Err(e) = r.compile() {
            println!("cargo:warning=no icon: {e}");
        }
    }
}
