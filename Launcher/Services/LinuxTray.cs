using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using Avalonia.Threading;

namespace VuluLauncher
{
    /// <summary>
    /// Linux: bildirim alanı simgesi (Avalonia TrayIcon → StatusNotifierItem; KDE ve uzantılı GNOME gösterir) ve
    /// masaüstü bildirimleri (notify-send → freedesktop bildirim servisi). Wayland pencerelerin kendini köşeye
    /// konumlamasına izin vermediği için Windows'taki sağ alt kart yerine sistemin bildirimleri kullanılır; tam ekran
    /// oyunda da masaüstü ortamı gösterir. Bildirime tıklanınca <see cref="Clicked"/> etiketiyle çağrılır.
    /// </summary>
    internal sealed class LinuxTray : IDisposable
    {
        private TrayIcon? _icon;
        private bool _disposed;
        private readonly string? _notifyIcon;

        public event Action<string?>? Clicked;
        public event Action? IconClicked;
        public event Action? ExitRequested;

        public LinuxTray()
        {
            string png = Path.Combine(AppContext.BaseDirectory, "assets", "logo.png");
            _notifyIcon = File.Exists(png) ? png : null;
        }

        /// <summary>Simgeyi bildirim alanına koyar (arayüz iş parçacığından çağrılabilir; değilse oraya aktarılır).</summary>
        public void ShowIcon() => Dispatcher.UIThread.Post(() =>
        {
            if (_disposed) return;
            try
            {
                if (_icon == null)
                {
                    var menu = new NativeMenu();
                    var open = new NativeMenuItem("vulu Launcher'ı aç");
                    open.Click += (_, _) => IconClicked?.Invoke();
                    var exit = new NativeMenuItem("Çıkış");
                    exit.Click += (_, _) => ExitRequested?.Invoke();
                    menu.Items.Add(open);
                    menu.Items.Add(new NativeMenuItemSeparator());
                    menu.Items.Add(exit);
                    _icon = new TrayIcon { ToolTipText = "vulu Launcher", Menu = menu };
                    using (var stream = AssetLoader.Open(new Uri("avares://vulu Launcher/Assets/logo.png")))
                        _icon.Icon = new WindowIcon(new Bitmap(stream));
                    _icon.Clicked += (_, _) => IconClicked?.Invoke();
                    if (Application.Current is { } app)
                    {
                        var icons = TrayIcon.GetIcons(app) ?? new TrayIcons();
                        icons.Add(_icon);
                        TrayIcon.SetIcons(app, icons);
                    }
                }
                _icon.IsVisible = true;
            }
            catch (Exception ex) { LogFile.Write("[tepsi] simge eklenemedi: " + ex.Message); }
        });

        /// <summary>
        /// Masaüstü bildirimi. notify-send "Aç" eylemiyle bekletilir; kullanıcı bildirime tıklarsa çıktısı "default"
        /// olur ve <see cref="Clicked"/> çağrılır. Bildirim kapanınca süreç biter.
        /// </summary>
        public void Notify(string title, string body, string? tag, string? imagePath)
        {
            if (_disposed) return;
            _ = Task.Run(async () =>
            {
                try
                {
                    var start = new ProcessStartInfo("notify-send")
                    {
                        RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true,
                    };
                    start.ArgumentList.Add("--app-name=vulu Launcher");
                    string? icon = imagePath != null && File.Exists(imagePath) ? imagePath : _notifyIcon;
                    if (icon != null) start.ArgumentList.Add("--icon=" + icon);
                    start.ArgumentList.Add("--hint=string:desktop-entry:" + LinuxDesktop.DesktopId);
                    start.ArgumentList.Add("--action=default=Aç");
                    start.ArgumentList.Add(Clip(title, 120));
                    start.ArgumentList.Add(Clip(body, 400));
                    using var p = Process.Start(start);
                    if (p == null) return;
                    _ = p.StandardError.ReadToEndAsync();
                    string output = (await p.StandardOutput.ReadToEndAsync()).Trim();
                    await p.WaitForExitAsync();
                    if (output == "default" && !_disposed) Dispatcher.UIThread.Post(() => Clicked?.Invoke(tag));
                }
                catch (Exception ex) { LogFile.Write("[bildirim] gösterilemedi: " + ex.Message); }
            });
        }

        private static string Clip(string s, int max) => s.Length <= max ? s : s[..(max - 1)] + "…";

        public void Dispose()
        {
            _disposed = true;
            var icon = _icon;
            _icon = null;
            if (icon == null) return;
            try
            {
                if (Dispatcher.UIThread.CheckAccess()) { icon.IsVisible = false; icon.Dispose(); }
                else Dispatcher.UIThread.Post(() => { icon.IsVisible = false; icon.Dispose(); });
            }
            catch { }
        }
    }
}
