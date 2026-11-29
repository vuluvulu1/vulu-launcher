using System.Text.Json;

namespace VuluLauncher
{
    /// <summary>
    /// Arayüzün çağırdığı komutların tamamı. Arayüz yalnızca görüntüler ve sorar;
    /// giriş, izin kontrolü, güncelleme ve oyun başlatma kararları burada verilir.
    /// </summary>
    internal sealed partial class LauncherApp
    {
        private readonly Bridge _bridge;
        private readonly IPlatformHost _host;

        private LoginService _login = new();
        private readonly ApiClient _api;
        private readonly LauncherUpdateService _launcherUpdates = new();
        private readonly JavaManager _java;
        private readonly ModrinthService _modrinth;
        private readonly CurseForgeService _curseforge;
        private readonly RadioService _radio = new();
        private readonly GameSet _game;
        /// <summary>Süren açılışın iptali (game.stop).</summary>
        /// <summary>Açılmakta olan paketlerin Durdur'u (paket kimliğine göre).</summary>
        private readonly System.Collections.Concurrent.ConcurrentDictionary<string, CancellationTokenSource> _playCancel = new();
        /// <summary>Açık oyunların bilgisi: biri kapanınca presence ve Discord açık kalan oyunu gösterir.</summary>
        private readonly System.Collections.Concurrent.ConcurrentDictionary<string, (LaunchTarget Target, string? PackId, string? Join)> _playing = new();
        private readonly DiscordPresence _discord = new();

        private VuluShared.ReleaseManifest? _latestLauncher;

        public LauncherApp(Bridge bridge, IPlatformHost host)
        {
            _bridge = bridge;
            _host = host;
            CredentialManager.Protect = host.Protect;
            CredentialManager.Unprotect = host.Unprotect;
            LocalFiles.Url = host.FileUrl;
            VuluShared.ServerConnection.Log = text => LogFile.Write("[bağlantı] " + text);
            _api = new ApiClient(() => _login.Token);
            _java = new JavaManager(Log);
            _modrinth = new ModrinthService(Log);
            _curseforge = new CurseForgeService(_api, Log);
            _game = new GameSet(Log, _java, host.GameRunner);
            _game.BootProgress += (id, status) => _bridge.Emit("gameBoot", new { instanceId = id, phase = status.Phase, elapsedMs = status.ElapsedMs, expectedMs = status.ExpectedMs });
            _game.Ready += (id, ms) => { _bridge.Emit("gameReady", new { instanceId = id, ms }); OnGameWindow(); };
            _game.Exited += (id, exit) =>
            {
                StopPlayTime(id);
                _playing.TryRemove(id, out _);
                _bridge.Emit("gameExited", new { instanceId = id, running = _game.RunningIds });
                _ = ReportCrashIfAnyAsync(exit);
                // Başka oyun açık kaldıysa presence ve Discord onu gösterir
                if (_playing.Values.LastOrDefault() is { Target: not null } other)
                {
                    PresencePlaying(other.Target, other.PackId, other.Join);
                    _discord.ShowPlaying(other.Target.Name, other.Target.McVersion, other.Target.Loader, null, null, other.Join != null);
                    return;
                }
                Interlocked.Exchange(ref _afterWindow, null);
                _discord.ShowIdle(); PresenceIdle();
                // Bellek için simge durumuna alındıysa son oyun kapanınca launcher geri gelir
                if (Interlocked.Exchange(ref _hidForMemory, 0) == 1) _host.BringToFront();
            };
            // Arayüz hangi sayfada olunduğunu (ve Oyna'da seçili instance'ı) bildirir
            _bridge.On("discord.page", args =>
            {
                string page = args.Str("page");
                string? name = string.IsNullOrWhiteSpace(args.Str("instance")) ? null : args.Str("instance").Trim();
                _discord.ShowPage(page, name, args.Str("mcVersion"), args.Str("loader"));
                return Task.FromResult<object?>(null);
            });
            _discord.ShowIdle();
            _discord.SetEnabled(_host.IsDesktop && AppSettings.Current.DiscordPresence);
            DownloadJob.Emit = snapshot => _bridge.Emit("download", snapshot);
        }

        public void RegisterCommands()
        {
            // ── Pencere ───────────────────────────────────────────────────
            _bridge.OnInline("window.dragStart", _ => _host.BeginWindowDrag());
            _bridge.OnInline("window.dragMove", _ => _host.MoveWindowDrag());
            _bridge.OnInline("window.minimize", _ => _host.Minimize());
            _bridge.OnInline("window.close", _ => CloseWindow());

            // ── Uygulama ──────────────────────────────────────────────────
            _bridge.On("app.init", _ => Task.FromResult<object?>(Init()));
#if DEBUG
            // Yalnızca geliştirme derlemesinde: bildirim kartını denemek için
            _bridge.On("debug.notify", args => { ShowNotification(args.Str("title"), args.Str("body"), args.Str("tag")); return Task.FromResult<object?>(null); });
#endif
            _bridge.On("app.wake", async _ => await WakeServerAsync());
            _bridge.On("app.restart", _ =>
            {
                if (_game.IsRunning) throw new InvalidOperationException("Oyun açıkken launcher yeniden başlatılamaz; önce oyunu kapat.");
                _host.Restart();
                return Task.FromResult<object?>(null);
            });

            _bridge.On("auth.login", async args => await LoginAsync(args));

            _bridge.On("launcher.check", async _ => await CheckLauncherVersionAsync());
            // Yenilikler: kurulu sürümün notları (yayın bilgisinden; yayındaki son sürüm bu değilse notlar boş döner)
            _bridge.On("launcher.notes", async _ =>
            {
                var (_, latest) = await _launcherUpdates.CheckForUpdateAsync();
                string current = VuluShared.Releases.Clean(LauncherUpdateService.LocalVersion);
                bool same = latest != null && VuluShared.Releases.Clean(latest.Version) == current;
                return new { version = current, notes = same ? latest!.Notes : null };
            });
            _bridge.On("launcher.update", async _ => _host.CanSelfUpdate ? StartLauncherUpdate() : await InstallAndroidUpdateAsync());
            _bridge.On("launcher.allowInstalls", _ => { _host.OpenInstallPermissionSettings(); return Task.FromResult<object?>(null); });

            _bridge.On("game.play", async args => await PlayAsync(args.Str("instanceId"), args.Int("ramGb"), args.Str("mcVersion"), args.Bool("ignoreMissing"), args.Str("join"), args.Bool("ignoreFiles")));
            _bridge.On("mods.installMissing", async args => await InstallMissingAsync(RequireGameDevice(args.Str("instanceId")), args));
            // Durdur: paketin açılışı ya da oyunu; kimlik verilmezse hepsi
            _bridge.On("game.stop", args =>
            {
                string id = args.Str("instanceId");
                foreach (var (key, cts) in _playCancel) if (id.Length == 0 || key == id) cts.Cancel();
                _game.Stop(id.Length == 0 ? null : id);
                return Task.FromResult<object?>(null);
            });
            _bridge.On("game.versions", async _ => { RequireLogin(); return await LoaderCatalog.MinecraftVersionsAsync(); });

            RegisterInstanceCommands();
            RegisterCurseForgeCommands();
            RegisterPackCommands();
            RegisterHealthCommands();
            RegisterCommunityCommands();
            RegisterFriendCommands();
            RegisterVerifyCommands();
            RegisterProjectDetailCommands();
            RegisterInstalledIndexCommands();
            // İndirme paneli: duraklat / sürdür / iptal et
            _bridge.On("downloads.pause", args => Task.FromResult<object?>(new { ok = DownloadJob.Pause(args.Int("id"), args.Bool("paused")) }));
            _bridge.On("downloads.cancel", args => Task.FromResult<object?>(new { ok = DownloadJob.Cancel(args.Int("id")) }));
            RegisterWorldCommands();
            RegisterMessageCommands();
            RegisterLibraryCommands();
            RegisterSocialCommands();

            // Açılışta sunucuya bir istek atılır; bağlantı (DNS, TLS) giriş yapılana kadar ısınmış olur
            _ = Task.Run(async () => { try { using var _ = await Downloader.Http.GetAsync(ApiConfig.BaseUrl + "/ping"); } catch { } });
            RegisterProfileCommands();
            RegisterProgressCommands();
            RegisterMicrosoftCommands();

            // ── Admin ─────────────────────────────────────────────────────
            RegisterAdminCommands();
            RegisterRadioCommands();
        }

        public void Shutdown()
        {
            StopPlayTime();
            _bridge.Shutdown();
        }

        /// <summary>Bildirime tıklanınca launcher öne gelir ve ilgili sayfa açılır.</summary>
        /// <remarks>
        /// Bildirim bekletilir ve arayüze yalnızca haber verilir; arayüz hazır olunca (giriş yapılmışsa hemen, değilse
        /// girişten sonra) "app.takeNotification" ile alır. Uygulama kapalıyken dokunulan bildirim böylece kaybolmaz.
        /// </remarks>
        public void OnNotificationClicked(string? tag)
        {
            _host.BringToFront();
            if (tag == null) return;
            lock (_actionGate) _pendingNotification = tag;
            _bridge.Emit("notificationClicked");
        }

        /// <summary>
        /// Bütün bildirimler buradan geçer. Windows'ta her zaman masaüstünde Steam'deki gibi kart olarak; diğer
        /// platformlarda launcher öndeyse arayüzün içinde, değilse sistem bildirimi olarak gösterilir.
        /// </summary>
        // Oyun bellek yetmesin diye launcher simge durumuna alındıysa 1 (oyun kapanınca pencere geri açılır)
        private int _hidForMemory;

        // Bildirim merkezi: son bildirimler bellekte tutulur. Launcher simge durumundayken (arayüz kapalı) gelenler de
        // kaybolmaz; pencere açılınca arayüz "notifications.list" ile alır.
        private const int NotificationHistory = 50;
        private readonly List<NotificationEntry> _notifications = new();
        private long _notificationSeq;

        private sealed record NotificationEntry(long Id, string Title, string Body, string Tag, DateTime At, string? Avatar);

        private object NotificationJson(NotificationEntry n) => new { id = n.Id, title = n.Title, body = n.Body, tag = n.Tag, at = n.At, avatar = n.Avatar };

        private object ListNotifications()
        {
            lock (_notifications) return _notifications.AsEnumerable().Reverse().Select(NotificationJson).ToList();
        }

        private void ShowNotification(string title, string body, string tag)
        {
            // Bildirim bir kişiden geliyorsa (mesaj, istek, oyunda, davet) kartta onun profil resmi görünür
            _ = Task.Run(async () =>
            {
                string? avatar = PersonOfTag(tag) is { } person ? await AvatarFileAsync(person) : null;
                string? avatarUrl = avatar == null ? null : LocalFiles.Url(avatar);
                NotificationEntry entry;
                lock (_notifications)
                {
                    entry = new NotificationEntry(++_notificationSeq, title, body, tag, DateTime.UtcNow, avatarUrl);
                    _notifications.Add(entry);
                    if (_notifications.Count > NotificationHistory) _notifications.RemoveAt(0);
                }
                try
                {
                    _bridge.Emit("notification", NotificationJson(entry));
                    if (_host.IsForeground && !_host.NotifiesOnDesktop) _bridge.Emit("toast", new { title, body, tag, avatar = avatarUrl });
                    else _host.Notify(title, body, tag, avatar);
                }
                catch { /* bildirim gösterilemezse launcher etkilenmez */ }
            });
        }

        /// <summary>
        /// Sohbet okununca o kişinin mesaj ve davet bildirimleri bildirim merkezinden kalkar (görülmüş mesaj zilde
        /// kalmasın); arayüz "notificationsRemoved" ile kaldırır.
        /// </summary>
        private void DismissMessageNotifications(string user)
        {
            List<long> removed;
            lock (_notifications)
            {
                removed = _notifications.Where(n => n.Tag == "dm:" + user || n.Tag.StartsWith("invite:" + user + ":", StringComparison.Ordinal)).Select(n => n.Id).ToList();
                if (removed.Count == 0) return;
                _notifications.RemoveAll(n => removed.Contains(n.Id));
            }
            try { _bridge.Emit("notificationsRemoved", new { ids = removed }); } catch { /* arayüz kapalıysa listede zaten yok */ }
        }

        /// <summary>Etiketten kişi: "dm:ali", "friend:ali", "profile:ali", "invite:ali:sunucu".</summary>
        private static string? PersonOfTag(string tag)
        {
            var parts = tag.Split(':');
            return parts.Length >= 2 && parts[0] is "dm" or "friend" or "profile" or "invite" && parts[1].Length > 0 ? parts[1] : null;
        }

        private static readonly System.Text.RegularExpressions.Regex SafeUsername = new("^[A-Za-z0-9_.-]{1,32}$");

        /// <summary>
        /// Kişinin profil resmi (önbellekte; bir gün tazelenir). Resmi yoksa bir saat boyunca yeniden sorulmaz.
        /// Resim sunucudaki herkese açık adresten alınır; en fazla 2 MB.
        /// </summary>
        private static async Task<string?> AvatarFileAsync(string username)
        {
            if (!SafeUsername.IsMatch(username)) return null;
            string dir = Path.Combine(AppPaths.AppData, "cache", "avatars");
            string file = Path.Combine(dir, username + ".img"), none = Path.Combine(dir, username + ".none");
            try
            {
                if (File.Exists(file) && DateTime.UtcNow - File.GetLastWriteTimeUtc(file) < TimeSpan.FromDays(1)) return file;
                if (File.Exists(none) && DateTime.UtcNow - File.GetLastWriteTimeUtc(none) < TimeSpan.FromHours(1)) return null;
                Directory.CreateDirectory(dir);
                using var response = await Downloader.Http.GetAsync($"{ApiConfig.BaseUrl}/users/{Uri.EscapeDataString(username)}/avatar");
                if (response.StatusCode == System.Net.HttpStatusCode.NotFound)
                {
                    File.WriteAllText(none, "");
                    if (File.Exists(file)) File.Delete(file);
                    return null;
                }
                if (!response.IsSuccessStatusCode) return File.Exists(file) ? file : null;
                byte[] data = await response.Content.ReadAsByteArrayAsync();
                if (data.Length is 0 or > 2 * 1024 * 1024) return File.Exists(file) ? file : null;
                await File.WriteAllBytesAsync(file, data);
                if (File.Exists(none)) File.Delete(none);
                return file;
            }
            catch { return File.Exists(file) ? file : null; }
        }

        private void Log(string text, string level)
        {
            if (level == "error") LogFile.Write("[hata] " + text);
            _bridge?.Log(text, level == "replace" ? "accent" : level, replaceLast: level == "replace");
        }

        // ════════════════════════════════════════════════════════════════
        // UYGULAMA / GİRİŞ
        // ════════════════════════════════════════════════════════════════
        private object Init()
        {
            var (username, password) = CredentialManager.Load();
            return new
            {
                version = LauncherUpdateService.LocalVersion,
                platform = _host.Platform,
                canLaunchGame = _host.CanLaunchGame,
                isDesktop = _host.IsDesktop,
                apiBaseUrl = ApiConfig.BaseUrl,
                savedUsername = username,
                // Kayıtlı şifre arayüze gönderilmez; arayüz sadece var olduğunu bilir
                hasSavedPassword = !string.IsNullOrEmpty(password),
                ramOptionsGb = PackCatalog.RamOptionsGb,
                totalRamGb = MemoryCheck.Read()?.TotalGb ?? 0,
                settings = AppSettings.Current,
                // Pencere bildirim alanından geri açıldıysa oturum hâlâ açıktır: arayüz giriş ekranını atlayıp devam eder
                session = string.IsNullOrEmpty(_login.Token) ? null : new { username = _login.Username, isAdmin = _login.IsAdmin },
                gameRunning = _game.IsRunning,
                runningIds = _game.RunningIds
            };
        }

        /// <summary>Sunucuya ulaşılabildiğini denetler; giriş ekranı açılır açılmaz çağrılır.</summary>
        private static async Task<object?> WakeServerAsync()
        {
            try
            {
                using var http = VuluShared.ServerConnection.CreateClient(TimeSpan.FromSeconds(20));
                using var response = await http.GetAsync($"{ApiConfig.BaseUrl}/ping");
                return new { reachable = true };
            }
            catch
            {
                return new { reachable = false };
            }
        }

        /// <summary>
        /// Bilgisayar açılışında pencere açılmadan başlandığında: kayıtlı hesapla arka planda giriş yapılır ki mesaj ve
        /// bildirim denetimleri çalışsın. Pencere sonra açılınca arayüz bu oturumdan sürer. Kayıtlı şifre yoksa bir şey yapılmaz.
        /// </summary>
        /// <summary>Pencere açıldı ya da bildirim alanına gizlendi: Discord durumu yalnızca pencere açıkken görünür (oyun açıksa "oynuyor" kalır).</summary>
        public void OnWindowVisibilityChanged(bool visible)
        {
            _discord.SetHidden(!visible);
            if (visible) MaybeCheckUpdateOnOpen();
        }

        // ── Pencere açılınca güncelleme ──
        // Normal açılışta Updater sürümü zaten denetler. Bilgisayar açılışında launcher bildirim alanında, Updater'sız
        // başlar (açılışta güncelleme sormak sinir bozucu olurdu); kullanıcı simgeye tıklayıp pencereyi açınca denetlenir,
        // yeni sürüm varsa Updater açılıp kurar ve launcher'ı yeniden başlatır. Pencere uzun süre bildirim alanında
        // kaldıysa (günlerce açık kalabilir) her açılışta en çok yarım saatte bir yeniden denetlenir.
        private DateTime _lastUpdateCheck = DateTime.UtcNow;
        private int _checkingOnOpen;

        private void MaybeCheckUpdateOnOpen()
        {
            if (!_host.CanSelfUpdate || DateTime.UtcNow - _lastUpdateCheck < TimeSpan.FromMinutes(30)) return;
            if (Interlocked.Exchange(ref _checkingOnOpen, 1) == 1) return;
            _lastUpdateCheck = DateTime.UtcNow;
            _ = Task.Run(async () =>
            {
                try
                {
                    var (status, latest) = await _launcherUpdates.CheckForUpdateAsync();
                    LogFile.Write($"[güncelleme] pencere açılınca denetlendi: {status}");
                    if (status != UpdateCheckStatus.UpdateAvailable || latest == null) return;
                    // Oyun açıkken ya da bir şey inerken launcher kapatılmaz; bir sonraki açılışta yeniden denenir
                    if (_game.IsRunning || DownloadJob.AnyRunning) { _lastUpdateCheck = DateTime.MinValue; return; }
                    _latestLauncher = latest;
                    Log(L.F("Yeni launcher sürümü: v{0}; güncelleniyor.", VuluShared.Releases.Clean(latest.Version)), "warn");
                    _host.StartLauncherUpdate();
                }
                catch (Exception ex) { LogFile.Write("[güncelleme] pencere açılınca denetlenemedi: " + ex.Message); }
                finally { Interlocked.Exchange(ref _checkingOnOpen, 0); }
            });
        }

        public void StartInBackground()
        {
            _lastUpdateCheck = DateTime.MinValue;   // bildirim alanında başladı: sürüm denetlenmedi
            _discord.SetHidden(true);
            var (username, password) = CredentialManager.Load();
            if (string.IsNullOrEmpty(username) || string.IsNullOrEmpty(password)) return;
            _ = Task.Run(async () =>
            {
                for (int attempt = 0; attempt < 6 && string.IsNullOrEmpty(_login.Token); attempt++)
                {
                    try
                    {
                        var args = JsonSerializer.SerializeToElement(new { username, password = "", useSaved = true, remember = true });
                        if (await LoginAsync(args) is { } r && JsonSerializer.SerializeToElement(r).GetProperty("success").GetBoolean()) return;
                    }
                    catch { }
                    // Açılışta ağ henüz hazır olmayabilir: biraz bekleyip yeniden denenir
                    await Task.Delay(TimeSpan.FromSeconds(20 * (attempt + 1)));
                }
            });
        }

        /// <summary>Başlangıç kaydını ayarla eşitler (ayar değişince ve her açılışta; kurulum klasörü değişmişse yolu düzelir).</summary>
        public void ApplyStartWithSystem() => _host.SetStartWithSystem(AppSettings.Current.StartWithSystem);

        private async Task<object?> LoginAsync(JsonElement args)
        {
            string username = args.Str("username").Trim();
            string password = args.Str("password");
            bool remember = args.Bool("remember");

            // Arayüz kayıtlı şifreyi görmez; "kayıtlı şifreyi kullan" derse burada yüklenir
            if (args.Bool("useSaved"))
            {
                var saved = CredentialManager.Load();
                if (string.Equals(saved.Username, username, StringComparison.Ordinal))
                    password = saved.Password;
            }

            if (string.IsNullOrEmpty(username) || string.IsNullOrEmpty(password))
                return new { success = false, error = "Kullanıcı adı ve şifre boş bırakılamaz." };

            var result = await _login.LoginAsync(username, password);
            if (!result.Success)
                return new { success = false, error = result.ErrorMessage ?? "Giriş başarısız." };

            if (remember) CredentialManager.Save(username, password);
            else CredentialManager.Clear();
            _ = RepairPackLogosAsync();
            StartPresence();
            _ = SetUpMessagesAsync(_login.Username, password);
            StartPackUpdateChecks();
            StartShotEventPolling();
            _ = Task.Delay(TimeSpan.FromSeconds(30)).ContinueWith(_ => SyncPlaytimeAsync());

            return new
            {
                success = true,
                error = (string?)null,
                username = _login.Username,
                isAdmin = _login.IsAdmin
            };
        }

        /// <summary>
        /// Oyun dosyası indiren kurulumlar yalnızca oyunun açılabildiği cihazda yapılır (Android'de henüz değil):
        /// telefona yüzlerce MB boşuna inmesin. Arayüz düğmeleri zaten gizler; bu ikinci kilit. Değeri aynen döner.
        /// </summary>
        private T RequireGameDevice<T>(T value)
        {
            if (!_host.CanLaunchGame)
                throw new InvalidOperationException("Paketler ve modlar şimdilik yalnızca bilgisayarda kurulabiliyor.");
            return value;
        }

        private void RequireLogin()
        {
            if (string.IsNullOrEmpty(_login.Token))
                throw new InvalidOperationException("Önce giriş yapmalısınız.");
        }

        // ════════════════════════════════════════════════════════════════
        // LAUNCHER GÜNCELLEMESİ
        // ════════════════════════════════════════════════════════════════
        private async Task<object?> CheckLauncherVersionAsync()
        {
            // Android sürümü kendini güncellemez: yeni APK sitede yayınlandıysa indirmesi önerilir
            if (!_host.CanSelfUpdate) return await CheckAndroidUpdateAsync();

            var (status, latest) = await _launcherUpdates.CheckForUpdateAsync();

            if (status == UpdateCheckStatus.CheckFailed)
            {
                Log("Launcher sürümü kontrol edilemedi (sunucuya ulaşılamadı).", "muted");
                return new { status = "failed" };
            }

            if (status == UpdateCheckStatus.UpToDate || latest == null)
            {
                Log("Launcher güncel.", "muted");
                return new { status = "upToDate" };
            }

            _latestLauncher = latest;
            string version = VuluShared.Releases.Clean(latest.Version);
            Log(L.F("Yeni launcher sürümü mevcut: v{0}", version), "warn");

            // Zip ve açılmış hali için yer gerekir; boyut bilinmiyorsa güncelleme yine de önerilir
            double? sizeMb = latest.Size > 0 ? Math.Round(latest.Size / 1024.0 / 1024.0, 1) : null;
            bool diskOk = true;
            long neededMb = 0, freeMb = 0;
            try
            {
                if (latest.Size > 0)
                {
                    var drive = new DriveInfo(Path.GetPathRoot(AppPaths.Base) ?? "C:\\");
                    long needed = latest.Size * 3 + 50L * 1024 * 1024;
                    neededMb = needed / 1024 / 1024;
                    freeMb = drive.AvailableFreeSpace / 1024 / 1024;
                    diskOk = drive.AvailableFreeSpace >= needed;
                }
            }
            catch { }

            return new { status = "available", version, notes = latest.Notes, sizeMb, diskOk, neededMb, freeMb };
        }

        private async Task<object?> CheckAndroidUpdateAsync()
        {
            AndroidUpdateFeed.Manifest? latest;
            try { latest = await AndroidUpdateFeed.CheckAsync(); }
            catch
            {
                Log("Launcher sürümü kontrol edilemedi (sunucuya ulaşılamadı).", "muted");
                return new { status = "failed" };
            }
            if (latest == null) return new { status = "upToDate" };

            _androidUpdate = latest;
            string version = VuluShared.Releases.Clean(latest.Version);
            Log(L.F("Yeni launcher sürümü mevcut: v{0}", version), "warn");
            double? sizeMb = latest.Size > 0 ? Math.Round(latest.Size / 1024.0 / 1024.0, 1) : null;
            // Arayüz Wi-Fi'de sormadan indirir, mobil veride önce sorar
            return new { status = "available", version, notes = latest.Notes, sizeMb, diskOk = true, neededMb = 0, freeMb = 0,
                external = true, metered = _host.IsMeteredConnection };
        }

        private AndroidUpdateFeed.Manifest? _androidUpdate;

        /// <summary>
        /// Android: APK'yı indirir, doğrular ve sistemin yükleyicisine verir. Kurulum izni yoksa needsPermission döner;
        /// arayüz izni istetir ve uygulamaya dönülünce yeniden dener (APK yeniden indirilmez).
        /// </summary>
        private async Task<object?> InstallAndroidUpdateAsync()
        {
            var update = _androidUpdate ?? throw new InvalidOperationException("Bekleyen launcher güncellemesi yok.");
            string version = VuluShared.Releases.Clean(update.Version);
            string apk = await AndroidUpdateFeed.DownloadAsync(update, percent => Log(L.F("Güncelleme indiriliyor: v{0} · %{1}", version, percent), "replace"));
            var result = await _host.InstallPackageAsync(apk);
            if (result == PackageInstallResult.NeedsPermission) return new { started = false, needsPermission = true };
            Log(L.F("v{0} kuruluyor; kurulum bitince launcher kapanıp yeni sürüm açılır.", version), "ok");
            return new { started = true, needsPermission = false };
        }

        /// <summary>Android yükleyicisi güncellemeyi kuramadıysa (iptal, yer yok, imza tutmuyor) bildirir.</summary>
        public void OnAppUpdateFailed(string message)
        {
            Log("Güncelleme kurulamadı: " + message, "error");
            _bridge.Emit("launcherUpdateFailed", new { message });
        }

        /// <summary>Updater'ı açar ve launcher'ı kapatır; Updater kapanmayı bekleyip kurar ve launcher'ı yeniden açar.</summary>
        private object StartLauncherUpdate()
        {
            if (_latestLauncher == null)
                throw new InvalidOperationException("Bekleyen launcher güncellemesi yok.");

            _host.StartLauncherUpdate();
            return new { started = true };
        }

        // ════════════════════════════════════════════════════════════════
        // OYUN
        // ════════════════════════════════════════════════════════════════
        /// <summary>Instance vulu Packs'ten geldiyse paketin logosu (kare zeminde; yoksa kapağı); Discord durumunda gösterilir.</summary>
        private async Task<string?> PackImageUrlAsync(string instanceId)
        {
            if (!instanceId.StartsWith(InstancePrefix, StringComparison.Ordinal)) return null;
            var instance = InstanceStore.Get(instanceId[InstancePrefix.Length..]);
            string? packId = instance?.SharedPackId;
            // CurseForge/Modrinth modpack'i: projenin simgesi (Discord yalnızca https adreslerini ve en fazla 256 karakteri gösterir)
            if (packId == null)
                return instance?.IconUrl is { Length: <= 256 } icon && Uri.TryCreate(icon, UriKind.Absolute, out var uri) && uri.Scheme == Uri.UriSchemeHttps
                    ? icon : null;
            try
            {
                var lookup = Packs.GetAsync(packId);
                if (await Task.WhenAny(lookup, Task.Delay(TimeSpan.FromSeconds(6))) != lookup) return null;
                var pack = await lookup;
                if (pack == null) return null;
                return (pack.HasLogo ? $"{ApiConfig.BaseUrl}/packs/{Uri.EscapeDataString(pack.Id)}/logo/square?v={pack.Revision}" : null)
                    ?? PackStore.CoverUrl(pack);
            }
            catch { return null; }   // paket bilgisi alınamazsa vulu logosu kalır
        }

        /// <summary>Boş/bozuk ve kopya jar'lar, yerine konmamış elle indirilecekler; oyun bunlarla genelde açılmaz.</summary>
        private async Task<object?> FileProblemsAsync(string instanceId, LaunchTarget target)
        {
            try
            {
                var meta = instanceId.StartsWith(InstancePrefix, StringComparison.Ordinal) ? InstanceStore.Get(instanceId[InstancePrefix.Length..]) : null;
                var problems = await Task.Run(() => ManualFiles.Check(Path.Combine(AppPaths.Instances, target.Folder), meta, target.Loader, target.McVersion, includeHarmless: false));
                if (problems == null) return null;
                Log(L.F("Sorunlu dosyalar: {0} bozuk, {1} kopya, {2} elle indirilecek.", problems.Broken.Count, problems.Duplicates.Count, problems.PendingManual.Count), "warn");
                return new
                {
                    broken = problems.Broken.Select(b => new { file = b.File, reason = b.Reason }),
                    duplicates = problems.Duplicates.Select(d => new { file = d.File, copyOf = d.CopyOf, reason = d.Reason }),
                    manual = ManualList(problems.PendingManual),
                };
            }
            catch (Exception) { return null; }
        }

        /// <summary>Oyunun penceresi açılınca yapılacak (simge durumu, kapanma); bir kez çalışır.</summary>
        private Action? _afterWindow;

        private void OnGameWindow()
        {
            var action = Interlocked.Exchange(ref _afterWindow, null);
            if (action == null || !_game.IsRunning) return;
            try { action(); } catch (Exception ex) { LogFile.Write("[açılış] " + ex.Message); }
        }

        private async Task<object?> PlayAsync(string instanceId, int ramGb, string mcVersion, bool ignoreMissing = false, string? join = null, bool ignoreFiles = false)
        {
            RequireLogin();
            if (!_host.CanLaunchGame)
                return new { started = false, error = "Bu cihazda oyun başlatma henüz desteklenmiyor." };

            // Durdur: açılışın her aşaması (dosya kontrolü, bağımlılıklar, oturum, skin) iptal edilebilir; indirmede GameLauncher.Stop
            if (_game.IsRunningFor(instanceId)) return new { started = false, error = "Bu paket zaten açık." };
            var cancel = new CancellationTokenSource();   // bırakılmaz: Durdur sonradan basılsa da (açılış bittikten sonra) Cancel güvenli
            _playCancel[instanceId] = cancel;
            var token = cancel.Token;
            using var stopOnCancel = token.Register(() => _game.Stop(instanceId));
            var timer = new PhaseTimer("Oyun açılışı");
            // vulu paketleri vulu oturumu ve skinleriyle açılır; diğerleri Microsoft hesabı bağlıysa gerçek oturumla
            var microsoftTask = UsesVuluSession(instanceId) ? Task.FromResult<MicrosoftSession?>(null) : MicrosoftSessionForGameAsync();
            // Skin oturumu (iki sunucu isteği) denetimlerle aynı anda hazırlanır
            var skinsTask = PrepareSkinsAsync();
            try
            {
                var (target, recommendedRamGb) = ResolveTarget(instanceId);
                timer.Mark("paket");
                if (!ignoreFiles && await FileProblemsAsync(instanceId, target).WaitAsync(token) is { } files)
                    return new { started = false, error = (string?)null, files };
                timer.Mark("dosya kontrolü");
                if (!ignoreMissing && await MissingDependenciesAsync(instanceId, target).WaitAsync(token) is { } missing)
                    return new { started = false, error = (string?)null, missing };
                timer.Mark("bağımlılıklar");

                // Sunucunun Vanilla paketinde kullanıcı Minecraft sürümünü seçebilir; modlu paketlerin sürümü sabittir
                if (!string.IsNullOrWhiteSpace(mcVersion) && mcVersion != target.McVersion &&
                    target.Loader == "vanilla" && instanceId.StartsWith(PackPrefix, StringComparison.Ordinal))
                {
                    if (!(await LoaderCatalog.MinecraftVersionsAsync()).Contains(mcVersion))
                        throw new InvalidOperationException(L.F("Bilinmeyen Minecraft sürümü: {0}", mcVersion));
                    target = target with { McVersion = mcVersion };
                }

                if (!PackCatalog.RamOptionsGb.Contains(ramGb))
                    ramGb = PackCatalog.FitRam(AppSettings.Current.DefaultRamGb > 0 ? AppSettings.Current.DefaultRamGb : recommendedRamGb);

                var microsoft = await microsoftTask.WaitAsync(token);
                timer.Mark("microsoft");
                // Sunucu yavaşsa açılış takılmasın: skin oturumu en fazla birkaç saniye beklenir
                SkinSession? skins = null;
                if (microsoft != null) _ = skinsTask.ContinueWith(t => _ = t.Exception, TaskScheduler.Default);
                else if (await Task.WhenAny(skinsTask, Task.Delay(TimeSpan.FromSeconds(6), token)) == skinsTask) skins = await skinsTask;
                else Log("Skin sunucusu yanıt vermedi; oyun varsayılan skinlerle açılıyor.", "warn");
                timer.Mark("skin");
                if (string.IsNullOrWhiteSpace(join)) join = null;
                else if (!System.Text.RegularExpressions.Regex.IsMatch(join, @"^[A-Za-z0-9](?:[A-Za-z0-9.\-]{0,118}[A-Za-z0-9])?(?::\d{1,5})?$"))
                    throw new InvalidOperationException("Sunucu adresi geçersiz.");

                token.ThrowIfCancellationRequested();
                await _game.LaunchAsync(instanceId, target, _login.Username, ramGb, skins, join, timer, microsoft, token);
                timer.Write();
                StartPlayTime(instanceId);
                if (!_game.IsRunningFor(instanceId)) StopPlayTime(instanceId);   // oyun hemen kapandıysa kapanış olayı sayaçtan önce gelmiş olabilir
                string? packId = instanceId.StartsWith(InstancePrefix, StringComparison.Ordinal) ? InstanceStore.Get(instanceId[InstancePrefix.Length..])?.SharedPackId : null;
                if (_game.IsRunningFor(instanceId)) _playing[instanceId] = (target, packId, join);
                PresencePlaying(target, packId, join);
                _discord.ShowPlaying(target.Name, target.McVersion, target.Loader, await PackImageUrlAsync(instanceId), await ServerNameAsync(join), join != null);

                // Bellek sıkışıksa launcher oyun süresince simge durumuna geçer (oyuna ~0,5 GB kalır). Bu ve ayarlardaki
                // "oyun açılınca" davranışı oyunun penceresi açılınca uygulanır; o ana kadar launcher açılışı gösterir.
                var memory = _game.LastMemory;
                if (memory != null) emitMemoryWarning(memory);
                Action? afterWindow = null;
                if (memory is { Tight: true } && AppSettings.Current.OnGameStart != "close" && _host.CanHideToTray)
                {
                    afterWindow = () =>
                    {
                        Interlocked.Exchange(ref _hidForMemory, 1);
                        Log("Bellek az olduğu için launcher oyun süresince simge durumuna geçiyor; oyun kapanınca geri gelir.", "muted");
                        _host.HideToTray();
                    };
                }
                else switch (AppSettings.Current.OnGameStart)
                {
                    // Küçültülen launcher oyun kapanınca geri gelir
                    case "minimize": afterWindow = () => { Interlocked.Exchange(ref _hidForMemory, 1); _host.Minimize(); }; break;
                    case "close": afterWindow = _host.Close; break;
                }
                if (afterWindow != null)
                {
                    Interlocked.Exchange(ref _afterWindow, afterWindow);
                    // Pencere hiç algılanamazsa (eski sürüm, tam ekran geçişi) yine de bir süre sonra uygulanır
                    _ = Task.Delay(TimeSpan.FromSeconds(90)).ContinueWith(_ => OnGameWindow());
                }

                return new { started = true, error = (string?)null };

                void emitMemoryWarning(MemoryCheck.Result m)
                {
                    if (m.Warning == null) return;
                    ShowNotification(m.Tight ? "Bellek yetmeyebilir" : "RAM düşürüldü", m.Warning, "memory");
                }
            }
            catch (OperationCanceledException)
            {
                // Kullanıcı "Durdur"a bastı: hata değil
                Log("Başlatma durduruldu.", "warn");
                return new { started = false, error = (string?)null };
            }
            catch (Exception ex)
            {
                Log(ex.Message, "error");
                return new { started = false, error = ex.Message };
            }
            finally
            {
                _playCancel.TryRemove(new KeyValuePair<string, CancellationTokenSource>(instanceId, cancel));
            }
        }

        /// <summary>
        /// Skin sistemi için oyun oturumu, API bilgisi ve authlib-injector hazırlanır. Biri olmazsa oyun eskisi gibi
        /// çevrimdışı ve varsayılan skinlerle açılır; skin sistemi oyunun açılmasını hiçbir zaman engellemez.
        /// </summary>
        private async Task<SkinSession?> PrepareSkinsAsync()
        {
            try
            {
                // Adres sunucunun cevabından değil, launcher'ın bildiği API adresinden kurulur
                // Ağ sunucuya ulaşamıyorsa (Worker yedeği) oyun da skin ve oturum isteklerini oradan yapar
                string apiRoot = VuluShared.ServerConnection.Reachable(ApiConfig.BaseUrl.TrimEnd('/') + "/yggdrasil");
                var session = await _api.PostAsync<JsonElement>("/users/me/game-session", new { });
                string accessToken = session.GetProperty("accessToken").GetString() ?? "";
                string profileId = session.GetProperty("profileId").GetString() ?? "";
                if (!System.Text.RegularExpressions.Regex.IsMatch(profileId, "^[0-9a-f]{32}$") || accessToken.Length == 0)
                    throw new InvalidDataException("Sunucu geçersiz bir oyun oturumu döndürdü.");

                using var cancel = new CancellationTokenSource(TimeSpan.FromSeconds(15));
                string metadata = await Downloader.Http.GetStringAsync(apiRoot, cancel.Token);

                string? agent = await AuthlibInjector.EnsureAsync(Log);
                if (agent == null) throw new InvalidOperationException("authlib-injector indirilemedi.");

                Log("Skinler etkin.", "muted");
                return new SkinSession(accessToken, profileId, apiRoot, metadata, agent);
            }
            catch (ApiException ex) when (ex.Status == System.Net.HttpStatusCode.Forbidden)
            {
                // Sunucu bu hesabın oynamasına izin vermiyor (ör. Microsoft hesabı bağlanmamış): oyun açılmaz
                throw new InvalidOperationException(ex.Message);
            }
            catch (Exception ex)
            {
                Log("Skin sistemi şu an kullanılamıyor; oyun varsayılan skinlerle açılıyor. (" + ex.Message + ")", "warn");
                return null;
            }
        }

        // ════════════════════════════════════════════════════════════════
        // ADMİN
        // ════════════════════════════════════════════════════════════════
        private void RequireAdmin()
        {
            RequireLogin();
            if (!_login.IsAdmin)
                throw new InvalidOperationException("Bu işlem için admin yetkisi gerekli.");
        }
    }
}
