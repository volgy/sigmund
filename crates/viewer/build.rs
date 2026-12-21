fn main() {
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rerun-if-changed=../../windows/sigmund.ico");
        println!("cargo:rerun-if-changed=Cargo.toml");
        winresource::WindowsResource::new()
            .set("ProductName", "Sigmund")
            .set("FileDescription", "Sigmund signal viewer")
            .set_icon("../../windows/sigmund.ico")
            .compile()
            .expect("compile Windows icon and version information");
    }
}
