using System.Diagnostics;
using System.Text;

namespace VuluShared
{
    /// <summary>
    /// Linux masaüstü standartlarının (freedesktop) Launcher, kurulum programı ve Updater'ın ortak kullandığı parçaları:
    /// kullanıcı klasörleri (user-dirs.dirs), .desktop kısayolları ve çalıştırma izni.
    /// </summary>
    public static class LinuxShell
    {
        public const string DesktopId = "vulu-launcher";

        public static string Home => Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        public static string ConfigHome => Environment.GetEnvironmentVariable("XDG_CONFIG_HOME") is { Length: > 0 } c ? c : Path.Combine(Home, ".config");
        public static string DataHome => Environment.GetEnvironmentVariable("XDG_DATA_HOME") is { Length: > 0 } d ? d : Path.Combine(Home, ".local", "share");

        /// <summary>Uygulama menüsündeki kayıt (başlat menüsü karşılığı).</summary>
        public static string MenuEntryPath => Path.Combine(DataHome, "applications", DesktopId + ".desktop");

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

        /// <summary>
        /// .desktop kısayolu yazar. Masaüstündeyse çalıştırılabilir ve güvenilir işaretlenir (KDE izne, GNOME
        /// "trusted" işaretine bakar). Simge PNG olmalı; .desktop dosyaları .ico göstermez.
        /// </summary>
        public static void WriteDesktopEntry(string path, string name, string comment, string exe, string? arguments, string? icon, bool autostart = false)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, DesktopEntry(name, comment, exe, arguments, icon, autostart));
            if (!path.StartsWith(Path.Combine(DataHome, "applications"), StringComparison.Ordinal) && !autostart)
            {
                MakeExecutable(path);
                Run("gio", "set", path, "metadata::trusted", "true");
            }
        }

        public static string DesktopEntry(string name, string comment, string exe, string? arguments, string? icon, bool autostart)
        {
            var sb = new StringBuilder();
            sb.Append("[Desktop Entry]\nType=Application\n");
            sb.Append("Name=").Append(Escape(name)).Append('\n');
            sb.Append("Comment=").Append(Escape(comment)).Append('\n');
            sb.Append("Exec=").Append(ExecQuote(exe));
            if (!string.IsNullOrWhiteSpace(arguments))
                foreach (var arg in SplitArgs(arguments)) sb.Append(' ').Append(ExecQuote(arg));
            sb.Append('\n');
            if (!string.IsNullOrEmpty(icon)) sb.Append("Icon=").Append(icon).Append('\n');
            sb.Append("Terminal=false\nCategories=Game;\nStartupWMClass=vulu Launcher\n");
            if (autostart) sb.Append("X-GNOME-Autostart-enabled=true\nX-KDE-autostart-after=panel\n");
            return sb.ToString();
        }

        /// <summary>Kurulum klasöründeki launcher simgesi (PNG).</summary>
        public static string? IconIn(string installDir)
        {
            string png = Path.Combine(installDir, "assets", "logo.png");
            return File.Exists(png) ? png : null;
        }

        private static string Escape(string s) => s.Replace("\\", "\\\\").Replace("\n", " ");

        /// <summary>Desktop Entry şartnamesine göre Exec alanı tırnaklama.</summary>
        public static string ExecQuote(string arg)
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
        public static List<string> SplitArgs(string line)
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

        /// <summary>Dosyaya çalıştırma izni verir (zip açılınca izinler kaybolur).</summary>
        public static void MakeExecutable(string path)
        {
            if (OperatingSystem.IsWindows() || !File.Exists(path)) return;
            try
            {
                File.SetUnixFileMode(path, File.GetUnixFileMode(path)
                    | UnixFileMode.UserRead | UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute);
            }
            catch { }
        }

        /// <summary>Programı çalıştırır, bitmesini bekler (en çok 10 sn); başarılıysa true.</summary>
        public static bool Run(string file, params string[] args)
        {
            try
            {
                var start = new ProcessStartInfo(file) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
                foreach (var a in args) start.ArgumentList.Add(a);
                using var p = Process.Start(start);
                if (p == null) return false;
                _ = p.StandardOutput.ReadToEndAsync();
                _ = p.StandardError.ReadToEndAsync();
                if (!p.WaitForExit(10000)) { try { p.Kill(); } catch { } return false; }
                return p.ExitCode == 0;
            }
            catch { return false; }
        }
    }
}
