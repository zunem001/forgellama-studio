fn main() {
    println!("cargo:rerun-if-changed=ui/assets/forgellama.ico");
    println!("cargo:rerun-if-changed=ui/index.html");
    println!("cargo:rerun-if-changed=ui/styles.css");
    println!("cargo:rerun-if-changed=ui/app.js");
    println!("cargo:rerun-if-changed=ui/remote.html");
    println!("cargo:rerun-if-changed=scripts/cloud-gpu-setup.sh");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("ui/assets/forgellama.ico");
            res.set("ProductName", "ForgeLlama Studio");
            res.set("FileDescription", "ForgeLlama Studio — Native Local LLM Workstation");
            res.set("LegalCopyright", "ForgeLlama Studio");
            res.set("FileVersion", "2.2.0.0");
            res.set("ProductVersion", "2.2.0.0");
            if let Err(e) = res.compile() {
                panic!("failed to compile Windows icon/version resources: {e}");
            }
        }
    }
}
