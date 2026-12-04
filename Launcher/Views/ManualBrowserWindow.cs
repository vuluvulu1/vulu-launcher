using System.Text.Json;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Markup.Xaml.MarkupExtensions;
using Avalonia.Media;
using Avalonia.Threading;
using VuluLauncher.Native;

namespace VuluLauncher.Views
{
    /// <summary>Elle indirilecek bir CurseForge dosyası: kimliği, adı ve indirme sayfası.</summary>
    internal sealed record ManualItem(string FileId, string Title, string Url);

    /// <summary>
    /// Elle indirilmesi gereken CurseForge dosyaları için launcher'ın küçük tarayıcı penceresi. Dosyalar sırayla tek
    /// pencerede açılır: CurseForge'un indirme sayfası indirmeyi kendisi başlatır (CurseForge'un kuralı: dosya sitesinden
    /// iner), tarayıcı dosya adresine gittiği anda launcher gezinmeyi durdurur, dosyayı indirir, SHA-1'ini doğrular ve
    /// yerine koyar; sonra sıradaki sayfaya geçer, hepsi bitince pencere kendiliğinden kapanır. Pencere görünür kalır:
    /// CurseForge insan doğrulaması isterse kullanıcı onu burada geçer.
    /// Launcher bir dosyayı indiremezse aynı adres tarayıcının kendi indirmesine bırakılır; dosya İndirilenler'e düşer,
    /// birkaç saniyede bir yapılan tarama onu bulur. Linux'ta WebKitGTK (webkit2gtk-4.1), Windows'ta WebView2 gerekir.
    /// </summary>
    internal sealed class ManualBrowserWindow : Window
    {
        private readonly NativeWebView _web;
        private readonly IReadOnlyList<ManualItem> _items;
        private readonly string _instanceId;
        private readonly Action<int, int, string>? _progress;
        private readonly TextBlock _name = new() { FontWeight = FontWeight.SemiBold, FontSize = 14, TextTrimming = TextTrimming.CharacterEllipsis };
        private readonly TextBlock _count = new() { VerticalAlignment = VerticalAlignment.Center, Opacity = 0.7 };
        private readonly TextBlock _status = new() { FontSize = 12, TextWrapping = TextWrapping.Wrap, Opacity = 0.8 };
        private readonly ProgressBar _bar = new() { Height = 3, MinHeight = 3, Minimum = 0, Maximum = 1, CornerRadius = new CornerRadius(0) };
        private readonly DispatcherTimer _scan = new() { Interval = TimeSpan.FromSeconds(2) };
        private readonly TaskCompletionSource _finished = new(TaskCreationOptions.RunContinuationsAsynchronously);
        /// <summary>Launcher'ın indiremediği, tarayıcının kendisine bırakılan adresler (bir kez geçer).</summary>
        private readonly HashSet<string> _passThrough = new();
        /// <summary>Yerine konan (ya da kullanıcının atladığı) dosyalar.</summary>
        private readonly HashSet<string> _done = new();
        private int _index = -1;
        private bool _busy, _advancing;
        private string _current;

        private ManualBrowserWindow(IReadOnlyList<ManualItem> items, string instanceId, Action<int, int, string>? progress)
        {
            _items = items;
            _instanceId = instanceId;
            _progress = progress;
            _current = items[0].Url;
            Title = "CurseForge'dan alınıyor · vulu";
            Width = 600;
            Height = 500;
            MinWidth = 420;
            MinHeight = 360;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            this[!BackgroundProperty] = new DynamicResourceExtension("Bg");
            _bar[!ProgressBar.ForegroundProperty] = new DynamicResourceExtension("Accent");
            _bar.Background = Brushes.Transparent;

            _web = new NativeWebView { Source = new Uri(_current) };
            _web.NavigationStarted += OnNavigationStarted;
            // Yeni sekme açmak isteyen bağlantılar aynı pencerede açılır
            _web.NewWindowRequested += (_, e) => { e.Handled = true; if (e.Request != null) _web.Navigate(e.Request); };

            var skip = new Button { Content = "Atla", Padding = new Thickness(10, 3), FontSize = 12 };
            skip.Click += (_, _) => { if (_index >= 0 && _index < _items.Count) { _done.Add(_items[_index].FileId); Next(); } };
            var external = new Button { Content = "Tarayıcıda aç", Padding = new Thickness(10, 3), FontSize = 12 };
            external.Click += (_, _) => { try { CoreClient.Instance.Call("cf.openPage", new { url = _current }).ContinueWith(_ => { }); } catch { } };

            var head = new Grid { ColumnDefinitions = new ColumnDefinitions("*,Auto,Auto,Auto"), ColumnSpacing = 8 };
            head.Children.Add(_name);
            Grid.SetColumn(_count, 1); head.Children.Add(_count);
            Grid.SetColumn(skip, 2); head.Children.Add(skip);
            Grid.SetColumn(external, 3); head.Children.Add(external);

            var top = new StackPanel { Spacing = 2, Margin = new Thickness(12, 8, 12, 8) };
            top.Children.Add(head);
            top.Children.Add(_status);

            var header = new StackPanel();
            header.Children.Add(top);
            header.Children.Add(_bar);

            var root = new DockPanel();
            DockPanel.SetDock(header, Dock.Top);
            root.Children.Add(header);
            root.Children.Add(_web);
            Content = root;

            // İndirilenler'e düşen (ya da tarayıcının kendisine bırakılan) dosyalar da yerine konsun
            _scan.Tick += async (_, _) => await ScanAsync();
            Closed += (_, _) => { _scan.Stop(); _finished.TrySetResult(); };
        }

        /// <summary>Sıradaki (yerine konmamış) dosyanın sayfasına geçer; kalmadıysa pencere kapanır.</summary>
        private void Next()
        {
            do _index++; while (_index < _items.Count && _done.Contains(_items[_index].FileId));
            if (_index >= _items.Count)
            {
                _bar.Value = 1;
                _status.Text = _items.Count == 1 ? "✓ Dosya yerine kondu." : "✓ Hepsi yerine kondu.";
                DispatcherTimer.RunOnce(() => Close(), TimeSpan.FromMilliseconds(600));
                return;
            }
            var item = _items[_index];
            _name.Text = item.Title;
            _count.Text = _items.Count > 1 ? L.F("{0}/{1}", _index + 1, _items.Count) : "";
            _count.IsVisible = _items.Count > 1;
            _status.Text = "İndirme birkaç saniye içinde kendiliğinden başlar. Doğrulama kutusu çıkarsa işaretle.";
            _status.ClearValue(TextBlock.ForegroundProperty);
            _bar.Value = (double)_index / _items.Count;
            _progress?.Invoke(_index, _items.Count, item.Title);
            _current = item.Url;
            if (_index > 0 || _web.Source?.AbsoluteUri != item.Url) _web.Navigate(new Uri(item.Url));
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
            if (!IsFileDownload(url)) _current = url;
        }

        private async Task DownloadAsync(string url)
        {
            _status.Text = "İndiriliyor, doğrulanıyor…";
            _busy = true;
            try
            {
                var r = await CoreClient.Instance.Call("cf.manualFetch", new { instanceId = _instanceId, url });
                Apply(r);
                return;
            }
            catch { /* launcher indiremedi: tarayıcıya bırakılır */ }
            finally { _busy = false; }
            _status.Text = "Tarayıcı indiriyor…";
            _passThrough.Add(url);
            _web.Navigate(new Uri(url));
        }

        /// <summary>İndirilenler'i ve launcher'ın kendi klasörünü tarar (dosya oraya inmiş olabilir).</summary>
        private async Task ScanAsync()
        {
            if (_busy || _advancing || _index < 0 || _index >= _items.Count) return;
            _busy = true;
            try { Apply(await CoreClient.Instance.Call("cf.manualPlace", new { instanceId = _instanceId })); }
            catch { /* bir sonraki turda */ }
            finally { _busy = false; }
        }

        /// <summary>Core'un yerleştirme sonucu: bekleyen listede kalmayan dosyalar yerine konmuştur.</summary>
        private void Apply(JsonElement r)
        {
            var pending = r.Items("pending").Select(p => p.Get("fileId").ToString()).ToHashSet();
            foreach (var item in _items.Where(i => !pending.Contains(i.FileId))) _done.Add(item.FileId);
            if (_index < 0 || _index >= _items.Count || _advancing) return;
            var current = _items[_index];
            if (_done.Contains(current.FileId))
            {
                _status.Text = "✓ İndirildi, doğrulandı ve pakete kondu.";
                _bar.Value = (double)(_index + 1) / _items.Count;
                _advancing = true;
                DispatcherTimer.RunOnce(() => { _advancing = false; Next(); }, TimeSpan.FromMilliseconds(700));
                return;
            }
            var mine = r.Items("results").FirstOrDefault(x => x.Get("fileId").ToString() == current.FileId);
            if (mine.ValueKind == JsonValueKind.Object && mine.Text("status") == "problem")
            {
                _status.Text = mine.Text("problem") ?? "Dosya doğrulanamadı.";
                _status[!TextBlock.ForegroundProperty] = new DynamicResourceExtension("Error");
            }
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
        /// Dosyaları sırayla launcher'ın tarayıcısında alır; pencere kapanınca (hepsi bitince kendiliğinden ya da kullanıcı
        /// kapatınca) döner. Tarayıcı kurulamazsa (kitaplık yok, motor başlamadı) false döner; çağıran listeyi gösterir.
        /// <paramref name="progress"/>: (sıra, toplam, dosya adı) — kurulum ekranındaki ilerleme için.
        /// </summary>
        public static async Task<bool> RunAsync(IReadOnlyList<ManualItem> items, string instanceId, Action<int, int, string>? progress = null)
        {
            if (items.Count == 0) return true;
            if (!IsAvailable()) return false;
            ManualBrowserWindow window;
            try
            {
                window = new ManualBrowserWindow(items, instanceId, progress);
                var ready = new TaskCompletionSource<bool>();
                window._web.AdapterCreated += (_, _) => ready.TrySetResult(true);
                window._web.ProcessTerminated += (_, _) => ready.TrySetResult(false);
                if (MainWindow.Current is { } owner) window.Show(owner); else window.Show();
                var first = await Task.WhenAny(ready.Task, Task.Delay(TimeSpan.FromSeconds(10)));
                if (first != ready.Task || !ready.Task.Result)
                {
                    window.Close();
                    return false;
                }
            }
            catch
            {
                return false;
            }
            window.Next();
            window._scan.Start();
            await window._finished.Task;
            return true;
        }
    }
}
