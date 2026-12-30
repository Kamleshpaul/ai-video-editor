//! Gives the Windows program its icon and name.
fn main() {
    println!("cargo::rerun-if-changed=../assets/icon.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut about = winresource::WindowsResource::new();
        about.set_icon("../assets/icon.ico").set("ProductName", "AI Video Editor").set("FileDescription", "AI Video Editor");
        about.compile().expect("the program's icon");
    }
}
