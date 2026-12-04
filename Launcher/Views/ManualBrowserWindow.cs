using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using VuluLauncher.Native;

namespace VuluLauncher.Views
{
    /// <summary>
    /// Elle indirilmesi gereken CurseForge dosyaları için launcher'ın içindeki tarayıcı. Kullanıcı sayfayı kendisi açar
    /// ve indirmeyi başlatır (CurseForge'un kuralı); tarayıcı dosya adresine gittiği anda launcher gezinmeyi durdurur,
    /// dosyayı indirir, doğrular ve yerine koyar. Launcher indiremezse aynı adres tarayıcının kendi indirmesine
    /// bırakılır; dosya İndirilenler'e düşer ve İndirilenler izlemesi onu bulur.
    /// Linux'ta WebKitGTK (webkit2gtk-4.1), Windows'ta WebView2 gerekir; yoksa sayfa dış tarayıcıda açılır.
    /// </summary>
    internal sealed class ManualBrowserWindow : Window
    {
        private readonly NativeWebView _web;
        private readonly Func<string, Task<bool>> _onDownload;
        private readonly TextBlock _address = new() { VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis, Opacity = 0.75 };
        private readonly TextBlock _status = new() { VerticalAlignment = VerticalAlignment.Center, FontWeight = FontWeight.SemiBold };
        private readonly Button _back = new() { Content = "‹ Geri", IsEnabled = false };
        /// <summary>Launcher'ın indiremediği, tarayıcının kendisine bırakılan adresler (bir kez geçer).</summary>
        private readonly HashSet<string> _passThrough = new();
        private string _current;

        private ManualBrowserWindow(string title, string url, Func<string, Task<bool>> onDownload)
        {
            _current = url;
            _onDownload = onDownload;
            Title = L.F("{0} · vulu", title);
            Width = 1100;
            Height = 760;
            MinWidth = 640;
            MinHeight = 480;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            this[!BackgroundProperty] = new Avalonia.Markup.Xaml.MarkupExtensions.DynamicResourceExtension("Bg");

            _web = new NativeWebView { Source = new Uri(url) };
            _web.NavigationStarted += OnNavigationStarted;
            _web.NavigationCompleted += (_, _) => { _back.IsEnabled = _web.CanGoBack; };
            // Yeni sekme açmak isteyen bağlantılar aynı pencerede açılır
            _web.NewWindowRequested += (_, e) => { e.Handled = true; if (e.Request != null) _web.Navigate(e.Request); };

            _back.Click += (_, _) => _web.GoBack();
            var external = new Button { Content = "Tarayıcıda aç" };
            external.Click += (_, _) => { try { CoreClient.Instance.Call("cf.openPage", new { url = _current }).ContinueWith(_ => { }); } catch { } };

            var bar = new Grid
            {
                ColumnDefinitions = new ColumnDefinitions("Auto,*,Auto,Auto"),
                ColumnSpacing = 12,
                Margin = new Thickness(12, 8),
            };
            bar.Children.Add(_back);
            Grid.SetColumn(_address, 1); bar.Children.Add(_address);
            Grid.SetColumn(_status, 2); bar.Children.Add(_status);
            Grid.SetColumn(external, 3); bar.Children.Add(external);

            var hint = new TextBlock
            {
                Text = "Sayfadaki indirme kendiliğinden başlamazsa Download düğmesine bas. Dosya inince launcher onu doğrulayıp pakete koyar.",
                Margin = new Thickness(12, 0, 12, 8),
                Opacity = 0.75,
                TextWrapping = TextWrapping.Wrap,
            };

            var root = new DockPanel();
            var top = new StackPanel();
            top.Children.Add(bar);
            top.Children.Add(hint);
            DockPanel.SetDock(top, Dock.Top);
            root.Children.Add(top);
            root.Children.Add(_web);
            Content = root;
            ShowAddress(url);
        }

        /// <summary>Dosya adresine gidiliyorsa gezinmeyi durdurup launcher'a indirtir.</summary>
        private void OnNavigationStarted(object? sender, WebViewNavigationStartingEventArgs e)
        {
            string? url = e.Request?.AbsoluteUri;
            if (url == null) return;
            if (IsFileDownload(url) && !_passThrough.Remove(url))
            {
                e.Cancel = true;
                _ = DownloadAsync(url);
                return;
            }
            _current = url;
            ShowAddress(url);
        }

        private async Task DownloadAsync(string url)
        {
            _status.Text = "İndiriliyor…";
            bool ok = false;
            try { ok = await _onDownload(url); } catch { }
            if (ok)
            {
                _status.Text = "✓ İndirildi, pakete kondu";
                return;
            }
            // Launcher indiremedi: tarayıcının kendisi indirsin, dosya İndirilenler'e düşer
            _status.Text = "Tarayıcı indiriyor…";
            _passThrough.Add(url);
            _web.Navigate(new Uri(url));
        }

        private void ShowAddress(string url)
        {
            _address.Text = Uri.TryCreate(url, UriKind.Absolute, out var u) ? u.Host + u.AbsolutePath : url;
        }

        /// <summary>CurseForge'un dosya indirme adresleri (asıl denetim Core'da, bekleyen dosya listesine göre yapılır).</summary>
        internal static bool IsFileDownload(string url) =>
            Uri.TryCreate(url, UriKind.Absolute, out var u) && u.Scheme == Uri.UriSchemeHttps
            && (((u.Host is "www.curseforge.com" or "curseforge.com") && System.Text.RegularExpressions.Regex.IsMatch(u.AbsolutePath, @"^/api/v1/mods/\d+/files/\d+/download/?$"))
                || u.Host.EndsWith(".forgecdn.net", StringComparison.OrdinalIgnoreCase));

        /// <summary>
        /// Gömülü tarayıcı bu bilgisayarda çalışabilir mi. Linux'ta WebKitGTK kitaplığı aranır; Windows'ta WebView2
        /// Windows 10/11 ile gelir (yoksa pencere açılamaz ve dış tarayıcıya dönülür).
        /// </summary>
        public static bool IsAvailable()
        {
            if (OperatingSystem.IsWindows()) return true;
            if (!OperatingSystem.IsLinux()) return false;
            string[] dirs = { "/usr/lib64", "/usr/lib", "/usr/lib/x86_64-linux-gnu", "/lib/x86_64-linux-gnu" };
            return dirs.Any(d => File.Exists(Path.Combine(d, "libwebkit2gtk-4.1.so.0")));
        }

        /// <summary>
        /// Sayfayı launcher'ın tarayıcısında açar. Tarayıcı kurulamazsa (kitaplık yok, motor başlamadı) false döner;
        /// çağıran sayfayı dış tarayıcıda açar.
        /// </summary>
        public static async Task<bool> TryOpenAsync(string title, string url, Func<string, Task<bool>> onDownload)
        {
            if (!IsAvailable()) return false;
            try
            {
                var window = new ManualBrowserWindow(title, url, onDownload);
                var ready = new TaskCompletionSource<bool>();
                window._web.AdapterCreated += (_, _) => ready.TrySetResult(true);
                window._web.ProcessTerminated += (_, _) => ready.TrySetResult(false);
                if (MainWindow.Current is { } owner) window.Show(owner); else window.Show();
                var first = await Task.WhenAny(ready.Task, Task.Delay(TimeSpan.FromSeconds(10)));
                if (first == ready.Task && ready.Task.Result) return true;
                window.Close();
                return false;
            }
            catch
            {
                return false;
            }
        }
    }
}
