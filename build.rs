fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "Lipi Gallery");
        res.set("FileDescription", "Lipi Gallery - Fast Photo & Video Viewer");
        res.set("InternalName", "Lipi-Gallery");
        res.compile().expect("failed to embed Windows icon resource");
    }
}
