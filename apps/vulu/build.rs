fn main() {
    // Debug derlemede Slint hata ayıklama bilgisi: arayüz testleri öğeleri erişilebilirlik etiketiyle bulur.
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    // Kaynak dil Türkçe; çeviriler lang/<dil>/LC_MESSAGES/vulu.po içinden ikiliye gömülür.
    let mut config = slint_build::CompilerConfiguration::new().with_debug_info(debug).with_bundled_translations("lang")
        // .po bağlamsız: aynı metin her bileşende aynı çeviriyi alır
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    // Release: simgeler ikiliye dosya olarak gömülür (tek dosya). `EmbedForSoftwareRenderer` kullanılmaz: yazı tipini de
    // yalnız .slint'te geçen harflerle resim olarak gömer; paket/oyuncu adındaki başka harfler (î, é, Kiril…) kaybolur,
    // kalın yazı çıkmaz. Debug'da dosya yolu kullanılır.
    if !debug && std::env::var_os("CARGO_FEATURE_GPU").is_none() {
        config = config.embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    }
    // `deneme` yapısında debug_assertions açık: konsol kararı ona değil profile bağlı
    println!("cargo:rustc-check-cfg=cfg(no_console)");
    if !debug {
        println!("cargo:rustc-cfg=no_console");
    }
    println!("cargo:rerun-if-changed=../../crates/vulu-update/assets/vulu.png");
    println!("cargo:rerun-if-changed=lang");
    slint_build::compile_with_config("ui/main.slint", config).expect("slint derlemesi");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        windows_resource();
    }
}

// Windows hedefi: exe simgesi ve sürüm kaynağı (Gezgin, görev çubuğu, "Uygulamalar"). Linux'tan çapraz derlemede
// (cargo xwin) winresource kaynak derleyici olarak `llvm-rc` kullanır.
fn windows_resource() {
    println!("cargo:rerun-if-changed=assets/vulu.ico");
    println!("cargo:rerun-if-env-changed=VULU_VERSION");
    let mut res = winresource::WindowsResource::new();
    // Yayında sürümün tek kaynağı VULU_VERSION (vulu-core::VERSION ile aynı). Kod imzalama bu alanları denetler.
    if let Ok(v) = std::env::var("VULU_VERSION") {
        let mut parts = v.split('-').next().unwrap_or("").split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        let mut part = || parts.next().unwrap_or(0) & 0xffff;
        let number = part() << 48 | part() << 32 | part() << 16;
        res.set("ProductVersion", &v);
        res.set("FileVersion", &v);
        res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
        res.set_version_info(winresource::VersionInfo::FILEVERSION, number);
    }
    res.set_icon("assets/vulu.ico");
    res.set("ProductName", "vulu Launcher");
    res.set("FileDescription", "vulu Launcher");
    res.compile().expect("Windows kaynağı");
}
