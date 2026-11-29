fn main() {
    // Embed the icon and version info into lumen.exe (the setup and the taskbar show them).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "Lumen");
        res.set("FileDescription", "Lumen - hassle-free local AI, made by Akulav");
        res.set("CompanyName", "Akulav");
        res.set("LegalCopyright", "© Akulav");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed Windows resources: {e}");
        }
    }
}
