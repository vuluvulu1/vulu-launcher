# Privacy policy

This policy covers vulu Launcher (Windows and Linux). Last updated: 2 January 2027. [Türkçe özet](#türkçe-özet)

vulu Launcher contains no advertising, tracking or usage analytics. Error reports (version 0.34.0 and later) are sent only if
you allow them. The launcher makes the connections below. As with any internet connection, the other side can see your IP
address and the program's name and version.

## vulu server (vuluvulu.com.tr)

| When | What is sent | How to turn it off |
|---|---|---|
| Signing in | User name and password (HTTPS). The password is never written to disk; the session token is kept in the operating system's credential store | Sign out |
| At start and every 6 hours | Update check; if you are signed in, the request also carries your session token | Not available (needed for security fixes) |
| While signed in | Your online status; with "show what I play" on, also the pack, game version and server | Settings → Community: "Online only" or "Hidden" |
| Searching, installing or updating packs | Search words, requested pack and mod ids, hashes of mod files | Do not use these features |
| When an error occurs, only if you allowed it | The error message, preceding warning and error log lines, launcher version, operating system, game and mod loader version. Your computer and account names, file paths, session tokens, e-mail and IP addresses are removed first; who sent the report is not stored. Errors not seen for 90 days are deleted | Settings → Launcher: "Report errors to vulu" (asked at start; off until you answer) |
| Uploading a skin, server chat | The skin or the message | Do not use |
| Direct messages | End-to-end encrypted messages; the server sees who wrote to whom and when, not the content. A backup of your private key is stored encrypted with your password | Do not use |

If the server cannot be reached directly, its address is looked up through Cloudflare, Google or Quad9 DNS; if that fails
too, requests (including sign-in) pass through the project's own relay running on Cloudflare.

## Third parties

| Service | Why | Policy |
|---|---|---|
| Mojang / Microsoft | Game files and Java | https://privacy.microsoft.com/privacystatement |
| Fabric, Quilt, Forge (and its mirror, CreeperHost), NeoForge | Mod loaders | Their own sites |
| CurseForge | Mod and pack files | https://www.curseforge.com/privacy-policy |
| Modrinth | Only when a pack lists a file hosted there | https://modrinth.com/legal/privacy |
| Prism Launcher metadata | Only for some packs imported from Prism Launcher or MultiMC | https://prismlauncher.org |
| GitHub | Fallback address for updates | https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement |
| authlib-injector (yushi.moe) | File the game needs to recognise a vulu session | Its own site |
| Ely.by | Only if you copy a skin from there: the Ely.by user name you type | https://ely.by |
| Radio Browser and the station you pick | Only when you use the radio | https://www.radio-browser.info |
| Discord | If Discord is running: name, picture, version and play time of the pack. Can be turned off in Settings | https://discord.com/privacy |
| mclo.gs | Your game log, only if you confirm "share log". Your computer user name and session tokens are removed first | https://mclo.gs |

Mods you install and Minecraft servers you join are independent of vulu and may make their own connections.

## Data on your computer

Packs, worlds, settings and logs stay on your computer. They are deleted too if you tick "Also delete my game data" when
uninstalling.

## Questions and deletion requests

https://github.com/vuluvulu1/vulu-launcher/issues (public; do not post personal information).

## Türkçe özet

- Reklam, izleme ve kullanım istatistiği yok. Hata raporu (0.34.0 ve sonrası) yalnız izin verirsen gönderilir; adların, dosya
  yolların, oturum anahtarların, e-posta ve IP adresleri önce silinir. Ayarlar → Launcher'dan kapatılır.
- Şifren bilgisayara yazılmaz. vulu sunucusu giriş bilgilerini, çevrimiçi durumunu, açıksa ne oynadığını, paket aramalarını,
  yüklediğin skini ve sohbet mesajlarını alır.
- Direkt mesajlar uçtan uca şifrelidir. Sunucu kime ve ne zaman yazdığını görür, içeriğini göremez.
- Oyun, mod yükleyici ve mod dosyaları kendi kaynaklarından iner; bu siteler IP adresini görebilir. Ely.by, radyo, Discord ve
  mclo.gs bağlantıları yalnız o özellikler kullanılınca kurulur.
- Paketler, dünyalar, ayarlar ve günlükler bilgisayarında kalır.
- Soru ve silme isteği: [GitHub Issues](https://github.com/vuluvulu1/vulu-launcher/issues). Herkese açıktır, kişisel bilgi yazma.
