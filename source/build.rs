// Embeds the app icon and version info into the Windows exe.
fn main() {
    println!("cargo:rerun-if-changed=res/vitrina.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("res/vitrina.ico");
        res.set("ProductName", "Vitrina");
        res.set("FileDescription", "Vitrina — widgets de escritorio");
        res.set("CompanyName", "Iago RV");
        if let Err(e) = res.compile() {
            println!("cargo:warning=no se pudo incrustar el icono: {e}");
        }
    }
}
