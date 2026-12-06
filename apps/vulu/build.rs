fn main() {
    // Debug derlemede Slint hata ayıklama bilgisi: arayüz testleri öğeleri erişilebilirlik etiketiyle bulur.
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    // Kaynak dil Türkçe; çeviriler lang/<dil>/LC_MESSAGES/vulu.po içinden ikiliye gömülür.
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug).with_bundled_translations("lang")
        // .po bağlamsız: aynı metin her bileşende aynı çeviriyi alır
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    println!("cargo:rerun-if-changed=lang");
    slint_build::compile_with_config("ui/main.slint", config).expect("slint derlemesi");
}
