using System.Diagnostics;
using System.Text.RegularExpressions;
using CmlLib.Core;
using CmlLib.Core.Auth;
using CmlLib.Core.FileExtractors;
using CmlLib.Core.Installer.Forge;
using CmlLib.Core.Installer.NeoForge;
using CmlLib.Core.Installers;
using CmlLib.Core.ModLoaders.FabricMC;
using CmlLib.Core.ModLoaders.QuiltMC;
using CmlLib.Core.ProcessBuilder;
using CmlLib.Core.Version;

namespace VuluLauncher
{
    /// <summary>Başlatılacak şey: sunucu paketi ya da kullanıcı instance'ı.</summary>
    /// <param name="Own">Paketin kendi oyun ayarları (Java, JVM argümanları, pencere); boşsa genel ayarlar.</param>
    internal sealed record LaunchTarget(string Name, string Folder, string McVersion, string Loader, string? LoaderVersion, InstanceSettings? Own = null);

    /// <summary>
    /// Oyunu kurar ve başlatır. Bütün instance'lar oyun dosyalarını (assets, libraries, versions)
    /// minecraft_core klasöründe paylaşır; her birinin kendi oyun klasörü (mods, saves, config) vardır.
    /// </summary>
    /// <summary>Kapanan oyun hakkında çökme yardımcısının ihtiyaç duyduğu bilgiler.</summary>
    internal sealed record GameExit(LaunchTarget Target, string InstanceDir, int ExitCode, DateTime StartedUtc, IReadOnlyList<string> Output);

    internal sealed class GameLauncher
    {
        /// <summary>
        /// Java Türkçe sistemde tr_TR yerel ayarıyla açılır; "WHITE".toLowerCase() "whıte" olur ve bazı modlar (Occultism vb.)
        /// kayıt sırasında çöker. Java bu yüzden İngilizce açılır; oyunun içindeki dil bundan etkilenmez.
        /// </summary>
        private const string EnglishLocaleArgs = "-Duser.language=en -Duser.country=US";

        /// <summary>
        /// Minecraft açılışta sistem raporu için çalışan süreçleri OSHI ile sorgular. İngilizce olmayan Windows'ta (Türkçe
        /// dahil) performans sayaçlarının İngilizce adları çoğu zaman bulunamaz; OSHI yedek yollara düşüp her açılışta
        /// ~8-12 saniye bekler. Kayıt defteri ve süreç sayaçları kapatılınca bu bekleme olmaz; yalnızca çökme raporundaki
        /// "süreç yükü/bellek" satırları boş kalır.
        /// </summary>
        private const string SkipPerfCounterArgs = "-Doshi.os.windows.hkeyperfdata=false -Doshi.os.windows.perfproc.disabled=true";

        /// <summary>Sürümlerin istediği Java (sürüm adı → ana sürüm); her açılışta sürüm bilgisini yeniden okumamak için.</summary>
        private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, int> RequiredJava = new();

        private static readonly Regex UsernameRegex = new(@"^[a-zA-Z0-9_]{1,16}$", RegexOptions.Compiled);

        private readonly Action<string, string> _log;
        private readonly JavaManager _java;
        private readonly IGameRunner? _runner;
        private int _running;

        /// <param name="runner">Oyunu platformun motoru açıyorsa (Android) o; null ise oyun java.exe süreci olarak açılır.</param>
        public GameLauncher(Action<string, string> log, JavaManager java, IGameRunner? runner = null)
        {
            _log = log;
            _java = java;
            _runner = runner;
        }

        public bool IsRunning => _running == 1;

        // Durdur (launcher'daki "Durdur" düğmesi): hazırlık sürüyorsa iş iptal edilir, oyun süreci başladıysa kapatılır
        private DownloadJob? _launchJob;
        private System.Diagnostics.Process? _process;

        public void Stop()
        {
            _launchJob?.Cancel();
            try { if (_process is { HasExited: false } p) p.Kill(entireProcessTree: true); }
            catch (Exception ex) { LogFile.Write("[oyun] durdurulamadı: " + ex.Message); }
        }
        /// <summary>Son açılıştaki bellek denetimi (uyarı ve bellek sıkışık mı).</summary>
        public MemoryCheck.Result? LastMemory { get; private set; }
        private volatile bool _downloadingGameFiles;   // CmlLib bayt bildirdiyse dosya inmekte demektir

        /// <summary>Oyun kapandığında çağrılır.</summary>
        public event Action? Exited;

        /// <summary>Son kapanan oyunun bilgileri (çıkış kodu, oyun çıktısının son satırları).</summary>
        public GameExit? LastExit { get; private set; }

        private const int OutputKeep = 600;
        private readonly Queue<string> _output = new();

        public static string CorePath => AppPaths.GameCore;

        public static MinecraftPath CreatePath(string gameDirectory) => new(gameDirectory)
        {
            Assets = Path.Combine(CorePath, "assets"),
            Library = Path.Combine(CorePath, "libraries"),
            Versions = Path.Combine(CorePath, "versions"),
            Runtime = Path.Combine(CorePath, "runtime")
        };

        /// <summary>
        /// Java'yı launcher kendisi yönettiği için Mojang'ın Java indiricisi devre dışı bırakılır.
        /// CmlLib varsayılan olarak her açılışta binlerce dosyanın hash'ini hesaplar; oyun açılırken yalnızca dosyanın
        /// var olup olmadığı ve boyutu denetlenir, hash'ler "Dosyaları doğrula"da (verifyHashes) denetlenir.
        /// </summary>
        public static MinecraftLauncher CreateLauncher(MinecraftPath path, bool verifyHashes = false)
        {
            var parameters = MinecraftLauncherParameters.CreateDefault(path, Downloader.Http);
            var javaExtractor = parameters.FileExtractors?.OfType<JavaFileExtractor>().FirstOrDefault();
            if (javaExtractor != null) parameters.FileExtractors!.Remove(javaExtractor);
            if (parameters.GameInstaller is CmlLib.Core.Installers.GameInstallerBase installer)
            {
                installer.CheckFileSize = true;
                installer.CheckFileChecksum = verifyHashes;
            }
            return new MinecraftLauncher(parameters);
        }

        /// <summary>
        /// Yarım kalmış kütüphaneleri siler ki yeniden insin. Fabric/Quilt gibi mod yükleyicilerin sürüm dosyası
        /// kütüphanelerin boyutunu ve hash'ini vermez; indirme yarıda kesilirse (iptal, kapanma, bağlantı kopması)
        /// dosya "var" sayılır ve oyun "KnotClient bulunamadı" gibi hatalarla açılmaz. Her jar'ın sonundaki zip dizini
        /// okunur (dosyanın yalnızca son birkaç KB'ı); bozuk olan silinir, kurulum onu yeniden indirir.
        /// </summary>
        private async Task RemoveBrokenLibrariesAsync(MinecraftLauncher launcher, string versionName)
        {
            try
            {
                var version = await launcher.GetVersionAsync(versionName);
                string root = launcher.MinecraftPath.Library;
                foreach (var library in version.ConcatInheritedCollection(v => v.Libraries))
                {
                    string? relative;
                    try { relative = library.GetLibraryPath(); } catch { continue; }
                    if (string.IsNullOrEmpty(relative) || !relative.EndsWith(".jar", StringComparison.OrdinalIgnoreCase)) continue;
                    string path = Path.Combine(root, relative);
                    if (!File.Exists(path) || IsCompleteZip(path)) continue;
                    try
                    {
                        File.Delete(path);
                        _log(L.F("Yarım kalmış dosya yeniden indirilecek: {0}", Path.GetFileName(path)), "warn");
                    }
                    catch { /* kullanımdaysa kurulum yine de denenir */ }
                }
            }
            catch { /* denetim yapılamazsa kurulum her zamanki gibi sürer */ }
        }

        /// <summary>Zip'in sonundaki "merkezi dizin sonu" kaydı yerinde mi (yarım inen dosyada olmaz).</summary>
        internal static bool IsCompleteZip(string path)
        {
            try
            {
                using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                long length = file.Length;
                if (length < 22) return false;
                int tail = (int)Math.Min(length, 22 + 65535);   // kayıt + en uzun yorum
                var buffer = new byte[tail];
                file.Seek(-tail, SeekOrigin.End);
                file.ReadExactly(buffer);
                for (int i = tail - 22; i >= 0; i--)
                    if (buffer[i] == 0x50 && buffer[i + 1] == 0x4b && buffer[i + 2] == 0x05 && buffer[i + 3] == 0x06) return true;
                return false;
            }
            catch { return true; }   // okunamıyorsa (kilitli) dokunulmaz
        }

        /// <summary>Sürümün istediği Java ana sürümü; eski sürümler belirtmez, onlar Java 8 ister.</summary>
        public static async Task<int> GetRequiredJavaAsync(MinecraftLauncher launcher, string versionName)
        {
            if (RequiredJava.TryGetValue(versionName, out int known)) return known;
            var version = await launcher.GetVersionAsync(versionName);
            string? major = version.GetInheritedProperty(v => v.JavaVersion)?.MajorVersion;
            int result = int.TryParse(major, out int parsed) && parsed > 0 ? parsed : 8;
            RequiredJava[versionName] = result;
            return result;
        }

        /// <summary>Oyunun açılış durumu (süreç başladı, pencere henüz açılmadı).</summary>
        public event Action<BootStatus>? BootProgress;
        /// <summary>Oyunun penceresi açıldı (ms: süreç başlangıcından beri).</summary>
        public event Action<long>? Ready;

        /// <summary>
        /// Gerekli Java'yı, oyun dosyalarını ve mod yükleyiciyi kurup oyunu başlatır.
        /// Başlatılamazsa nedenini açıklayan bir hata fırlatır.
        /// </summary>
        /// <param name="skins">Verilirse oyun vulu skin sistemiyle (authlib-injector) açılır; null ise eskisi gibi çevrimdışı.</param>
        /// <summary>serverAddress bununla başlarsa sunucu değil, instance'taki tek oyunculu dünyanın klasör adıdır.</summary>
        public const string WorldPrefix = "world:";

        /// <summary>Oyunun doğrudan bir dünyada açılması (--quickPlaySingleplayer) Minecraft 1.20 ile geldi; snapshot adları da kabul edilir.</summary>
        public static bool SupportsQuickPlay(string mcVersion)
        {
            var parts = mcVersion.Split('.');
            if (parts.Length >= 2 && parts[0] == "1" && int.TryParse(parts[1], out int minor)) return minor >= 20;
            return System.Text.RegularExpressions.Regex.IsMatch(mcVersion, @"^\d{2}w\d{2}[a-z]$") && int.Parse(mcVersion[..2]) >= 23;
        }

        /// <param name="serverAddress">Verilirse oyun açılınca doğrudan bu sunucuya bağlanır (host ya da host:port); "world:&lt;klasör&gt;" ise o dünyaya.</param>
        /// <param name="microsoft">Verilirse oyun gerçek Microsoft oturumuyla açılır (resmi skin, online-mode sunucular); skins yok sayılır.</param>
        public async Task LaunchAsync(LaunchTarget target, string username, int ramGb, SkinSession? skins = null, string? serverAddress = null,
            PhaseTimer? timer = null, MicrosoftSession? microsoft = null)
        {
            if (microsoft != null) { skins = null; username = microsoft.Name; }
            if (!UsernameRegex.IsMatch(username))
                throw new InvalidOperationException(
                    "Kullanıcı adınız uygun değil; sadece ingilizce harf, sayı ve alt çizgi kullanılabilir.");

            if (Interlocked.Exchange(ref _running, 1) == 1)
                throw new InvalidOperationException("Oyun zaten çalışıyor.");

            // Her şey kuruluysa iş hızla biter ve panelde görünmez; ilk açılışta indirilenler panelde izlenir
            using var job = new DownloadJob(L.F("{0} hazırlanıyor", target.Name)) { Phase = "Hazırlanıyor" };
            _launchJob = job;
            _process = null;
            try
            {
                var settings = EffectiveGameSettings.Of(AppSettings.Current, target.Own);
                _log(L.F("{0} hazırlanıyor...", target.Name), "accent");

                string instanceDir = Path.Combine(AppPaths.Instances, target.Folder);
                Directory.CreateDirectory(instanceDir);

                var launcher = CreateLauncher(CreatePath(instanceDir));

                if (_runner != null)
                {
                    await LaunchWithRunnerAsync(launcher, target, instanceDir, username, ramGb, skins, job);
                    return;
                }

                job.Phase = "Java hazırlanıyor";
                int javaMajor = await GetRequiredJavaAsync(launcher, target.McVersion);
                timer?.Mark("sürüm bilgisi");
                string javaPath = await _java.EnsureAsync(javaMajor, ownPath: target.Own?.JavaPath);
                timer?.Mark("java");

                job.Phase = target.Loader == "vanilla" ? "Minecraft hazırlanıyor" : "Mod yükleyici hazırlanıyor";
                string versionName = await EnsureLoaderAsync(launcher, target, javaPath);
                timer?.Mark("mod yükleyici");
                await RemoveBrokenLibrariesAsync(launcher, versionName);
                timer?.Mark("kütüphane denetimi");
                // Bir dosya inmeye başlarsa ByteProgress bunu "indiriliyor" yapar
                job.Phase = "Oyun dosyaları kontrol ediliyor";

                // Seçilen RAM bilgisayara sığmazsa oyun "bellek yok" diye çökmesin: sığan en yüksek değerle açılır
                int modCount = Directory.Exists(Path.Combine(instanceDir, "mods")) ? Directory.EnumerateFiles(Path.Combine(instanceDir, "mods"), "*.jar").Count() : 0;
                var memory = MemoryCheck.Fit(ramGb, target.Loader != "vanilla", modCount);
                if (memory.Warning != null) _log(memory.Warning, "warn");
                LastMemory = memory;
                ramGb = memory.RamGb;

                var option = new MLaunchOption
                {
                    MaximumRamMb = ramGb * 1024,
                    // Skin sisteminde kimlik çevrimdışı kimliğin aynısıdır; token LAN/sunucu doğrulaması için kullanılır
                    Session = microsoft != null
                        ? new MSession(microsoft.Name, microsoft.AccessToken, microsoft.Uuid) { UserType = "msa" }
                        : skins == null
                        ? MSession.CreateOfflineSession(username)
                        : new MSession(username, skins.AccessToken, skins.ProfileId) { UserType = "mojang" },
                    JavaPath = javaPath,
                    FullScreen = settings.Fullscreen
                };
                // "world:<klasör>": oyun doğrudan o tek oyunculu dünyada açılır (Quick Play, Minecraft 1.20+)
                string? world = null;
                if (serverAddress?.StartsWith(WorldPrefix, StringComparison.Ordinal) == true)
                {
                    world = serverAddress[WorldPrefix.Length..];
                    serverAddress = null;
                    if (!SupportsQuickPlay(target.McVersion) || world.Length == 0 || world.IndexOfAny(['"', '\\', '/']) >= 0) world = null;
                }
                if (!string.IsNullOrEmpty(serverAddress))
                {
                    var (host, port) = ServerPing.Split(serverAddress);
                    option.ServerIp = host;
                    option.ServerPort = port;
                }
                if (settings.GameWidth > 0 && settings.GameHeight > 0)
                {
                    option.ScreenWidth = settings.GameWidth;
                    option.ScreenHeight = settings.GameHeight;
                }
                // Kullanıcının kendi argümanları sonra eklendiği için isterse yerel ayarı değiştirebilir
                var jvmArgs = MLaunchOption.DefaultExtraJvmArguments
                    .Append(MArgument.FromCommandLine(EnglishLocaleArgs))
                    .Append(MArgument.FromCommandLine(SkipPerfCounterArgs));
                if (!string.IsNullOrWhiteSpace(settings.JvmArgs))
                    jvmArgs = jvmArgs.Append(MArgument.FromCommandLine(settings.JvmArgs));
                option.ExtraJvmArguments = jvmArgs;

                // CmlLib'in indirmesi duraklatılamaz, yalnızca iptal edilebilir
                job.Pausable = false;
                timer?.Mark("bellek");
                var process = await launcher.InstallAndBuildProcessAsync(
                    versionName, option, FileProgress(), ByteProgress(), job.Token);
                timer?.Mark("oyun dosyaları");

                if (skins != null) AddSkinAgent(process.StartInfo, skins);
                if (world != null)
                {
                    if (process.StartInfo.ArgumentList.Count > 0) { process.StartInfo.ArgumentList.Add("--quickPlaySingleplayer"); process.StartInfo.ArgumentList.Add(world); }
                    else process.StartInfo.Arguments += $" --quickPlaySingleplayer \"{world}\"";
                }

                // Launcher oyun açılınca kapanacaksa çıktı yönlendirilmez; okuyan kalmayacağı için
                bool closeAfterStart = AppSettings.Current.OnGameStart == "close";
                process.StartInfo.UseShellExecute = false;
                process.StartInfo.CreateNoWindow = true;
                process.StartInfo.RedirectStandardOutput = !closeAfterStart;
                process.StartInfo.RedirectStandardError = !closeAfterStart;
                if (OperatingSystem.IsLinux()) ApplyLinuxGraphicsWorkarounds(process.StartInfo);

                lock (_output) _output.Clear();
                void Keep(string line)
                {
                    lock (_output)
                    {
                        _output.Enqueue(line);
                        while (_output.Count > OutputKeep) _output.Dequeue();
                    }
                }
                var boot = new GameBoot(process, target.Folder);
                // Oyunun XML günlük olayları düz satırlara çevrilir (konsol, çökme yardımcısı ve açılış aşamaları için)
                void Line(string text, bool error)
                {
                    Keep(text);
                    boot.OnOutput(text);
                    _log(text, error ? "gameError" : "game");
                }
                var outReader = new Log4jXml(Line);
                var errReader = new Log4jXml((text, _) => Line(text, true));
                process.OutputDataReceived += (_, ev) => { if (ev.Data != null) lock (outReader) outReader.Feed(ev.Data); };
                process.ErrorDataReceived += (_, ev) => { if (ev.Data != null) lock (errReader) errReader.Feed(ev.Data); };

                var startedUtc = DateTime.UtcNow;
                process.EnableRaisingEvents = true;
                process.Exited += (_, _) =>
                {
                    int code;
                    try { code = process.ExitCode; } catch { code = 0; }
                    lock (_output) LastExit = new GameExit(target, instanceDir, code, startedUtc, _output.ToList());
                    Interlocked.Exchange(ref _running, 0);
                    _log("Oyun kapatıldı. İyi günler!", "warn");
                    Exited?.Invoke();
                };

                _process = process;
                process.Start();
                _launchJob = null;
                if (!closeAfterStart)
                {
                    process.BeginOutputReadLine();
                    process.BeginErrorReadLine();
                }
                timer?.Mark("süreç");

                _log("Minecraft başlatıldı; açılıyor…", "accent");
                job.Complete("Oyun başlatıldı");

                // Pencere açılana kadar açılış durumu bildirilir; açılınca "oyunda"
                _ = Task.Run(async () =>
                {
                    BootProgress?.Invoke(boot.Status);
                    if (await boot.WaitForWindowAsync(status => BootProgress?.Invoke(status)))
                    {
                        long ms = boot.Status.ElapsedMs;
                        _log(L.F("Oyun açıldı ({0:0.#} sn). İyi oyunlar!", ms / 1000.0), "ok");
                        LogFile.Write($"[açılış] Oyun penceresi {ms} ms'de açıldı ({target.Name})");
                        Ready?.Invoke(ms);
                    }
                });
            }
            catch (Exception ex)
            {
                _launchJob = null;
                bool stopped = job.Token.IsCancellationRequested;
                job.Fail(stopped ? "Durduruldu" : ex.Message);
                Interlocked.Exchange(ref _running, 0);
                if (stopped) throw new OperationCanceledException("Başlatma durduruldu.");
                throw;
            }
        }

        /// <summary>
        /// Oyunu açmadan oyun dosyalarını denetler: Java, mod yükleyici, Minecraft'ın kendisi, kütüphaneler ve
        /// kaynaklar. Eksik ya da hash'i tutmayan dosya yeniden indirilir ("Dosyaları doğrula").
        /// </summary>
        public async Task VerifyGameAsync(LaunchTarget target)
        {
            if (IsRunning) throw new InvalidOperationException("Oyun açıkken dosyalar doğrulanamaz.");
            string instanceDir = Path.Combine(AppPaths.Instances, target.Folder);
            Directory.CreateDirectory(instanceDir);
            var launcher = CreateLauncher(CreatePath(instanceDir), verifyHashes: true);

            // Android'de Java'yı oyun motoru seçer; Forge ve NeoForge orada henüz kurulamıyor
            string javaPath = "";
            if (_runner == null) javaPath = await _java.EnsureAsync(await GetRequiredJavaAsync(launcher, target.McVersion), ownPath: target.Own?.JavaPath);
            else if (target.Loader is "forge" or "neoforge")
                throw new InvalidOperationException("Forge ve NeoForge paketlerinin oyun dosyaları telefonda denetlenemiyor.");

            string versionName = await EnsureLoaderAsync(launcher, target, javaPath);
            await RemoveBrokenLibrariesAsync(launcher, versionName);
            await launcher.InstallAsync(versionName, FileProgress(), ByteProgress(), DownloadJob.Current?.Token ?? CancellationToken.None);
        }

        /// <summary>
        /// authlib-injector'ı Java ajanı olarak ekler: oyun skinleri ve oturum doğrulamayı vulu-api'den alır.
        /// JVM seçenekleri ana sınıftan önce gelmeli; komutun en başına eklenir (yolda boşluk olabileceği için tırnaklı).
        /// </summary>
        /// <summary>
        /// Android: oyun dosyaları ve mod yükleyici burada (CmlLib) kurulur, oyunu platformun motoru (Amethyst) açar.
        /// Java'yı da motor kendisi seçer ve gerekirse indirir. Forge ve NeoForge kurulumu Java çalıştırdığı için henüz yok.
        /// Oyun ayrı bir süreçte çalışır; kapanışı buradan izlenmez.
        /// </summary>
        private async Task LaunchWithRunnerAsync(MinecraftLauncher launcher, LaunchTarget target, string instanceDir,
            string username, int ramGb, SkinSession? skins, DownloadJob job)
        {
            if (target.Loader is "forge" or "neoforge")
                throw new InvalidOperationException("Forge ve NeoForge paketleri telefonda henüz açılamıyor; Vanilla, Fabric ve Quilt açılabilir.");
            try
            {
                string versionName = await EnsureLoaderAsync(launcher, target, javaPath: "");
                await RemoveBrokenLibrariesAsync(launcher, versionName);
                job.Phase = "Oyun dosyaları indiriliyor";
                await launcher.InstallAsync(versionName, FileProgress(), ByteProgress(), DownloadJob.Current?.Token ?? CancellationToken.None);

                var javaArgs = new List<string> { EnglishLocaleArgs };
                if (skins != null)
                {
                    javaArgs.Add($"-javaagent:{skins.AgentJar}={skins.ApiRoot}");
                    javaArgs.Add("-Dauthlibinjector.yggdrasil.prefetched=" +
                        Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes(skins.Metadata)));
                }
                if (!string.IsNullOrWhiteSpace(AppSettings.Current.JvmArgs)) javaArgs.Add(AppSettings.Current.JvmArgs.Trim());

                // Skin sisteminde kimlik çevrimdışı kimliğin aynısıdır (MSession.CreateOfflineSession ile aynı UUID)
                var session = skins == null ? MSession.CreateOfflineSession(username) : new MSession(username, skins.AccessToken, skins.ProfileId);
                string uuid = Guid.TryParse(session.UUID, out var parsed) ? parsed.ToString("D") : session.UUID ?? "";

                job.Phase = "Oyun açılıyor";
                _log("Oyun açılıyor; ilk açılışta Java indirilebilir, biraz sürebilir.", "accent");
                await _runner!.LaunchAsync(new GameRun(instanceDir, versionName, string.Join(' ', javaArgs), ramGb * 1024,
                    username, session.AccessToken ?? "0", uuid));
                _log("Oyun başlatıldı! İyi oyunlar.", "ok");
                job.Complete("Oyun başlatıldı");
            }
            finally
            {
                // Oyun ayrı süreçte; launcher yeniden "oynanabilir" duruma döner
                Interlocked.Exchange(ref _running, 0);
            }
        }

        /// <summary>
        /// NVIDIA'nın Linux sürücüsünde "threaded optimizations" açıkken Wayland'de ilk OpenGL bağlamından sonra
        /// ikinci pencere açılamıyor (eglChooseConfig → EGL_BAD_DISPLAY). Minecraft 26.3 önce gizli bir test
        /// penceresi, sonra asıl pencereyi açtığı için oyun açılırken çöküyordu. Sodium bunu oyun içinden kapatmaya
        /// çalışıyor ama sürücü yüklendikten sonra geç kalıyor; değişken süreç başlamadan verilmeli. Diğer
        /// sürücüler bu değişkeni yok sayar. Kullanıcı kendisi bir değer verdiyse dokunulmaz.
        /// </summary>
        internal static void ApplyLinuxGraphicsWorkarounds(ProcessStartInfo info) =>
            ApplyLinuxGraphicsWorkarounds(info, ReadStartupEnvironment("/proc/self/environ"));

        /// <summary>
        /// Gömülü tarayıcı (WebKitGTK) launcher'ın kendi ortamında WAYLAND_DISPLAY'i sahte bir yola, GDK_BACKEND'i x11'e
        /// çeviriyor. Oyun bunları devralınca SDL Wayland'e bağlanamıyor, XWayland'de OpenGL açılamıyor ve oyun çöküyor.
        /// Bu yüzden oyuna, launcher açıldığı andaki değerler (/proc/self/environ) verilir.
        /// </summary>
        internal static readonly string[] DisplayVariables = { "WAYLAND_DISPLAY", "GDK_BACKEND" };

        internal static void ApplyLinuxGraphicsWorkarounds(ProcessStartInfo info, IReadOnlyDictionary<string, string>? startup)
        {
            if (Environment.GetEnvironmentVariable("__GL_THREADED_OPTIMIZATIONS") == null
                && !info.Environment.ContainsKey("__GL_THREADED_OPTIMIZATIONS"))
                info.Environment["__GL_THREADED_OPTIMIZATIONS"] = "0";
            if (startup == null) return;
            foreach (string name in DisplayVariables)
            {
                if (startup.TryGetValue(name, out var original)) info.Environment[name] = original;
                else info.Environment.Remove(name);
            }
        }

        /// <summary>Sürecin başlarken aldığı ortam (sonradan yapılan değişiklikler burada görünmez).</summary>
        internal static Dictionary<string, string>? ReadStartupEnvironment(string path)
        {
            try
            {
                var env = new Dictionary<string, string>(StringComparer.Ordinal);
                foreach (string entry in File.ReadAllText(path).Split('\0', StringSplitOptions.RemoveEmptyEntries))
                {
                    int eq = entry.IndexOf('=');
                    if (eq > 0) env[entry[..eq]] = entry[(eq + 1)..];
                }
                return env;
            }
            catch
            {
                return null;
            }
        }

        private static void AddSkinAgent(ProcessStartInfo info, SkinSession skins)
        {
            string agent = $"-javaagent:{skins.AgentJar}={skins.ApiRoot}";
            string prefetched = "-Dauthlibinjector.yggdrasil.prefetched=" +
                Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes(skins.Metadata));

            if (info.ArgumentList.Count > 0)
            {
                info.ArgumentList.Insert(0, prefetched);
                info.ArgumentList.Insert(0, agent);
            }
            else
            {
                info.Arguments = $"\"{agent}\" {prefetched} {info.Arguments}";
            }
        }

        /// <summary>
        /// Mod yükleyiciyi (gerekiyorsa) kurar ve başlatılacak sürüm adını döner.
        /// Zaten kuruluysa yeniden kurmaz.
        /// </summary>
        public async Task<string> EnsureLoaderAsync(MinecraftLauncher launcher, LaunchTarget target, string javaPath)
        {
            string mc = target.McVersion;
            string loaderVersion = target.LoaderVersion ?? "";

            switch (target.Loader)
            {
                case "vanilla":
                    return mc;

                case "fabric":
                {
                    string name = FabricInstaller.GetVersionName(mc, loaderVersion);
                    if (File.Exists(launcher.MinecraftPath.GetVersionJsonPath(name))) return name;

                    _log($"Fabric {loaderVersion} kuruluyor...", "accent");
                    return await new FabricInstaller(Downloader.Http).Install(mc, loaderVersion, launcher.MinecraftPath);
                }

                case "quilt":
                {
                    string name = QuiltInstaller.GetVersionName(mc, loaderVersion);
                    if (File.Exists(launcher.MinecraftPath.GetVersionJsonPath(name))) return name;

                    _log($"Quilt {loaderVersion} kuruluyor...", "accent");
                    return await new QuiltInstaller(Downloader.Http).Install(mc, loaderVersion, launcher.MinecraftPath);
                }

                case "forge":
                {
                    // Aynı adla kurulmuş eski NeoForge profili Forge sanılmasın
                    bool reuse = !LegacyNeoForge.ProfileIsNeoForge(launcher, mc, loaderVersion);
                    if (reuse && InstalledBefore(launcher, $"{mc}-forge-{loaderVersion}") is { } installed) return installed;
                    _log(L.F("Forge {0} kontrol ediliyor...", loaderVersion), "accent");
                    return MarkInstalled(launcher,
                        await new ForgeInstaller(launcher, Downloader.Http).Install(mc, loaderVersion, InstallOptions(javaPath, reuse)));
                }

                case "neoforge" when LegacyNeoForge.IsLegacy(mc):
                {
                    bool reuse = LegacyNeoForge.ProfileIsNeoForge(launcher, mc, loaderVersion);
                    if (reuse && InstalledBefore(launcher, $"{mc}-forge-{loaderVersion}") is { } installed) return installed;
                    _log(L.F("NeoForge {0} kontrol ediliyor...", loaderVersion), "accent");
                    return MarkInstalled(launcher, await new ForgeInstaller(launcher, Downloader.Http)
                        .Install(LegacyNeoForge.CreateVersion(mc, loaderVersion), InstallOptions(javaPath, reuse)));
                }

                case "neoforge":
                {
                    if (InstalledBefore(launcher, $"neoforge-{loaderVersion}") is { } installed) return installed;
                    _log(L.F("NeoForge {0} kontrol ediliyor...", loaderVersion), "accent");
                    return MarkInstalled(launcher,
                        await new NeoForgeInstaller(launcher, Downloader.Http).Install(mc, loaderVersion, InstallOptions(javaPath)));
                }

                default:
                    throw new InvalidOperationException(L.F("Bilinmeyen mod yükleyici: {0}", target.Loader));
            }
        }

        /// <summary>
        /// Forge/NeoForge kurucusu, kurulu olsa bile her seferinde sürüm listesini internetten alır (açılışa 0,5-2 sn ekler,
        /// internet yoksa oyun hiç açılmaz). Launcher'ın kurulumunu bitirdiği sürüm bir işaret dosyasıyla hatırlanır;
        /// işaret ve sürüm dosyası yerindeyse kurucu hiç çalıştırılmaz. Eksik kütüphaneleri sonraki adım yine tamamlar.
        /// </summary>
        private static string? InstalledBefore(MinecraftLauncher launcher, string versionName)
        {
            string json = launcher.MinecraftPath.GetVersionJsonPath(versionName);
            return File.Exists(json) && File.Exists(Path.Combine(Path.GetDirectoryName(json)!, InstalledMarker)) ? versionName : null;
        }

        private const string InstalledMarker = ".vulu-installed";

        private static string MarkInstalled(MinecraftLauncher launcher, string versionName)
        {
            try
            {
                string json = launcher.MinecraftPath.GetVersionJsonPath(versionName);
                if (File.Exists(json)) File.WriteAllText(Path.Combine(Path.GetDirectoryName(json)!, InstalledMarker), DateTime.UtcNow.ToString("O"));
            }
            catch { /* işaret yazılamazsa bir dahaki açılışta kurucu yine denetler */ }
            return versionName;
        }

        private ForgeInstallOptions InstallOptions(string javaPath, bool skipIfInstalled = true) => new()
        {
            // Forge/NeoForge kurulumu "processor" programlarını Java ile pencere gizlemeden çalıştırır;
            // java.exe her seferinde boş bir konsol penceresi açardı. javaw.exe aynı Java'dır ama pencere açmaz.
            JavaPath = WindowlessJava(javaPath),
            SkipIfAlreadyInstalled = skipIfInstalled,
            FileProgress = FileProgress(),
            InstallerOutput = new ThrottledProgress<string>(line => _log(line, "replace"), 100)
        };

        /// <summary>java.exe'nin yanında javaw.exe varsa onu döner (konsol penceresi açmayan sürüm); yoksa verileni.</summary>
        private static string WindowlessJava(string javaPath)
        {
            if (!string.Equals(Path.GetFileName(javaPath), "java.exe", StringComparison.OrdinalIgnoreCase)) return javaPath;
            string javaw = Path.Combine(Path.GetDirectoryName(javaPath)!, "javaw.exe");
            return File.Exists(javaw) ? javaw : javaPath;
        }

        private IProgress<InstallerProgressChangedEventArgs> FileProgress()
        {
            // İlerleme başka thread'den gelir; iş, akıştan şimdi alınır
            var job = DownloadJob.Current;
            // Bir dosya gerçekten indiriliyorsa "indiriliyor", yalnızca denetleniyorsa "kontrol ediliyor" yazar
            var log = new ThrottledProgress<InstallerProgressChangedEventArgs>(e =>
                _log($"{(_downloadingGameFiles ? "Oyun dosyaları indiriliyor" : "Dosyalar kontrol ediliyor")}... {e.ProgressedTasks}/{e.TotalTasks}  {e.Name}", "replace"), 100);
            return new ThrottledProgress<InstallerProgressChangedEventArgs>(e =>
            {
                job?.Aggregate(e.ProgressedTasks, e.TotalTasks, e.Name);
                log.Report(e);
            }, 0);
        }

        private IProgress<ByteProgress>? ByteProgress()
        {
            var job = DownloadJob.Current;
            _downloadingGameFiles = false;
            return new ThrottledProgress<ByteProgress>(p =>
            {
                if (p.TotalBytes > 0 && !_downloadingGameFiles)
                {
                    _downloadingGameFiles = true;
                    if (job != null) job.Phase = "Oyun dosyaları indiriliyor";
                }
                job?.AggregateBytes(p.ProgressedBytes, p.TotalBytes);
            }, 0);
        }
    }

    /// <summary>Instance oluşturma ekranı için Minecraft ve mod yükleyici sürümlerini listeler.</summary>
    internal static class LoaderCatalog
    {
        private static List<string>? _minecraftVersions;

        /// <summary>Beta/alfa sürümleri ("-beta" gibi ek taşıyanlar) listenin sonuna alır; sıra aksi halde korunur.</summary>
        private static List<string> StableFirst(IEnumerable<string> versions) =>
            versions.Distinct().OrderBy(v => v.Contains('-') ? 1 : 0).ToList();

        private static MinecraftLauncher CoreLauncher() =>
            GameLauncher.CreateLauncher(GameLauncher.CreatePath(GameLauncher.CorePath));

        /// <summary>Yayınlanmış (release) Minecraft sürümleri, yeniden eskiye.</summary>
        public static async Task<List<string>> MinecraftVersionsAsync()
        {
            if (_minecraftVersions != null) return _minecraftVersions;

            var versions = await CoreLauncher().GetAllVersionsAsync();
            _minecraftVersions = versions
                .Where(v => v.Type == "release")
                .OrderByDescending(v => v.ReleaseTime)
                .Select(v => v.Name)
                .ToList();
            return _minecraftVersions;
        }

        /// <summary>Verilen Minecraft sürümü için mod yükleyici sürümleri; ilk sıradaki önerilendir.</summary>
        public static async Task<List<string>> LoaderVersionsAsync(string loader, string mcVersion)
        {
            switch (loader)
            {
                case "vanilla":
                    return new List<string>();

                case "fabric":
                {
                    var loaders = await new FabricInstaller(Downloader.Http).GetLoaders(mcVersion);
                    return loaders.OrderByDescending(l => l.Stable).Select(l => l.Version!).Where(v => v != null).Distinct().ToList();
                }

                case "quilt":
                {
                    var loaders = await new QuiltInstaller(Downloader.Http).GetLoaders(mcVersion);
                    return StableFirst(loaders.Select(l => l.Version!).Where(v => v != null));
                }

                case "forge":
                {
                    var versions = (await new ForgeInstaller(CoreLauncher(), Downloader.Http).GetForgeVersions(mcVersion)).ToList();
                    return versions
                        .OrderByDescending(v => v.IsRecommendedVersion)
                        .ThenByDescending(v => v.IsLatestVersion)
                        .Select(v => v.ForgeVersionName!)
                        .Where(v => v != null)
                        .Distinct()
                        .ToList();
                }

                case "neoforge" when LegacyNeoForge.IsLegacy(mcVersion):
                    return await LegacyNeoForge.VersionsAsync(mcVersion);

                case "neoforge":
                {
                    var versions = await new NeoForgeInstaller(CoreLauncher(), Downloader.Http).GetNeoForgeVersions(mcVersion);
                    return StableFirst(versions.Select(v => v.NeoForgeVersionName));
                }

                default:
                    throw new InvalidOperationException(L.F("Bilinmeyen mod yükleyici: {0}", loader));
            }
        }
    }

    /// <summary>
    /// NeoForge'un 1.20.1 sürümleri, sonrakilerden farklı olarak Forge'un bir kolu olarak "net/neoforged/forge"
    /// altında ("1.20.1-47.1.106" gibi) yayınlandı. NeoForge kütüphanesi bunları bulamadığı için listeyi
    /// buradan alır, kurulumu da Forge kurucusuyla (kurucu dosyası NeoForge'un Maven'ından) yaparız.
    /// Kurulan profil Forge ile aynı adı taşır ("1.20.1-forge-47.1.106"); hangisine ait olduğu içinden okunur.
    /// </summary>
    internal static class LegacyNeoForge
    {
        private const string Maven = "https://maven.neoforged.net/releases/net/neoforged/forge";
        private static readonly Dictionary<string, List<string>> Cache = new();

        public static bool IsLegacy(string mcVersion) => mcVersion == "1.20.1";

        public static async Task<List<string>> VersionsAsync(string mcVersion)
        {
            lock (Cache) { if (Cache.TryGetValue(mcVersion, out var cached)) return cached; }

            string xml = await Downloader.Http.GetStringAsync($"{Maven}/maven-metadata.xml");
            string prefix = mcVersion + "-";
            var versions = Regex.Matches(xml, @"<version>([^<]+)</version>")
                .Select(m => m.Groups[1].Value)
                .Where(v => v.StartsWith(prefix, StringComparison.Ordinal))
                .Select(v => v[prefix.Length..])
                .Where(v => Version.TryParse(v, out _))
                .OrderByDescending(v => Version.Parse(v))
                .ToList();

            lock (Cache) Cache[mcVersion] = versions;
            return versions;
        }

        public static CmlLib.Core.Installer.Forge.Versions.ForgeVersion CreateVersion(string mcVersion, string loaderVersion)
        {
            if (!Version.TryParse(loaderVersion, out _))
                throw new InvalidOperationException(L.F("Geçersiz NeoForge sürümü: {0}", loaderVersion));

            string full = $"{mcVersion}-{loaderVersion}";
            return new CmlLib.Core.Installer.Forge.Versions.ForgeVersion(mcVersion, loaderVersion)
            {
                Files = new[]
                {
                    new ForgeVersionFile { Type = "installer", DirectUrl = $"{Maven}/{full}/forge-{full}-installer.jar" }
                }
            };
        }

        /// <summary>Bu adla kurulu profil NeoForge'a mı ait? (Kurulu değilse false.)</summary>
        public static bool ProfileIsNeoForge(MinecraftLauncher launcher, string mcVersion, string loaderVersion)
        {
            string path = launcher.MinecraftPath.GetVersionJsonPath($"{mcVersion}-forge-{loaderVersion}");
            try { return File.Exists(path) && File.ReadAllText(path).Contains("net.neoforged", StringComparison.Ordinal); }
            catch { return false; }
        }
    }
}
