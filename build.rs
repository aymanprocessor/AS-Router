//! Puts the icon, the name and the version into the program file.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/icon.ico");
    resource.set("ProductName", "AS Router");
    resource.set("FileDescription", "AS Router");
    resource.compile()
}
