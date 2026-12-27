fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("ProductName", "Purah Studio");
        res.set("FileDescription", "Purah Studio");
        res.compile().expect("The icon could not be embedded");
    }
}
