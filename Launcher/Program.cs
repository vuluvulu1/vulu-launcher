using System.Runtime.InteropServices;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using VuluLauncher.Native;

namespace VuluLauncher
{
    internal static class Program
    {
        // Arayüzün tasarlandığı alan (DIP). Pencere ekrana göre bunun katı olur; küçük ekranda sığdırılır.
        private const int BaseWidth = 1320;
        private const int BaseHeight = 820;

        [System.Runtime.InteropServices.DllImport("libc", CharSet = System.Runtime.InteropServices.CharSet.Ansi)]
        private static extern int setenv(string name, string value, int overwrite);

        [STAThread]
        private static void Main(string[] args)
        {
            // Masaüstü kısayolu: "--play <paket>" / "--join <sunucu>"
            var action = StartupAction.Parse(args);
            // Bilgisayar açılışı (başlangıç kaydı): pencere açılmadan bildirim alanında başlar
            bool startInTray = args.Contains("--tray");
            // Linux'ta program klasörü (ör. derleme çıktısı ya da /opt) oyun dosyaları için uygun değil:
            // her şey kullanıcının veri klasöründe durur (~/.local/share/vuluLauncher)
            if (!OperatingSystem.IsWindows()) AppPaths.Initialize(AppPaths.AppData, AppPaths.AppData);
            // Gömülü tarayıcı (WebKitGTK, elle indirilecek CurseForge dosyaları): DMA-BUF çizimi NVIDIA + Wayland'de
            // "Failed to create GBM buffer" verip sayfayı boş gösteriyor. Kullanıcı kendi değerini verdiyse dokunulmaz.
            // .NET'in SetEnvironmentVariable'ı yerel ortamı değiştirmez; WebKit getenv ile okur, bu yüzden libc'nin setenv'i
            if (OperatingSystem.IsLinux() && Environment.GetEnvironmentVariable("WEBKIT_DISABLE_DMABUF_RENDERER") == null)
            {
                try { setenv("WEBKIT_DISABLE_DMABUF_RENDERER", "1", 0); } catch { /* libc yoksa tarayıcı yine açılır */ }
            }
#if DEBUG
            // Yalnızca geliştirme derlemesinde: testler gerçek kullanıcı verisine (kayıtlı şifre, ayarlar) dokunmasın
            if (Environment.GetEnvironmentVariable("VULU_APP_DATA") is { Length: > 0 } testData)
                AppPaths.Initialize(testData, AppContext.BaseDirectory);
#endif

            // Yeniden başlatma (dil değişti): önceki kopya kapanana kadar beklenir, kilidi o bırakınca bu alır
            int waitIndex = Array.IndexOf(args, "--wait-pid");
            if (waitIndex >= 0 && waitIndex + 1 < args.Length && int.TryParse(args[waitIndex + 1], out int waitPid))
            {
                try { using var old = System.Diagnostics.Process.GetProcessById(waitPid); old.WaitForExit(15000); }
                catch { /* zaten kapanmış */ }
            }

            // Launcher zaten açıksa yeni kopya açılmaz; istek açık olana gider ve o öne gelir
            using var single = new SingleInstance();
            if (!single.TryAcquire())
            {
                // Zaten açıksa açılış kaydı bir şey yapmaz (açık launcher öne gelmesin)
                if (!startInTray) SingleInstance.Forward(action);
                return;
            }

#if !DEBUG
            // Discord tarzı açılış: önce Updater sürümü denetler, sonra launcher'ı "--from-updater" ile açar.
            // Updater yoksa ya da açılamazsa launcher normal şekilde devam eder. Kısayoldan açılışta beklemeden
            // doğrudan açılır (güncelleme varsa launcher içinde sorulur).
            if (action == null && !startInTray && !args.Contains("--from-updater"))
            {
                single.Release();   // Updater'ın açacağı launcher kilidi alabilsin
                if (StartUpdater()) return;
                if (!single.TryAcquire()) { SingleInstance.Forward(null); return; }
            }
#endif

#if DEBUG
            PerfProbe.Mark("main() başı");
#endif
            // Önbellek temizliği ve eski güncelleme dosyaları
            Storage.CleanUpAtStartup();

            // Avalonia: ana iş parçacığı arayüz iş parçacığı olur; pencere kapatılsa da (bildirim alanı) uygulama sürer
            var lifetime = new ClassicDesktopStyleApplicationLifetime { Args = args, ShutdownMode = ShutdownMode.OnExplicitShutdown };
            AppBuilder.Configure<App>().UsePlatformDetect().LogToTrace().SetupWithLifetime(lifetime);
#if DEBUG
            PerfProbe.Start();
            PerfProbe.Mark("avalonia hazır");
#endif

            using var host = new DesktopHost(lifetime);
            var bridge = new Bridge(host.SendToUi);
            CoreClient.Instance.Attach(bridge);
            var app = new LauncherApp(bridge, host);
            host.NotificationClicked += app.OnNotificationClicked;
            host.WindowVisibilityChanged += app.OnWindowVisibilityChanged;
            app.RegisterCommands();
            app.SetStartupAction(action);
            single.Listen(app.OnRemoteCommand);
            app.ApplyStartWithSystem();
            // Linux: uygulama menüsünde görünsün (başlat menüsü kısayolunun karşılığı; kurucu yok)
            if (!OperatingSystem.IsWindows() && Environment.ProcessPath is { } exePath) LinuxDesktop.RegisterApplication(exePath);
            if (startInTray) app.StartInBackground();

            host.Start(startInTray);
#if DEBUG
            PerfProbe.Mark("pencere kuruldu");
#endif
            lifetime.Start(args);

            app.Shutdown();
        }

        /// <summary>Pencerenin boyutu (DIP) ve arayüz ölçeği; ayarlara ve ekrana göre.</summary>
        internal static (double Width, double Height, double Scale) WindowLayoutDip(string setting)
        {
            var (width, height, zoom) = WindowLayout(setting);
            double dpi = SystemScale();
            return (width / dpi, height / dpi, zoom / 100.0);
        }

        /// <summary>
        /// Pencere boyutu ve arayüz yakınlaştırması. Otomatikte ("") büyük ekranlarda pencere ekranın yaklaşık %72'sine
        /// büyür ve arayüz onunla birlikte yakınlaşır (küçük görünmesin). Hazır boyut seçildiyse ("1600x900") pencere tam
        /// o boyutta olur, arayüz pencereye göre ölçeklenir (LoL istemcisindeki gibi). Her durumda pencere masaüstünün
        /// kullanılabilir alanına sığdırılır.
        /// </summary>
        internal static (int Width, int Height, int Zoom) WindowLayout(string setting)
        {
            var (width, height, zoom) = BaseLayout(setting);
            // Ayarlardaki "yazı ve arayüz boyutu" pencereyi değil, içindeki her şeyi büyütür
            return (width, height, (int)Math.Round(Math.Clamp(zoom * AppSettings.Current.UiScale / 100.0, 60, 300)));
        }

        private static (int Width, int Height, int Zoom) BaseLayout(string setting)
        {
            double dpi = SystemScale();
            if (AppSettings.ParseWindowSize(setting) is { } size)
            {
                var (w, h) = FitToWorkArea(size.Width, size.Height);
                double z = Math.Min(w / (BaseWidth * dpi), h / (BaseHeight * dpi));
                return (w, h, (int)Math.Round(100 * Math.Clamp(z, 0.6, 2.5)));
            }
            double k = WorkArea() is { } area
                ? Math.Min(0.72 * area.Width / (BaseWidth * dpi), 0.80 * area.Height / (BaseHeight * dpi))
                : 1;
            k = Math.Clamp(Math.Round(k * 20) / 20, 1, 1.6);   // %5 adımlarla, %100–160
            var (width, height) = FitToWorkArea((int)(BaseWidth * dpi * k), (int)(BaseHeight * dpi * k));
            // Pencere ekrana sığdırılmak için küçüldüyse yakınlaştırma da o oranda azalır
            double fit = Math.Min(width / (BaseWidth * dpi * k), height / (BaseHeight * dpi * k));
            return (width, height, (int)Math.Round(100 * k * Math.Min(1, fit)));
        }

        /// <summary>
        /// Küçük ekranlarda (ör. 1366×768 dizüstü) pencere görev çubuğunun altına taşmasın: masaüstünün
        /// kullanılabilir alanına sığacak kadar küçültülür. Arayüz esnek olduğu için daha küçük boyutta da çalışır.
        /// </summary>
        private static (int Width, int Height) FitToWorkArea(int width, int height)
        {
            if (WorkArea() is not { } area) return (width, height);
            return (Math.Min(width, (int)(area.Width * 0.96)), Math.Min(height, (int)(area.Height * 0.96)));
        }

        /// <summary>Masaüstünün görev çubuğu dışındaki alanı (piksel).</summary>
        internal static (int Width, int Height)? WorkArea()
        {
            if (!OperatingSystem.IsWindows())
            {
                // Linux: ekran bilgisi Avalonia'dan (pencere kurulduktan sonra); piksel cinsinden
                try
                {
                    if (ScreenSource?.Screens.Primary is { } screen) return (screen.WorkingArea.Width, screen.WorkingArea.Height);
                }
                catch { }
                return null;
            }
            var area = new RECT();
            return SystemParametersInfo(0x0030 /* SPI_GETWORKAREA */, 0, ref area, 0)
                ? (area.Right - area.Left, area.Bottom - area.Top) : null;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct RECT { public int Left, Top, Right, Bottom; }

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool SystemParametersInfo(uint action, uint param, ref RECT value, uint winIni);

        private static bool StartUpdater()
        {
            string updater = Path.Combine(AppContext.BaseDirectory, VuluShared.Releases.UpdaterExeName);
            if (!File.Exists(updater)) return false;
            try
            {
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(updater)
                {
                    UseShellExecute = false,
                    WorkingDirectory = AppContext.BaseDirectory
                });
                return true;
            }
            catch
            {
                return false;
            }
        }

        /// <summary>Linux'ta ekran bilgisinin okunacağı pencere (DesktopHost kurar).</summary>
        internal static TopLevel? ScreenSource { get; set; }

        /// <summary>Sistem ölçeği (1 = %100). Windows'ta sistem DPI'ı; Linux'ta birincil ekranın ölçeği.</summary>
        private static double SystemScale()
        {
            if (OperatingSystem.IsWindows()) return Math.Max(1, GetDpiForSystem() / 96.0);
            try { if (ScreenSource?.Screens.Primary is { } screen) return Math.Max(1, screen.Scaling); } catch { }
            return 1;
        }

        [DllImport("user32.dll")] private static extern uint GetDpiForSystem();
    }
}
