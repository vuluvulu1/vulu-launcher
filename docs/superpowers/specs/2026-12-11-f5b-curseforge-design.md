# F5b — CurseForge (kısa tasarım)

Onay: kullanıcı 2026-12-11 "olduğu gibi onayladı" (kararlar dahil). Ekranlar işlevsel ve sade; görünüş F9'da elden geçer,
şimdi görünüşe vakit harcanmaz. İş akışı: parça sonunda tek inceleme.

## Neden
Rust launcher'da CurseForge yalnız vulu Packs içindeki dosyaları indiriyor; arama, modpack kurma, zip içe aktarma yok.
"Paket ekle"deki CurseForge kartı "yakında" diyor. C# launcher'da bunlar vardı (`Core/Services/CurseForgeService.cs`,
`Core/LauncherApp.CurseForge.cs`).

## Hedefler
1. **Arama:** CurseForge kartı arama katmanını açar; modpack'ler ada göre aranır, Minecraft sürümü, loader ve sıralama
   (ilgili / indirme / yeni / güncellenen) ile süzülür; sayfa sayfa sonuç.
2. **Ayrıntı:** sonuçta kısa açıklama + sürüm listesi; sürüm seçilip Kur. İndirmeye izin vermeyen modpack'te C# metniyle
   açık bilgi.
3. **Kurulum:** modpack yeni instance olur (ad, simge, modpack sürümü). İzinsiz modlar mevcut "elle indir" akışına düşer.
   Yarıda kalırsa F4'teki `.installing` temizliği.
4. **Zip içe aktarma:** dosya seçiciyle CurseForge modpack zip'i, aynı kurulum yolu.
5. **Sürüm değiştirme:** CurseForge'dan kurulmuş instance'ta sürüm seç; paketten gelen dosyalar yeni sürüme eşitlenir,
   kullanıcının eklediklerine dokunulmaz; önce F5a otomatik dünya yedeği.

## Kapsam dışı
Kendi instance'ına tek tek mod/kaynak paketi/shader ekleme (F5c); mod güncelleme ve çökme yardımcısı (F5d); Modrinth.

## Kararlar
- API anahtarı launcher'da yok; istekler vulu-api `/curseforge/*` vekilinden (oturum gerekli): `search`, `categories`,
  `mods/:id`, `mods/:id/description`, `mods/:id/files`, `POST mods`, `POST files`.
- Davranış C# ile aynı: modpack sınıfı 4471, sıralama alanları (indirme 6, takip 2, yeni 11, güncellenen 3; sorgusuz
  varsayılan popülerlik 2), sayfa boyu C#'taki gibi, manifest + overrides, sürüm değişince eşitlenecek dosya listesi.
- Instance alanları C# adlarıyla (devralma uyumu): `iconUrl`, `modpackProjectId` (`curseforge:<id>`), `modpackVersion`,
  `packFiles`. İçerik kaynağı `curseforge`.
- İndirilen dosyalar yalnız izinli kaynaklardan (mevcut `allowed_source`), sha1 doğrulamalı; zip açma `resolve_inside`
  ve mevcut zip korumalarıyla.
- Ekranlar 720×440 içinde işlevsel; metinler `@tr` + `vulu.po`.
