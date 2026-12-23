fn main() {
    let mut r = winresource::WindowsResource::new();
    r.set_icon("icon.ico").set("FileDescription", "Fast Live Captions").set("ProductName", "Fast Live Captions");
    r.compile().unwrap();
}
