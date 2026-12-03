using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;

namespace VuluLauncher
{
    /// <summary>
    /// Linux masaüstü karşılıkları (freedesktop standartları): başlangıçta açılma (~/.config/autostart), kısayol
    /// (.desktop), klasörde gösterme (FileManager1), çöp kutusu (gio), panoya dosya (wl-copy/xclip), kullanıcı
    /// klasörleri (user-dirs.dirs) ve kayıtlı şifrelerin şifrelenmesi (DPAPI yerine sistem anahtarlığı).
    /// Her şey o kullanıcıya özeldir; yönetici izni gerekmez.
    /// </summary>
    internal static class LinuxDesktop
    {
        private static string Home => Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        private static string ConfigHome => Environment.GetEnvironmentVariable("XDG_CONFIG_HOME") is { Length: > 0 } c ? c : Path.Combine(Home, ".config");
        private static string DataHome => Environment.GetEnvironmentVariable("XDG_DATA_HOME") is { Length: > 0 } d ? d : Path.Combine(Home, ".local", "share");

        public const string DesktopId = "vulu-launcher";

        // ---- Süreç yardımcıları ----

        /// <summary>Programı çalıştırır, çıktısını döner; yoksa ya da hata verirse null.</summary>
        internal static string? Run(string file, IEnumerable<string> args, string? stdin = null, int timeoutMs = 5000)
        {
            try
            {
                var start = new ProcessStartInfo(file)
                {
                    RedirectStandardOutput = true, RedirectStandardError = true, RedirectStandardInput = stdin != null,
                    UseShellExecute = false, CreateNoWindow = true,
                };
                foreach (var a in args) start.ArgumentList.Add(a);
                using var p = Process.Start(start);
                if (p == null) return null;
                if (stdin != null) { p.StandardInput.Write(stdin); p.StandardInput.Close(); }
                var output = p.StandardOutput.ReadToEndAsync();
                _ = p.StandardError.ReadToEndAsync();
                if (!p.WaitForExit(timeoutMs)) { try { p.Kill(); } catch { } return null; }
                return p.ExitCode == 0 ? output.Result : null;
            }
            catch { return null; }
        }

        /// <summary>Programı başlatıp bırakır (beklemez).</summary>
        internal static bool Spawn(string file, params string[] args)
        {
            try
            {
                var start = new ProcessStartInfo(file) { UseShellExecute = false, CreateNoWindow = true };
                foreach (var a in args) start.ArgumentList.Add(a);
                using var p = Process.Start(start);
                return p != null;
            }
            catch { return false; }
        }

        internal static bool HasCommand(string name) =>
            (Environment.GetEnvironmentVariable("PATH") ?? "/usr/bin:/bin").Split(':')
                .Any(dir => dir.Length > 0 && File.Exists(Path.Combine(dir, name)));

        // ---- Açma ve gösterme ----

        /// <summary>Adresi ya da dosyayı varsayılan uygulamayla açar.</summary>
        public static void Open(string target)
        {
            if (!Spawn("xdg-open", target))
                Process.Start(new ProcessStartInfo(target) { UseShellExecute = true });
        }

        /// <summary>Dosya yöneticisinde gösterir; seçiliyse dosya işaretli açılır (Dolphin, Nautilus, Nemo...).</summary>
        public static void ShowInFolder(string path, bool selectFile)
        {
            if (selectFile && File.Exists(path))
            {
                string uri = new Uri(path).AbsoluteUri;
                if (Run("dbus-send", new[] { "--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "/org/freedesktop/FileManager1",
                        "org.freedesktop.FileManager1.ShowItems", $"array:string:{uri}", "string:" }) != null) return;
                path = Path.GetDirectoryName(path) ?? path;
            }
            Open(path);
        }

        // ---- Kullanıcı klasörleri ----

        /// <summary>user-dirs.dirs'teki klasör (ör. DOWNLOAD → ~/İndirilenler); yoksa ~/fallback.</summary>
        public static string UserDir(string key, string fallback)
        {
            try
            {
                string file = Path.Combine(ConfigHome, "user-dirs.dirs");
                if (File.Exists(file))
                    foreach (var raw in File.ReadLines(file))
                    {
                        string line = raw.Trim();
                        string prefix = $"XDG_{key}_DIR=";
                        if (!line.StartsWith(prefix, StringComparison.Ordinal)) continue;
                        string value = line[prefix.Length..].Trim('"').Replace("$HOME", Home);
                        if (value.Length > 0 && value != Home) return value;
                    }
            }
            catch { }
            return Path.Combine(Home, fallback);
        }

        // ---- Başlangıçta açılma ----

        private static string AutostartFile => Path.Combine(ConfigHome, "autostart", DesktopId + ".desktop");

        public static void SetStartWithSystem(bool enabled, string exe)
        {
            try
            {
                if (enabled)
                {
                    Directory.CreateDirectory(Path.GetDirectoryName(AutostartFile)!);
                    File.WriteAllText(AutostartFile, DesktopEntry("vulu Launcher", "Minecraft launcher", exe, "--tray", IconPath(), autostart: true));
                }
                else if (File.Exists(AutostartFile)) File.Delete(AutostartFile);
            }
            catch { /* yazılamazsa launcher yine çalışır */ }
        }

        // ---- Kısayollar ----

        /// <summary>Masaüstüne .desktop kısayolu koyar (çalıştırılabilir ve güvenilir işaretli).</summary>
        public static string CreateShortcut(string name, string exe, string? arguments, string description, string? iconPath)
        {
            string safe = string.Concat(name.Select(c => Path.GetInvalidFileNameChars().Contains(c) ? '-' : c));
            string desktopDir = UserDir("DESKTOP", "Desktop");
            Directory.CreateDirectory(desktopDir);
            string path = Path.Combine(desktopDir, safe + ".desktop");
            File.WriteAllText(path, DesktopEntry(name, description, exe, arguments, PngIcon(iconPath) ?? IconPath(), autostart: false));
            try { File.SetUnixFileMode(path, File.GetUnixFileMode(path) | UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute); } catch { }
            // GNOME masaüstü uzantıları "güvenilir" işareti ister; KDE çalıştırılabilir olmasına bakar
            Run("gio", new[] { "set", path, "metadata::trusted", "true" });
            return path;
        }

        /// <summary>Uygulama menüsüne (başlat menüsü karşılığı) launcher'ı ekler; simge de oraya kopyalanır.</summary>
        public static void RegisterApplication(string exe)
        {
            try
            {
                string dir = Path.Combine(DataHome, "applications");
                Directory.CreateDirectory(dir);
                string file = Path.Combine(dir, DesktopId + ".desktop");
                string entry = DesktopEntry("vulu Launcher", "Minecraft launcher", exe, null, IconPath(), autostart: false);
                if (!File.Exists(file) || File.ReadAllText(file) != entry) File.WriteAllText(file, entry);
            }
            catch { }
        }

        /// <summary>Launcher simgesi (PNG); .desktop dosyaları .ico göstermez.</summary>
        private static string IconPath()
        {
            string png = Path.Combine(AppContext.BaseDirectory, "assets", "logo.png");
            return File.Exists(png) ? png : Path.Combine(AppContext.BaseDirectory, "logo.ico");
        }

        private static string? PngIcon(string? icon) =>
            icon != null && File.Exists(icon) && !icon.EndsWith(".ico", StringComparison.OrdinalIgnoreCase) ? icon : null;

        private static string DesktopEntry(string name, string comment, string exe, string? arguments, string icon, bool autostart)
        {
            var sb = new StringBuilder();
            sb.Append("[Desktop Entry]\nType=Application\n");
            sb.Append("Name=").Append(Escape(name)).Append('\n');
            sb.Append("Comment=").Append(Escape(comment)).Append('\n');
            sb.Append("Exec=").Append(ExecQuote(exe));
            if (!string.IsNullOrWhiteSpace(arguments))
                foreach (var arg in SplitArgs(arguments)) sb.Append(' ').Append(ExecQuote(arg));
            sb.Append('\n');
            sb.Append("Icon=").Append(icon).Append('\n');
            sb.Append("Terminal=false\nCategories=Game;\nStartupWMClass=vulu Launcher\n");
            if (autostart) sb.Append("X-GNOME-Autostart-enabled=true\nX-KDE-autostart-after=panel\n");
            return sb.ToString();
        }

        private static string Escape(string s) => s.Replace("\\", "\\\\").Replace("\n", " ");

        /// <summary>Desktop Entry şartnamesine göre Exec alanı tırnaklama.</summary>
        private static string ExecQuote(string arg)
        {
            if (arg.Length > 0 && arg.All(c => char.IsLetterOrDigit(c) || "-_./:=+,@".Contains(c))) return arg;
            var sb = new StringBuilder("\"");
            foreach (char c in arg)
            {
                if (c is '"' or '`' or '$' or '\\') sb.Append('\\');
                sb.Append(c == '%' ? "%%" : c.ToString());
            }
            return sb.Append('"').ToString();
        }

        /// <summary>"--play \"Paket adı\"" gibi tek satırı argümanlara böler (tırnaklar korunur).</summary>
        internal static List<string> SplitArgs(string line)
        {
            var list = new List<string>();
            var cur = new StringBuilder();
            bool quoted = false, any = false;
            foreach (char c in line)
            {
                if (c == '"') { quoted = !quoted; any = true; continue; }
                if (char.IsWhiteSpace(c) && !quoted)
                {
                    if (any) { list.Add(cur.ToString()); cur.Clear(); any = false; }
                    continue;
                }
                cur.Append(c); any = true;
            }
            if (any) list.Add(cur.ToString());
            return list;
        }

        // ---- Pano ve çöp kutusu ----

        /// <summary>Dosyayı panoya koyar (dosya yöneticisine yapıştırılabilir, sohbet uygulamalarına eklenebilir).</summary>
        public static bool CopyFileToClipboard(string path)
        {
            string uri = new Uri(path).AbsoluteUri;
            if (Environment.GetEnvironmentVariable("WAYLAND_DISPLAY") is { Length: > 0 } && HasCommand("wl-copy"))
                return SpawnWithInput("wl-copy", new[] { "--type", "text/uri-list" }, uri + "\r\n");
            if (HasCommand("xclip"))
                return SpawnWithInput("xclip", new[] { "-selection", "clipboard", "-t", "text/uri-list" }, uri + "\r\n");
            return false;
        }

        /// <summary>wl-copy/xclip panoyu tutmak için arkada kalır: beklenmez, yalnızca girdisi verilir.</summary>
        private static bool SpawnWithInput(string file, string[] args, string input)
        {
            try
            {
                var start = new ProcessStartInfo(file) { RedirectStandardInput = true, UseShellExecute = false, CreateNoWindow = true };
                foreach (var a in args) start.ArgumentList.Add(a);
                var p = Process.Start(start);
                if (p == null) return false;
                p.StandardInput.Write(input);
                p.StandardInput.Close();
                return true;
            }
            catch { return false; }
        }

        /// <summary>Çöp kutusuna taşır (dosya yöneticisinden geri alınabilir).</summary>
        public static bool MoveToTrash(string path) =>
            Run("gio", new[] { "trash", "--", path }, timeoutMs: 30000) != null && !File.Exists(path) && !Directory.Exists(path);

        // ---- Kayıtlı şifreler (DPAPI karşılığı) ----

        private const string SecretLabel = "vulu Launcher";
        private static readonly string[] SecretAttrs = { "application", "vulu-launcher", "purpose", "credential-key" };
        private static byte[]? _key;
        private static readonly object KeyLock = new();

        /// <summary>
        /// Veriyi bu kullanıcıya özel bir anahtarla AES-GCM ile şifreler. Anahtar sistem anahtarlığında (KWallet /
        /// GNOME Keyring, secret-tool ile) durur; anahtarlık yoksa yalnızca kullanıcının okuyabildiği bir dosyada.
        /// Biçim: 1 bayt sürüm + 12 bayt nonce + 16 bayt etiket + şifreli veri.
        /// </summary>
        public static byte[] Protect(byte[] data)
        {
            byte[] key = Key();
            byte[] nonce = RandomNumberGenerator.GetBytes(12);
            byte[] tag = new byte[16];
            byte[] cipher = new byte[data.Length];
            using (var aes = new AesGcm(key, 16)) aes.Encrypt(nonce, data, cipher, tag);
            var result = new byte[1 + 12 + 16 + cipher.Length];
            result[0] = 1;
            nonce.CopyTo(result, 1);
            tag.CopyTo(result, 13);
            cipher.CopyTo(result, 29);
            return result;
        }

        public static byte[] Unprotect(byte[] data)
        {
            if (data.Length < 29 || data[0] != 1) throw new CryptographicException("Tanınmayan biçim.");
            byte[] plain = new byte[data.Length - 29];
            using var aes = new AesGcm(Key(), 16);
            aes.Decrypt(data.AsSpan(1, 12), data.AsSpan(29), data.AsSpan(13, 16), plain);
            return plain;
        }

        private static byte[] Key()
        {
            lock (KeyLock)
            {
                if (_key != null) return _key;
                // 1) sistem anahtarlığı
                if (HasCommand("secret-tool"))
                {
                    string? stored = Run("secret-tool", new[] { "lookup" }.Concat(SecretAttrs), timeoutMs: 15000)?.Trim();
                    if (TryKey(stored) is { } k1) return _key = k1;
                    if (stored == null || stored.Length == 0)
                    {
                        // Anahtarlıkta yoksa: daha önce dosyaya düştüysek onu anahtarlığa taşı, yoksa yenisini üret
                        byte[] fresh = TryKey(ReadKeyFile()) ?? RandomNumberGenerator.GetBytes(32);
                        string b64 = Convert.ToBase64String(fresh);
                        if (Run("secret-tool", new[] { "store", "--label=" + SecretLabel }.Concat(SecretAttrs), stdin: b64, timeoutMs: 30000) != null
                            && TryKey(Run("secret-tool", new[] { "lookup" }.Concat(SecretAttrs), timeoutMs: 15000)?.Trim()) is { } k2)
                            return _key = k2;
                    }
                }
                // 2) yedek: yalnızca kullanıcının okuyabildiği dosya
                if (TryKey(ReadKeyFile()) is { } k3) return _key = k3;
                byte[] key = RandomNumberGenerator.GetBytes(32);
                WriteKeyFile(Convert.ToBase64String(key));
                return _key = key;
            }
        }

        private static string KeyFile => Path.Combine(AppPaths.AppData, ".credential-key");

        private static string? ReadKeyFile()
        {
            try { return File.Exists(KeyFile) ? File.ReadAllText(KeyFile).Trim() : null; } catch { return null; }
        }

        private static void WriteKeyFile(string b64)
        {
            Directory.CreateDirectory(AppPaths.AppData);
            using (var f = new FileStream(KeyFile, new FileStreamOptions
            {
                Mode = FileMode.Create, Access = FileAccess.Write,
                UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite,
            }))
                f.Write(Encoding.ASCII.GetBytes(b64));
            try { File.SetUnixFileMode(KeyFile, UnixFileMode.UserRead | UnixFileMode.UserWrite); } catch { }
        }

        private static byte[]? TryKey(string? b64)
        {
            if (string.IsNullOrEmpty(b64)) return null;
            try { var k = Convert.FromBase64String(b64); return k.Length == 32 ? k : null; } catch { return null; }
        }
    }
}
