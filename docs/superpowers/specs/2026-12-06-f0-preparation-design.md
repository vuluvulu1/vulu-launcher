# F0 (hazırlık) — kısa tasarım, 2026-12-06

Kullanıcı onayı: 2026-12-06.

## Amaç
Rust yeniden yazımının zeminini kurmak ve "önce/sonra" karşılaştırması için başlangıç rakamlarını almak.
Bitti: prototip Linux ve Windows için derleniyor; başlangıç ölçümleri bir nota yazıldı.

## Kullanıcı kararları (bu oturum)
- Yeni, yalnız yerel git reposu. Eski C# repo'su kullanıcı tarafından `vulu-launcher-legacy` yapılacak, yeni repo
  GitHub'da `vulu-launcher` adını alacak. O ana kadar yerel klasör: `~/proje/vulu-launcher-rs` (geçici ad; klasör adı
  koda gömülmez, sonradan yeniden adlandırılabilir).
- GitHub'a push yok. Commit'lerde Claude co-author/katkıcı satırı yok.
- Workspace rapordaki gibi; `apps/vulu-admin` şimdi açılmaz, README'de F7 için anılır.
- Sistem paketlerini kullanıcı `sudo dnf` ile kurar.
- C# launcher'a kalıcı değişiklik yok.

## Yaklaşımlar (çapraz derleme)
1. **cargo-xwin → x86_64-pc-windows-msvc** (seçilen, rapor kararı): MSVC ABI, Slint/winit'in birinci sınıf hedefi; clang-cl + lld-link gerekir.
2. mingw (x86_64-pc-windows-gnu): Fedora paketiyle kolay ama Slint/skia ve bazı crate'lerde daha az denenmiş; ileride imza/kurulum için MSVC tercih.
3. Windows sanal makinede yerel derleme: disk ve zaman maliyeti yüksek; F0 için gereksiz.

## İçerik
1. **Workspace**: `crates/{vulu-net,vulu-launch,vulu-auth,vulu-core,vulu-update}` (boş lib + tek test),
   `apps/{vulu,vulu-cli}`, `tools/vulu-sign`. Kök `Cargo.toml`'da `[workspace.package]` (sürüm 0.0.1, AGPL-3.0-only,
   edition 2024), `[profile.release]`: `lto="fat"`, `codegen-units=1`, `strip=true`, `panic="abort"`, `opt-level="s"` denenip ölçülür.
   `rust-toolchain.toml` (stable + windows-msvc hedefi).
2. **Çapraz derleme**: `cargo xwin build --release --target x86_64-pc-windows-msvc -p vulu`; `tools/build-windows.sh`.
   Windows ikilisi Wine varsa duman testi, yoksa yalnız derleme + `file` çıktısı.
3. **Slint prototipi** (`apps/vulu`): tek pencere; giriş görünümü (kullanıcı adı/şifre, sahte) → paket listesi
   (sabit 3–4 öğe, seçili paket ayrıntısı) → Oyna düğmesi + sahte ilerleme çubuğu (tokio görevinden
   `invoke_from_event_loop` ile). Kütüphane temasının sade hali: kâğıt zemin, koyu mürekkep, serif başlık;
   renkler tek `theme.slint` dosyasında. Türkçe karakter denemesi (ğüşıöç İ). "Made with Slint" atfı Hakkında satırında.
   Ölçüm: ikili boyutu (Linux/Windows), ilk kareye süre, 5 dk boşta Pss (`smaps_rollup`), femtovg vs yazılım çizici.
4. **0.30.2 ölçümü**: `~/proje/vulu-launcher` DEBUG derlemesi `VULU_PERF=<dosya>` ile, soğuk/sıcak birkaç açılış.
   Geçici DEBUG yaması: CmlLib `StartInfo` (FileName + Arguments + ortam) `launcher.log`'a; vulu resmi (26.3 Fabric)
   ve varsa bir Forge paketi için komut satırı yakalanır → F1 altın örnekleri. Yama commit edilmez, sonunda
   yalnız yamalanan dosya `git checkout -- <dosya>` ile geri alınır (repoda başka açık değişiklik yok, 75b0f59).
   Not: tek kopya kilidi yüzünden çalışan launcher kapatılmalı (kullanıcıdan istenecek).
5. **Not**: ölçümler `docs/measurements/f0.md` (repo) + paylaşılan notlar klasörüne kısa özet.

## Kapsam dışı
Gerçek ağ/giriş/başlatma kodu (F1–F2), kurulum penceresi, imzalayıcının gerçek işi (`vulu-sign` yalnız iskelet;
anahtar okunmaz, asla üretilmez).
