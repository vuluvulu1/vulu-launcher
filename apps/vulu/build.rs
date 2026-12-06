fn main() {
    // Debug derlemede Slint hata ayıklama bilgisi: arayüz testleri öğeleri erişilebilirlik etiketiyle bulur.
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug);
    slint_build::compile_with_config("ui/main.slint", config).expect("slint derlemesi");
}
