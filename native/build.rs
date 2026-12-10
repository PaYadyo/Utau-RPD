fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/utau.ico");
        res.set("ProductName", "Utau Discord Rich Presence");
        res.set("FileDescription", "Ultra-low-RAM Discord Rich Presence for Utau (utau.link)");
        res.set("CompanyName", "Utau Discord RPC");
        res.set("LegalCopyright", "Utau Discord RPC");
        res.compile().expect("Failed to compile Windows icon resource");
    }
}
