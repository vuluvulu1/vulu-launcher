# F5c — Kendi instance'ın (kısa tasarım)

Onay: kullanıcı 2026-12-11 "Onaylı, uygula" (kararlar dahil). Ekranlar işlevsel ve sade (görünüş F9'da). Parça sonunda tek inceleme.

## Neden
"Paket ekle"deki "Kendi instance'ım" kartı ve instance katmanındaki "İçerik" satırı "yakında" diyor. C#'ta vardı:
`instances.create/options/loaderVersions/content/setContentEnabled/removeContent`, CurseForge `InstallAsync` (bağımlılıklarla),
elle-indir yerleştirme.

## Hedefler
1. **Oluştur:** ad + Minecraft sürümü (yalnız release) + loader (vanilla/Fabric/Forge/NeoForge/Quilt) + loader sürümü → yeni
   instance, listede seçili. Listeler C# `GameLauncher.MinecraftVersionsAsync/LoaderVersionsAsync` kaynaklarıyla
   (NeoForge 1.20.1 istisnası dahil).
2. **İçerik katmanı:** sekmeler Modlar / Kaynak paketleri / Shader'lar; her öğe aç-kapat (`.disabled` eki, C# gibi) ve sil
   (iki adımlı). Oyun açıkken değişiklik kapalı.
3. **CurseForge'dan ekle:** instance'ın MC sürümü + loader'ına uygun mod/kaynak paketi/shader arama; bağımlılıklar da kurulur;
   izinsiz dosyalar elle-indir akışına; vanilla'ya mod yok.
4. **Bilgisayardan ekle:** dosya seçiciyle `.jar`/`.zip` doğru klasöre kopyalanır.
5. **Paket instance'ları:** vulu Packs instance'ında liste salt okunur. CurseForge modpack instance'ında kullanıcının eklediği
   içerik serbest, paketten gelen (`packFiles`/`from_pack`) kilitli.

## Kapsam dışı
Instance kopyalama, simge/arka plan, oyun ayarları, başka launcher'lardan içe aktarma, Modrinth (sonra istenirse). Mod
güncelleme/geri alma, doğrulama, eksik bağımlılık, çökme yardımcısı → F5d.

## Kararlar
- İçerik kaydı mevcut `InstalledContent` (kaynak `curseforge`, `projectId`, `versionId`, `file`, `fromPack`); yerel dosya
  kaynak `local`. C# alan adlarıyla, bilinmeyen alanlar korunur.
- İndirme yalnız `allowed_source`, sha1 + boyut; dosya adları `resolve_inside`.
- CF sınıfları C# ile aynı (mod 6, kaynak paketi 12, shader 6552); uyumlu dosya seçimi C# `CompatibleFilesAsync` gibi.
