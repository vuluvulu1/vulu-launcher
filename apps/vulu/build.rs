fn main() {
    // Debug derlemede Slint hata ayıklama bilgisi: arayüz testleri öğeleri erişilebilirlik etiketiyle bulur.
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    // Kaynak dil Türkçe; çeviriler lang/<dil>/LC_MESSAGES/vulu.po içinden ikiliye gömülür.
    let mut config = slint_build::CompilerConfiguration::new().with_debug_info(debug).with_bundled_translations("lang")
        // .po bağlamsız: aynı metin her bileşende aynı çeviriyi alır
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    // Release: simge ikiliye çözülmüş piksel verisi olarak gömülür (tek dosya; yazılım çizici). Debug'da gömme açılırsa
    // Slint'in hata ayıklama bilgisi kaybolur ve arayüz testleri öğeleri bulamaz; orada dosya yolu kullanılır.
    if !debug && std::env::var_os("CARGO_FEATURE_GPU").is_none() {
        config = config.embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    }
    println!("cargo:rerun-if-changed=../../crates/vulu-update/assets/vulu.png");
    println!("cargo:rerun-if-changed=lang");
    slint_build::compile_with_config("ui/main.slint", config).expect("slint derlemesi");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        windows_resource();
    }
}

// Windows hedefi: exe simgesi ve sürüm kaynağı (Gezgin, görev çubuğu, "Uygulamalar"). winresource yalnız Windows
// üzerinde derlenirken vardır; Linux'tan çapraz derlemede kaynak eklenmez (pencere simgesi yine de gömülüdür).
#[cfg(windows)]
fn windows_resource() {
    println!("cargo:rerun-if-changed=assets/vulu.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/vulu.ico");
    res.set("ProductName", "vulu Launcher");
    res.set("FileDescription", "vulu Launcher");
    res.compile().expect("Windows kaynağı");
}
#[cfg(not(windows))]
fn windows_resource() {}
