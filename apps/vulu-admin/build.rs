fn main() {
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug);
    println!("cargo:rerun-if-changed=../vulu/ui");
    slint_build::compile_with_config("ui/admin.slint", config).expect("slint derlemesi");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        println!("cargo:rerun-if-changed=../vulu/assets/vulu.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../vulu/assets/vulu.ico");
        res.set("ProductName", "vulu Admin");
        res.set("FileDescription", "vulu Admin");
        res.compile().expect("Windows kaynağı");
    }
}
