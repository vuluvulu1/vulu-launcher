# F5d Bakım — tasarım + plan (kısa)

Onay: kullanıcı 2026-12-12 onayladı; daha az token/süre istedi → tek uygulayıcı, parça incelemesi yok (F5 sonunda tek inceleme).
Davranış kaynağı (salt okunur, `~/proje/vulu-launcher-legacy`): `Core/Services/CrashAnalyzer.cs`, `ModScanner.cs`, `ModBackups.cs`,
`Core/LauncherApp.Health.cs` (CheckUpdates/UpdateMod/RollbackMod), `LauncherApp.Missing.cs`, `LauncherApp.Verify.cs`.
Ekranlar işlevsel ve sade (F9). Kapsam dışı: değişiklik notu (changelog).

## Kurallar
- C# kalıpları ve metinleri olduğu gibi (çökme türleri: missing, mismatch, mixin, modError, java, ram-start, ram-heap, duplicate, driver, unknown).
- Okumalar sınırlı (C#'taki gibi); mod taraması jar'ın yalnız tanım dosyalarını okur (fabric.mod.json, quilt.mod.json,
  META-INF/mods.toml, META-INF/neoforge.mods.toml, gömülü jar tanımları).
- Eksik bağımlılık denetimi yalnız kendi instance'ı ve CF modpack instance'ında (vulu Packs değil); "Kur" ve "Yine de oyna".
- Mod güncelleme yalnız CF kaynaklı, kilitsiz içerikte; önce `mod-yedekleri`ne kopya, proje başına son güncelleme geri alınabilir;
  başarısız güncelleme yedeği siler. İndirmeler `allowed_source` + sha1; yollar `resolve_inside`.
- Doğrulama: kayıtlı içerik + paket dosyaları sha1; bozuk/eksik yeniden iner; kullanıcı dosyalarına dokunmaz.
- Oyun açıkken / iş sürerken güncelleme, geri alma, doğrulama kapalı (mevcut `take_instance_job`).
- Metinler `@tr` + `vulu.po`. Testler `-p`; commit öncesi bir kez tam kontrol. `.cargo/config.toml`'a dokunma; gerçek
  `~/.local/share/vuluLauncher` yazılmaz; ağsız testler. Türkçe commit, atıf yok, push yok.

## Görevler (her biri RED → GREEN → commit)
1. `vulu-core/src/crash.rs` + `vulu-play` bağlantısı: `analyze(exit, crash_report, latest_log, output, class_owner) -> Vec<Finding>`;
   çökmede arayüzde bulgu kartı (suçlu mod adı, eksik modda Kur). Testler: her tür için örnek metin. Commit `çökme yardımcısı`.
2. `vulu-core/src/modscan.rs`: jar tanımı okuma + `missing_dependencies(instance) -> Vec<Missing>`; OYNA öncesi uyarı katmanı
   (Kur → CF slug/kimlikle `content::install_cf`, Yine de oyna). Testler: fabric/forge/neoforge/quilt tanımları, gömülü jar,
   isteğe bağlı bağımlılık sayılmaz, minecraft/java/loader kimlikleri sayılmaz. Commit `eksik bağımlılık denetimi`.
3. `content.rs`'e `check_updates`, `update`, `rollback` (+ `mod-yedekleri`); içerik ekranında Güncellemeleri denetle / Güncelle /
   Hepsini güncelle / Geri al. Testler: yeni sürüm bulunur, kapalı mod kapalı kalır, kilitli atlanır, geri al eskisini koyar,
   başarısız indirme eski hâli korur. Commit `mod güncelleme ve geri alma`.
4. `verify(instance)` + instance ekranında Dosyaları doğrula (iş şeridi, sonuç özeti). Testler: bozuk dosya yeniden iner, eksik
   dosya iner, kullanıcı dosyası değişmez. Tam kontrol. Commit `dosya doğrulama`.
