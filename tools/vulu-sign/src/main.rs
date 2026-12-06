//! vulu-sign — sürüm manifestini ~/.config/vulu-release anahtarıyla imzalar.
//! Kural: anahtar asla üretilmez; yalnız mevcut PKCS#8 anahtar okunacak (F4).

fn main() {
    eprintln!("vulu-sign henüz uygulanmadı (F4). Anahtar okunmadı, üretilmedi.");
    std::process::exit(2);
}
