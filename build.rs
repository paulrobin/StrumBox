fn main() {
    println!("cargo:rerun-if-changed=assets/strumbox.ico");
    println!("cargo:rerun-if-changed=assets/icon_64.rgba");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/strumbox.ico");
        res.set("ProductName", "StrumBox");
        res.set("FileDescription", "StrumBox — Simple Multi-Track Guitar Studio");
        res.set("LegalCopyright", "Paul Robin");
        if let Err(err) = res.compile() {
            panic!("Failed to compile Windows icon resource: {err}");
        }
    }
}
