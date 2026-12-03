using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Platform.Storage;
using Avalonia.Threading;
using VuluLauncher.Native;
using VuluLauncher.ViewModels;
using VuluLauncher.Views;

namespace VuluLauncher
{
    /// <summary>
    /// Masaüstü (Windows ve Linux): Avalonia penceresi, bildirim alanı simgesi, şifreli saklama ve dosya yöneticisi.
    /// Windows'ta Win32/DPAPI/Gezgin; Linux'ta freedesktop karşılıkları (Services/LinuxDesktop, Services/LinuxTray).
    /// </summary>
    internal sealed class DesktopHost : IPlatformHost, IDisposable
    {
        private static readonly bool IsWindows = OperatingSystem.IsWindows();
        private readonly ClassicDesktopStyleApplicationLifetime _lifetime;
        private readonly TrayNotifier _tray = new(Path.Combine(AppContext.BaseDirectory, "logo.ico"));
        private readonly LinuxTray? _linuxTray = OperatingSystem.IsWindows() ? null : new LinuxTray();
        private Views.DesktopToastWindow? _toasts;
        private event Action<string?>? ToastClicked;

        private MainWindow? _window;
        private MainViewModel? _viewModel;
        // Pencere durumu başka iş parçacıklarından da okunur (Core'un arka plan denetimleri)
        private volatile bool _visible, _active;
        private IntPtr _hwnd;
        private int _exitRequested;
        // Bildirim alanındayken beş dakikada bir bellek boşaltılır
        private DispatcherTimer? _trimTimer;

        public DesktopHost(ClassicDesktopStyleApplicationLifetime lifetime)
        {
            _lifetime = lifetime;
            _tray.IconClicked += BringToFront;
            _tray.ExitRequested += Exit;
            if (_linuxTray != null)
            {
                _linuxTray.IconClicked += BringToFront;
                _linuxTray.ExitRequested += Exit;
            }
        }

        private void ShowTrayIcon()
        {
            if (_linuxTray != null) _linuxTray.ShowIcon();
            else _tray.ShowIcon();
        }

        /// <summary>
        /// Pencere görünür oldu (true) ya da bildirim alanına gizlendi (false). Discord durumu buna uyar: launcher
        /// simge durumundayken (bilgisayar açılışında da) Discord'da görünmez.
        /// </summary>
        public event Action<bool>? WindowVisibilityChanged;

        /// <summary>Bildirime (Windows bildirimi ya da sağ alttaki kart) tıklanınca; LauncherApp oluşturulunca bağlanır.</summary>
        public event Action<string?>? NotificationClicked
        {
            add { _tray.Clicked += value; ToastClicked += value; if (_linuxTray != null) _linuxTray.Clicked += value; }
            remove { _tray.Clicked -= value; ToastClicked -= value; if (_linuxTray != null) _linuxTray.Clicked -= value; }
        }

        /// <summary>
        /// Pencereyi kurar (arayüz iş parçacığında, ileti döngüsünden önce). Bilgisayar açılışında pencere gösterilmez:
        /// bildirim alanında beklenir, simgeye tıklanınca açılır.
        /// </summary>
        public void Start(bool startInTray)
        {
            _viewModel = new MainViewModel();
#if DEBUG
            PerfProbe.Mark("görünüm modeli");
#endif
            _window = new MainWindow { DataContext = _viewModel };
#if DEBUG
            PerfProbe.Mark("pencere nesnesi");
#endif
            Program.ScreenSource = _window;
            ApplyLayout(AppSettings.Current.WindowSize);
            _window.Opened += (_, _) =>
            {
                _hwnd = IsWindows ? _window.TryGetPlatformHandle()?.Handle ?? IntPtr.Zero : IntPtr.Zero;
                RoundCorners(_hwnd);
                UpdateTaskbarProgress();
            };
            // Görev çubuğu simgesinde indirme ilerlemesi (launcher arkadayken de görünsün)
            _viewModel.Downloads.PropertyChanged += (_, e) =>
            {
                if (e.PropertyName is nameof(DownloadsViewModel.Percent) or nameof(DownloadsViewModel.Running) or nameof(DownloadsViewModel.Paused)
                    or nameof(DownloadsViewModel.Indeterminate) or nameof(DownloadsViewModel.FailedState) or nameof(DownloadsViewModel.Visible))
                    UpdateTaskbarProgress();
            };
            // Simge durumuna küçültülünce (oyun açılınca küçült ayarı dahil) bildirim alanındaki gibi verimlilik modu ve
            // bellek geri verme; pencere geri gelince normale döner
            _window.PropertyChanged += (_, e) =>
            {
                if (e.Property != Window.WindowStateProperty) return;
                bool minimized = _window.WindowState == WindowState.Minimized;
                if (minimized == _minimizedEco) return;
                _minimizedEco = minimized;
                if (minimized) { Efficiency.Enter(); StartTrimTimer(); }
                else if (_visible) { _trimTimer?.Stop(); Efficiency.Leave(); }
            };
            _window.Activated += (_, _) => { _active = true; _backgroundTrim?.Stop(); };
            _window.Deactivated += (_, _) =>
            {
                _active = false;
                // Pencere 2 dakikadan uzun arkada kalırsa (ör. oyun öndeyken) bellek toparlanıp Windows'a geri verilir,
                // arkada kaldığı sürece 5 dakikada bir yinelenir. Launcher'a dönünce gereken sayfalar geri yüklenir.
                _backgroundTrim ??= new DispatcherTimer(TimeSpan.FromMinutes(2), DispatcherPriority.Background, (_, _) =>
                {
                    if (_active) { _backgroundTrim!.Stop(); return; }
                    _backgroundTrim!.Interval = TimeSpan.FromMinutes(5);
                    Efficiency.Compact();
                });
                _backgroundTrim.Interval = TimeSpan.FromMinutes(2);
                _backgroundTrim.Start();
            };
            // Alt+F4 ya da görev çubuğundan kapatma, kapat düğmesiyle aynı yoldan gider (ayara göre bildirim alanı)
            _window.Closing += (_, e) =>
            {
                if (Volatile.Read(ref _exitRequested) == 1) return;
                e.Cancel = true;
                CoreClient.Instance.Send("window.close");
            };
            _ = _viewModel.StartAsync();

            if (startInTray)
            {
                ShowTrayIcon();
                // Sağ altta kısa bir kart: launcher'ın arka planda çalıştığı belli olsun; tıklanınca pencere açılır
                Notify("vulu Launcher çalışıyor", "Simge durumunda başladı; mesajlar ve bildirimler gelecek. Açmak için tıkla.", null);
                EnterTray();
            }
            else
            {
                _window.Show();
                _visible = true;
                WindowVisibilityChanged?.Invoke(true);
            }
        }

        private void UpdateTaskbarProgress()
        {
            if (_viewModel?.Downloads is not { } d) return;
            var state = !d.Visible || d.Done ? TaskbarProgress.State.None
                : d.FailedState ? TaskbarProgress.State.Error
                : d.Paused ? TaskbarProgress.State.Paused
                : d.Indeterminate ? TaskbarProgress.State.Indeterminate
                : TaskbarProgress.State.Normal;
            TaskbarProgress.Set(_hwnd, state, d.Percent);
        }

        private void EnterTray()
        {
            WindowVisibilityChanged?.Invoke(false);
            Efficiency.Enter();
            StartTrimTimer();
        }

        private bool _minimizedEco;
        private DispatcherTimer? _backgroundTrim;

        private void StartTrimTimer()
        {
            _trimTimer ??= new DispatcherTimer(TimeSpan.FromMinutes(5), DispatcherPriority.Background, (_, _) => Efficiency.Trim());
            _trimTimer.Start();
        }

        private void LeaveTray()
        {
            WindowVisibilityChanged?.Invoke(true);
            if (_minimizedEco) return;   // pencere küçültülmüş hâlde geri geldiyse verimlilik modu sürer
            _trimTimer?.Stop();
            Efficiency.Leave();
        }

        public string Platform => IsWindows ? "windows" : "linux";
        public bool CanLaunchGame => true;
        // Linux'ta yalnızca kurulum programıyla kurulmuş kopya (yanında install.json) güncellenir; elle derlenip açılan
        // geliştirme kopyası git pull + derleme ile güncellenir
        public bool CanSelfUpdate => IsWindows || File.Exists(Path.Combine(AppContext.BaseDirectory, VuluShared.Releases.InstallFileName));
        public bool IsDesktop => true;

        public void SendToUi(string json) => CoreClient.Instance.Receive(json);

        public bool IsForeground => _visible && _active;
        public bool IsWindowOpen => _visible;

        public void BringToFront() => Dispatcher.UIThread.Post(() =>
        {
            if (_window == null) return;
            if (!_visible) { LeaveTray(); _window.Show(); _visible = true; }
            if (_window.WindowState == WindowState.Minimized) _window.WindowState = WindowState.Normal;
            _window.Activate();
            if (IsWindows && _hwnd != IntPtr.Zero) TrayNotifier.BringToFront(_hwnd);
        });

        public void Minimize() => Dispatcher.UIThread.Post(() => { if (_window != null) _window.WindowState = WindowState.Minimized; });

        public (int Width, int Height)? ScreenWorkArea => Program.WorkArea();

        public bool CanHideToTray => true;

        /// <summary>Pencere gizlenir, bildirim alanında simge kalır; simgeye ya da bildirime tıklanınca geri gelir.</summary>
        public void HideToTray() => Dispatcher.UIThread.Post(() =>
        {
            if (_window == null || !_visible) return;
            ShowTrayIcon();
            _window.Hide();
            _visible = false;
            _active = false;
            EnterTray();
        });

        /// <summary>Yeni kopyayı açar (bu süreç kapanınca kilidi alır) ve bu kopyayı kapatır.</summary>
        public void Restart()
        {
            if (Environment.ProcessPath is not { } exe) return;
            try
            {
                var start = new System.Diagnostics.ProcessStartInfo(exe) { UseShellExecute = false };
                start.ArgumentList.Add("--from-updater");
                start.ArgumentList.Add("--wait-pid");
                start.ArgumentList.Add(Environment.ProcessId.ToString());
                System.Diagnostics.Process.Start(start);
            }
            catch (Exception ex) { LogFile.Write("[yeniden başlat] " + ex.Message); return; }
            Exit();
        }

        /// <summary>Launcher'ı tamamen kapatır (simgenin "Çıkış"ı ya da ayarda kapat tuşu "Kapat" ise).</summary>
        private void Exit()
        {
            Interlocked.Exchange(ref _exitRequested, 1);
            Dispatcher.UIThread.Post(() =>
            {
                _window?.Close();
                _lifetime.Shutdown();
            });
        }

        private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run", RunValue = "vulu Launcher";

        /// <summary>Kullanıcının başlangıç programlarına (HKCU\...\Run) "--tray" ile eklenir ya da çıkarılır.</summary>
        public void SetStartWithSystem(bool enabled)
        {
            // Geliştirme derlemesi başlangıç kaydını değiştirmez (kayıt dağıtılan launcher'ı göstermeli)
#if !DEBUG
            if (!IsWindows)
            {
                if (Environment.ProcessPath is { } path) LinuxDesktop.SetStartWithSystem(enabled, path);
                return;
            }
            try
            {
                using var key = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(RunKey, writable: true);
                if (enabled && Environment.ProcessPath is { } exe)
                    key.SetValue(RunValue, $"\"{exe}\" --tray");
                else if (key.GetValue(RunValue) != null)
                    key.DeleteValue(RunValue, throwOnMissingValue: false);
            }
            catch { /* kayıt yazılamazsa launcher yine çalışır */ }
#endif
        }

        public void ApplyWindowSize(string size) => Dispatcher.UIThread.Post(() => ApplyLayout(size));

        private void ApplyLayout(string size)
        {
            if (_window == null) return;
            var (width, height, scale) = Program.WindowLayoutDip(size);
            _window.ApplyLayout(width, height, scale);
            if (_visible && _window.Screens.ScreenFromWindow(_window) is { } screen)
            {
                var area = screen.WorkingArea;
                double dpi = screen.Scaling;
                _window.Position = new PixelPoint(area.X + (int)((area.Width - width * dpi) / 2), area.Y + (int)((area.Height - height * dpi) / 2));
            }
        }

        public void Close() => Exit();

        /// <summary>
        /// Bildirimler launcher öndeyken de masaüstünde, bütün uygulamaların üstünde çıkar (Steam'deki gibi).
        /// </summary>
        public bool NotifiesOnDesktop => true;

        /// <summary>
        /// Masaüstünde sağ altta kart (Views/DesktopToastWindow). Tam ekran oyunun üstünde de görünür (odağı çalmaz,
        /// oyunu küçültmez); Windows bildirimi tam ekranda gizlendiği için ona düşülmez.
        /// </summary>
        public void Notify(string title, string body, string? tag) => Notify(title, body, tag, null);

        public void Notify(string title, string body, string? tag, string? imagePath)
        {
            if (_linuxTray != null) { _linuxTray.Notify(title, body, tag, imagePath); return; }
            NotifyWindows(title, body, tag, imagePath);
        }

        private void NotifyWindows(string title, string body, string? tag, string? imagePath) => Dispatcher.UIThread.Post(() =>
        {
            try
            {
                _toasts ??= new Views.DesktopToastWindow(new ViewModels.ToastStack(clicked => ToastClicked?.Invoke(clicked)));
                _toasts.Add(title, body, tag, imagePath);
            }
            catch (Exception ex) { LogFile.Write("[bildirim] gösterilemedi: " + ex.Message); }
        });

        // Pencere sürükleme native başlık çubuğunda yapılır (MainWindow)
        public void BeginWindowDrag() { }
        public void MoveWindowDrag() { }

        public async Task<string?> PickFileAsync(string title, string filterName, string[] extensions)
        {
            return await Dispatcher.UIThread.InvokeAsync(async () =>
            {
                if (_window == null) return null;
                var files = await _window.StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
                {
                    Title = title,
                    AllowMultiple = false,
                    // Süzgeç yoksa (Linux'ta bin/java gibi uzantısız dosya) her dosya gösterilir
                    FileTypeFilter = extensions.Length == 0 ? null
                        : new[] { new FilePickerFileType(filterName) { Patterns = extensions.Select(e => "*." + e.TrimStart('.', '*')).ToArray() } },
                });
                return files.Count > 0 ? files[0].TryGetLocalPath() : null;
            });
        }

        public void OpenUrl(string url)
        {
            if (!IsWindows) { LinuxDesktop.Open(url); return; }
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }
        public string FileUrl(string path) => new Uri(path).AbsoluteUri;
        public void OpenFile(string path)
        {
            if (!IsWindows) { LinuxDesktop.Open(path); return; }
            Process.Start(new ProcessStartInfo(path) { UseShellExecute = true });
        }

        public void ShowInFolder(string path, bool selectFile)
        {
            if (!IsWindows) { LinuxDesktop.ShowInFolder(path, selectFile); return; }
            var start = new ProcessStartInfo("explorer.exe");
            if (selectFile) start.ArgumentList.Add("/select,");
            start.ArgumentList.Add(path);
            Process.Start(start);
        }

        public bool CopyFileToClipboard(string path) => IsWindows ? FileClipboard.SetFiles(new[] { path }) : LinuxDesktop.CopyFileToClipboard(path);
        public bool MoveToTrash(string path) => IsWindows ? FileClipboard.Recycle(path) : LinuxDesktop.MoveToTrash(path);

        public string PicturesDirectory => IsWindows ? Environment.GetFolderPath(Environment.SpecialFolder.MyPictures) : LinuxDesktop.UserDir("PICTURES", "Pictures");
        /// <summary>Kullanıcının İndirilenler klasörü; başka bir yere taşınmışsa da doğru yeri verir.</summary>
        public string DownloadsDirectory
        {
            get
            {
                if (!IsWindows) return LinuxDesktop.UserDir("DOWNLOAD", "Downloads");
                try
                {
                    if (SHGetKnownFolderPath(FolderDownloads, 0, IntPtr.Zero, out var pointer) == 0)
                    {
                        try { if (Marshal.PtrToStringUni(pointer) is { Length: > 0 } path) return path; }
                        finally { Marshal.FreeCoTaskMem(pointer); }
                    }
                }
                catch { }
                return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
            }
        }

        private static readonly Guid FolderDownloads = new("374DE290-123F-4565-9164-39C4925E467B");

        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        private static extern int SHGetKnownFolderPath([MarshalAs(UnmanagedType.LPStruct)] Guid id, uint flags, IntPtr token, out IntPtr path);

        public byte[] Protect(byte[] data) => IsWindows ? ProtectedData.Protect(data, null, DataProtectionScope.CurrentUser) : LinuxDesktop.Protect(data);
        public byte[] Unprotect(byte[] data) => IsWindows ? ProtectedData.Unprotect(data, null, DataProtectionScope.CurrentUser) : LinuxDesktop.Unprotect(data);

        public string CreateShortcut(string name, string arguments, string description, string? iconPath)
        {
            string target = Environment.ProcessPath ?? Path.Combine(AppPaths.Base, VuluShared.Releases.LauncherExeName);
            if (!IsWindows) return LinuxDesktop.CreateShortcut(name, target, arguments, description, iconPath);
            string path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), name + ".lnk");
            VuluShared.InstallInfo.CreateShortcut(path, target, description, arguments, iconPath);
            return path;
        }

        /// <summary>Updater'ı açar ve launcher'ı kapatır; Updater kapanmayı bekleyip kurar ve launcher'ı yeniden açar.</summary>
        public void StartLauncherUpdate()
        {
            // Linux'ta oyun dosyaları (AppPaths.Base) program klasöründe değil: Updater launcher'ın yanındadır
            string programDir = IsWindows ? AppPaths.Base : AppContext.BaseDirectory;
            string updaterPath = Path.Combine(programDir, VuluShared.Releases.UpdaterExeName);
            if (!File.Exists(updaterPath))
                throw new FileNotFoundException(VuluShared.Releases.UpdaterExeName + " bulunamadı.");

            var startInfo = new ProcessStartInfo(updaterPath) { UseShellExecute = false, WorkingDirectory = programDir };
            startInfo.ArgumentList.Add("--wait-pid");
            startInfo.ArgumentList.Add(Environment.ProcessId.ToString());

            Process.Start(startInfo);
            Exit();
        }

        // Windows'u Updater günceller (StartLauncherUpdate); paket kurdurma yalnızca Android'de
        public Task<PackageInstallResult> InstallPackageAsync(string path) => throw new NotSupportedException();
        public void OpenInstallPermissionSettings() { }
        public bool IsMeteredConnection => false;
        public IGameRunner? GameRunner => null;   // oyun java.exe süreci olarak açılır (GameLauncher)

        public void Dispose()
        {
            _tray.Dispose();
            _linuxTray?.Dispose();
        }

        /// <summary>Windows 11'de çerçevesiz pencerenin köşelerini yuvarlatır; eski sürümlerde etkisizdir.</summary>
        private static void RoundCorners(IntPtr hwnd)
        {
            if (hwnd == IntPtr.Zero || !OperatingSystem.IsWindows()) return;
            try
            {
                int preference = 2; // DWMWCP_ROUND
                _ = DwmSetWindowAttribute(hwnd, 33 /* DWMWA_WINDOW_CORNER_PREFERENCE */, ref preference, sizeof(int));
            }
            catch { }
        }

        [DllImport("dwmapi.dll")] private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);
    }
}
