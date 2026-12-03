using System.Diagnostics;
using System.IO.Compression;
using System.Text.Json;
using VuluShared;

namespace Installer
{
    /// <summary>Arayüze gönderilen anlık durum.</summary>
    internal sealed record InstallStatus(
        string Step,              // download | verify | install | shortcuts | done | error
        string Title,
        string Detail = "",
        double? Progress = null,  // 0..1; null = belirsiz
        string? Version = null);

    internal sealed record InstallOptions(string Directory, bool DesktopShortcut, bool StartMenuShortcut);

    /// <summary>
    /// En son sürümü vulu sunucusundan indirir, doğrular ve kurar. Dosyalar önce geçici klasörde hazırlanır,
    /// her biri release.json'daki hash ile karşılaştırılır; ancak hepsi sağlamsa kurulum klasörüne konur.
    /// Klasörde önceden kalan oyun dosyalarına (instances, java, minecraft_core) dokunulmaz.
    /// </summary>
    internal sealed class InstallEngine
    {
        private readonly Action<InstallStatus> _report;

        public InstallEngine(Action<InstallStatus> report)
        {
            _report = report;
        }

        public async Task<string> RunAsync(InstallOptions options, LatestRelease latest, CancellationToken token)
        {
            var manifest = latest.Manifest;
            string version = Releases.Clean(manifest.Version);
            string dir = ValidateDirectory(options.Directory);

            if (LauncherRunningFrom(dir))
                throw new InvalidOperationException("vulu Launcher şu an bu klasörden açık. Kapatıp tekrar dene.");

            EnsureDiskSpace(dir, manifest);

            string work = Path.Combine(Path.GetTempPath(), "vulu-setup-" + Guid.NewGuid().ToString("N")[..8]);
            Directory.CreateDirectory(work);
            try
            {
                string zip = await DownloadAsync(latest, version, Path.Combine(work, "app.zip"), token);

                _report(new InstallStatus("verify", "Dosyalar doğrulanıyor…", "", null, version));
                string staging = Path.Combine(work, "app");
                await Task.Run(() => ExtractAndVerify(zip, staging, manifest), token);

                _report(new InstallStatus("install", "Kuruluyor…", dir, null, version));
                await Task.Run(() => Place(staging, dir, manifest), token);

                _report(new InstallStatus("shortcuts", "Kısayollar oluşturuluyor…", "", null, version));
                string launcher = Path.Combine(dir, Releases.LauncherExeName);
                if (OperatingSystem.IsLinux())
                {
                    // Uygulama menüsü kaydı her zaman yazılır: launcher ve "Kaldır" eylemi oradan bulunur
                    if (options.StartMenuShortcut || !File.Exists(InstallInfo.StartMenuShortcut)) WriteLinuxMenuEntry(dir);
                }
                else if (options.StartMenuShortcut) InstallInfo.CreateShortcut(InstallInfo.StartMenuShortcut, launcher, InstallInfo.AppName);
                if (options.DesktopShortcut) InstallInfo.CreateShortcut(InstallInfo.DesktopShortcut, launcher, InstallInfo.AppName);
                InstallInfo.WriteUninstallEntry(dir, version);

                _report(new InstallStatus("done", "Kurulum tamamlandı", dir, 1, version));
                return dir;
            }
            finally
            {
                try { Directory.Delete(work, recursive: true); } catch { /* geçici klasör, Windows temizler */ }
            }
        }

        // ── Klasör ve alan ────────────────────────────────────────────────
        public static string ValidateDirectory(string dir)
        {
            if (string.IsNullOrWhiteSpace(dir)) throw new InvalidOperationException("Kurulum klasörü seçilmedi.");
            string full = Path.GetFullPath(dir.Trim().Trim('"'));
            if (!OperatingSystem.IsWindows())
            {
                if (full.TrimEnd('/').Length == 0) throw new InvalidOperationException("Kök klasöre kurulamaz; bir klasör seç.");
                string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile).TrimEnd('/');
                if (full.TrimEnd('/') == home) throw new InvalidOperationException("Ev klasörünün kendisine kurulamaz; içinde bir klasör seç.");
                return full;
            }
            if (string.Equals(full.TrimEnd('\\'), Path.GetPathRoot(full)?.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Diskin köküne kurulamaz; bir klasör seç (ör. D:\\Oyunlar\\vuluLauncher).");

            string windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            if (full.StartsWith(windows, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Windows klasörüne kurulamaz.");
            return full;
        }

        /// <summary>Yolda boşluk varsa uyarı (kuruluma engel değil): bazı mod yükleyiciler ve modlar boşluklu yolda sorun çıkarır.</summary>
        public static string? PathWarning(string dir) =>
            dir.Contains(' ') ? "Yolda boşluk var; bazı modlar ve mod yükleyiciler boşluklu klasörlerde sorun çıkarabilir. Boşluksuz bir klasör önerilir." : null;

        /// <summary>Seçilen klasörün sürücüsündeki boş alan (MB); okunamazsa null.</summary>
        public static long? FreeSpaceMb(string dir)
        {
            try
            {
                string? root = Path.GetPathRoot(Path.GetFullPath(dir));
                return root == null ? null : new DriveInfo(root).AvailableFreeSpace / 1024 / 1024;
            }
            catch
            {
                return null;
            }
        }

        private static void EnsureDiskSpace(string dir, ReleaseManifest manifest)
        {
            long installed = manifest.Files.Sum(f => f.Size);
            long needed = installed + manifest.Size + 200L * 1024 * 1024; // zip + açılmış hali + pay
            long? free = FreeSpaceMb(dir);
            if (free != null && free.Value * 1024 * 1024 < needed)
                throw new InvalidOperationException(L.F("Yeterli boş alan yok. Gereken: {0} MB, boş: {1} MB.", needed / 1024 / 1024, free));
        }

        // ── İndirme ───────────────────────────────────────────────────────
        private async Task<string> DownloadAsync(LatestRelease latest, string version, string target, CancellationToken token)
        {
            var manifest = latest.Manifest;
            _report(new InstallStatus("download", $"v{version} indiriliyor…", "", 0, version));

            // Asıl sunucu olmazsa GitHub'dan; hash aşağıda manifest'e karşı doğrulanır
            Exception? last = null;
            foreach (string url in latest.ZipUrls)
            {
                try
                {
                    await DownloadZipFromAsync(url, target, manifest, version, token);
                    last = null;
                    break;
                }
                catch (Exception e) when (Releases.IsNetworkError(e, token)) { last = e; }
            }
            if (last != null) throw new HttpRequestException("Launcher indirilemedi: vulu sunucusuna da yedeği GitHub'a da ulaşılamadı.", last);

            if (!string.Equals(Releases.Sha256Of(target), manifest.Sha256, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException("İndirilen dosya doğrulanamadı (hash uyuşmuyor). Tekrar dene.");
            return target;
        }

        private async Task DownloadZipFromAsync(string url, string target, ReleaseManifest manifest, string version, CancellationToken token)
        {
            using (var http = Releases.CreateHttpClient(TimeSpan.FromMinutes(30)))
            using (var response = await http.GetAsync(url, HttpCompletionOption.ResponseHeadersRead, token))
            {
                response.EnsureSuccessStatusCode();
                long total = response.Content.Headers.ContentLength ?? manifest.Size;

                await using var stream = await response.Content.ReadAsStreamAsync(token);
                await using var file = File.Create(target);
                var buffer = new byte[81920];
                long done = 0, lastReport = 0;
                var clock = Stopwatch.StartNew();
                int read;
                while ((read = await stream.ReadAsync(buffer, token)) > 0)
                {
                    await file.WriteAsync(buffer.AsMemory(0, read), token);
                    done += read;
                    if (clock.ElapsedMilliseconds - lastReport < 120 && done != total) continue;
                    lastReport = clock.ElapsedMilliseconds;

                    double seconds = Math.Max(clock.Elapsed.TotalSeconds, 0.1);
                    string amount = total > 0 ? $"{Mb(done)} / {Mb(total)} MB" : $"{Mb(done)} MB";
                    _report(new InstallStatus("download", $"v{version} indiriliyor…",
                        $"{amount} · {done / seconds / 1024 / 1024:F1} MB/sn", total > 0 ? (double)done / total : null, version));
                }
            }
        }

        private static string Mb(long bytes) => (bytes / 1024.0 / 1024.0).ToString("F1");

        private static void ExtractAndVerify(string zipPath, string staging, ReleaseManifest manifest)
        {
            Directory.CreateDirectory(staging);
            ZipFile.ExtractToDirectory(zipPath, staging);
            foreach (var file in manifest.Files)
            {
                string path = Releases.ResolveInside(staging, file.Path)
                    ?? throw new InvalidDataException(L.F("Geçersiz dosya yolu: {0}", file.Path));
                if (!File.Exists(path) || !string.Equals(Releases.Sha256Of(path), file.Sha256, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException(L.F("Dosya doğrulanamadı: {0}", file.Path));
            }
            // Zip çalıştırma izinlerini taşımaz (Linux)
            foreach (string exe in Releases.Executables) LinuxShell.MakeExecutable(Path.Combine(staging, exe));
        }

        /// <summary>
        /// Linux uygulama menüsü kaydı: launcher'ı açar; sağ tık menüsünde "Kaldır" eylemi Updater'ı kaldırma
        /// modunda açar (Windows'taki "Program ekle/kaldır" karşılığı).
        /// </summary>
        private static void WriteLinuxMenuEntry(string dir)
        {
            string launcher = Path.Combine(dir, Releases.LauncherExeName);
            string updater = Path.Combine(dir, Releases.UpdaterExeName);
            string entry = LinuxShell.DesktopEntry(InstallInfo.AppName, "Minecraft launcher", launcher, null, LinuxShell.IconIn(dir), autostart: false)
                + "Actions=uninstall;\n\n[Desktop Action uninstall]\nName=vulu Launcher'ı kaldır\nExec="
                + LinuxShell.ExecQuote(updater) + " " + InstallInfo.UninstallSwitch + "\n";
            Directory.CreateDirectory(Path.GetDirectoryName(InstallInfo.StartMenuShortcut)!);
            File.WriteAllText(InstallInfo.StartMenuShortcut, entry);
        }

        // ── Yerleştirme ───────────────────────────────────────────────────
        /// <summary>
        /// Doğrulanmış dosyaları kurulum klasörüne kopyalar (varsa üzerine) ve install.json'u yazar. Onarım/güncellemede
        /// önceki sürümde olup yenisinde olmayan dosyalar da silinir (Updater'ın yaptığı gibi); başka dosyalara dokunulmaz.
        /// </summary>
        private static void Place(string staging, string dir, ReleaseManifest manifest)
        {
            Directory.CreateDirectory(dir);
            var previous = ReadInstalled(dir);

            var newPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var file in manifest.Files)
            {
                string source = Releases.ResolveInside(staging, file.Path)!;
                string target = Releases.ResolveInside(dir, file.Path)
                    ?? throw new InvalidDataException(L.F("Geçersiz dosya yolu: {0}", file.Path));
                newPaths.Add(target);
                Directory.CreateDirectory(Path.GetDirectoryName(target)!);
                File.Copy(source, target, overwrite: true);
            }

            foreach (var file in previous?.Files ?? new List<ReleaseFile>())
            {
                string? stale = Releases.ResolveInside(dir, file.Path);
                if (stale == null || newPaths.Contains(stale) || !File.Exists(stale)) continue;
                if (string.Equals(Path.GetFileName(stale), Releases.InstallFileName, StringComparison.OrdinalIgnoreCase)) continue;
                try { File.Delete(stale); } catch { /* kullanımda; zararsız, bir sonraki güncellemede tekrar denenir */ }
            }

            var install = new ReleaseManifest
            {
                Version = Releases.Clean(manifest.Version),
                Notes = manifest.Notes,
                PublishedAt = manifest.PublishedAt,
                Files = manifest.Files
            };
            File.WriteAllText(Path.Combine(dir, Releases.InstallFileName), JsonSerializer.Serialize(install, Releases.Json));
        }

        /// <summary>Kurulu sürümün dosya listesi; yoksa ya da okunamazsa null (ilk kurulum).</summary>
        private static ReleaseManifest? ReadInstalled(string dir)
        {
            try
            {
                string path = Path.Combine(dir, Releases.InstallFileName);
                return File.Exists(path) ? JsonSerializer.Deserialize<ReleaseManifest>(File.ReadAllText(path), Releases.Json) : null;
            }
            catch { return null; }
        }

        public static bool LauncherRunningFrom(string dir)
        {
            string root = Path.GetFullPath(dir).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            foreach (string name in new[] { Path.GetFileNameWithoutExtension(Releases.LauncherExeName), Path.GetFileNameWithoutExtension(Releases.UpdaterExeName) })
            {
                foreach (var process in Process.GetProcessesByName(name))
                {
                    try
                    {
                        if (process.MainModule?.FileName?.StartsWith(root, StringComparison.OrdinalIgnoreCase) == true) return true;
                    }
                    catch { /* erişilemeyen süreç başka bir kuruluma aittir */ }
                    finally { process.Dispose(); }
                }
            }
            return false;
        }

        public static void Launch(string dir)
        {
            string exe = Path.Combine(dir, Releases.LauncherExeName);
            Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = dir });
        }
    }
}
