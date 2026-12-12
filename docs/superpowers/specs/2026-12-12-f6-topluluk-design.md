# F6 — Topluluk ve küçükler (kısa tasarım)

Onay: kullanıcı 2026-12-12 "Onaylı, uygula" (kararlar dahil). Ekranlar işlevsel ve sade (görünüş F9'da). Parça başına tek inceleme, F6 sonunda genel inceleme.
Davranış kaynağı (salt okunur, `~/proje/vulu-launcher-legacy`): `Core/LauncherApp.Community.cs`, `LauncherApp.Friends.cs`,
`LauncherApp.Radio.cs`, `Services/RadioService.cs`, `Services/ServerPing.cs`, `Services/DiscordPresence.cs`,
`Services/ManualFiles.cs`, `Services/LogShare.cs`, `LauncherApp.Library.cs` (kısayollar), vulu-api `routes/servers.js`,
`routes/users.js` (presence), `routes/friends.js`, `routes/radio.js`.

Rapordaki F6 satırı: arkadaşlar / kim oyunda (+SSE), sunucu durumu + Katıl + sohbet, radyo (symphonia + cpal), Discord durumu,
masaüstü kısayolu, elle indirilen CF dosyaları. Rapordaki "Tut" listesinden henüz yapılmamış küçük: günlüğü paylaşma (mclo.gs).
Kapsam dışı (kararlar): DM, sosyal akış, ilerleme, kayıt (siteye); tur ve çoklu oyun (çıktı); bildirim merkezi (çıktı);
arkadaşlık isteği gönderme/kabul (sitede); sunucu ekleme/düzenleme ve radyoya şarkı yükleme (admin işi, web/F7).

## F6a — Topluluk: kim oynuyor, arkadaşlar, sunucular

1. **Durum bildirme:** girişten sonra 45 sn'de bir ve durum değişince `POST /users/me/presence` (launcher'da / oynuyor:
   instance, MC sürümü, loader, paket, sunucu). Ayar `presenceMode`: `full` (ne oynadığım görünsün, varsayılan) / `online`
   / `hidden` (`DELETE /users/me/presence`). Çıkışta ve kapanırken `DELETE`.
2. **Topluluk katmanı** (ana ekranda yeni düğme): iki sekme.
   - *Kim oynuyor:* `GET /users/presence` — çevrimiçi herkes, arkadaşlar önde; ne oynadığı (instance, sunucu). Katman açıkken
     45 sn'de bir yenilenir.
   - *Arkadaşlar:* `GET /friends` — arkadaşlar (çevrimiçi/oyunda bilgisiyle), gelen istek sayısı; "Siteden yönet" bağlantısı.
3. **Sunucular katmanı:** `GET /servers` listesi; her sunucu için durum (Minecraft "server list ping": çevrimiçi mi, kişi
   sayısı, sürüm, gecikme, MOTD düz metin) Rust'ta yazılır (`vulu-net`, ağ testleri yerel sahte sunucuyla).
   - *Katıl:* sunucunun paketi kuruluysa o instance ile açılır; kurulu değilse "önce paketi kur"; paketsiz sunucuda seçili
     instance. 1.20+ sürümlerde `--quickPlayMultiplayer host:port`, eskilerde `--server/--port`.
   - *Sohbet* (`chat: true` olan sunucuda): son satırlar `GET /servers/:id/chat`, açıkken 3 sn'de bir `?after=`; "daha eski"
     `?before=`; gönder `POST` (1–200 karakter; sunucunun hız sınırı mesajı gösterilir).

Kararlar: **SSE yok, yoklama** — `/events` vulu-api'de yok; sunucuya dokunmadan C#'taki gibi yoklanır (SSE sonra eklenebilir).
"X oyuna girdi" bildirimi yok (bildirim merkezi çıktı). MOTD renkleri ve sunucu simgesi F9'a.

## F6b — Radyo

1. **Kaynaklar:** "vulu Radyo" (adminlerin yüklediği şarkılar, `GET /radio/songs`, dosya `GET /radio/songs/:id/file`,
   `cache/radio`'da saklanır, 500 MB'ı geçince en eski çalınanlar silinir) + türlere göre internet radyoları (radio-browser.info
   aynaları; Lo-fi, Chill, Oyun müzikleri, Türkçe pop, Rock, Elektronik; yalnız MP3/AAC/OGG, 6 saat önbellek).
2. **Çalar:** symphonia (çözme) + cpal (ses çıkışı) ayrı bir iş parçacığında; dış program yok. Çal/durdur, sonraki/önceki,
   ses düzeyi; son istasyon ve ses düzeyi hatırlanır. Oyun açılınca radyo sürer (C# gibi); kullanıcı durdurur.
3. **Arayüz:** ana ekranda küçük radyo şeridi (çalan + çal/durdur) ve radyo katmanı (tür seçimi, liste, arama).

Kararlar: HLS (`.m3u8`) yayınları şimdilik yok — Türkçe pop'taki sabit Kral Pop ve Pal Nostalji bunlar; Joy FM (AAC) kalır.
Favoriler F9'a. **Derleme için Linux'ta `alsa-lib-devel` gerekir** (cpal ALSA'yı kullanır; çalışma anında PipeWire/Pulse
ALSA üzerinden çalar). Bu paket şu an kurulu değil: `sudo dnf install alsa-lib-devel`.

## F6c — Küçükler

1. **Discord durumu:** `discord-rich-presence` crate'i (Linux'ta `$XDG_RUNTIME_DIR/discord-ipc-N`, Windows'ta named pipe).
   Uygulama kimliği C#'taki (1560770125177684048). "Launcher'da" / "<instance> oynuyor (MC sürümü, loader, sunucu adı)",
   "vulu Launcher'ı indir" düğmesi. Ayar `discordPresence` (varsayılan açık). Tepsideyken gizli (oyun açıksa "oynuyor" kalır).
   Discord kapalıysa sessizce 30 sn'de bir yeniden dener.
2. **Masaüstü kısayolu:** instance katmanında "Masaüstüne kısayol" (Oyna) ve sunucu satırında (Katıl). Kısayol launcher'ı
   `--play <instance>` / `--join <sunucu>` ile açar; launcher zaten açıksa istek çalışan kopyaya iletilir (mevcut tek kopya
   kanalı genişler). Simge: paket görseli → Windows'ta `.ico`, Linux'ta `.png` + `.desktop`; görsel yoksa launcher simgesi.
   F4'teki kısayol kodu (`vulu-update` integ_linux/integ_windows) yeniden kullanılır.
3. **Elle indirilen CF dosyaları:** bugün liste + sayfa bağlantısı var. Eklenen: "Aç" sayfayı sistem tarayıcısında açar; liste
   açıkken İndirilenler klasörü 3 sn'de bir taranır; boyutu ve sha1'i tutan dosya instance'taki yerine kopyalanır (önce
   `.vulu-part`, sonra yerine), İndirilenler'den silinir, kayda eklenir. Yanlış sürüm / boş (yarım) indirme / `x (1).jar`
   ayırt edilip satırda söylenir (C# metinleri).
4. **Günlüğü paylaş (mclo.gs):** konsolda ve çökme kartında "Günlüğü paylaş" → önce sorulur; `latest.log` (en çok 25 000 satır)
   kullanıcı adı ve oturum anahtarları gizlenerek yüklenir, bağlantı panoya kopyalanır.
5. **Tepside bellek ölçümü** (F0'da "tepsi F6" diye kalmıştı): f6.md'ye yazılır.

## Ortak kurallar
- Metinler `@tr` + `vulu.po` (TR/EN). Ağ testleri yerel sahte sunucuyla, gerçek ağa çıkmaz. Yollar `resolve_inside`.
- Gerçek `~/.local/share/vuluLauncher` yazılmaz; canlı deneme dev kökünde. `.cargo/config.toml`'a dokunulmaz.
- Testler `-p`; commit öncesi bir kez tam kontrol (test + clippy + xwin). Türkçe commit, atıf yok, push yok.
