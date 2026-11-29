using Avalonia.Media.Imaging;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;

namespace VuluLauncher.ViewModels
{
    /// <summary>
    /// Sohbetteki resmin büyük hâli, launcher'ın içinde. Resim yalnızca bellekte; "Kaydet" ile istenirse
    /// Resimler\vulu Launcher klasörüne yazılır.
    /// </summary>
    internal sealed partial class DmImageModal : ModalViewModel
    {
        private readonly MainViewModel _main;
        private readonly byte[] _bytes;
        private readonly string _extension;

        public DmImageModal(MainViewModel main, byte[] bytes, string? mime, string peer, DateTime at)
        {
            _main = main;
            _bytes = bytes;
            _extension = mime switch { "image/png" => ".png", "image/webp" => ".webp", "image/gif" => ".gif", _ => ".jpg" };
            Caption = peer.Length > 0 ? $"{peer} · {at:d MMMM HH:mm}" : at.ToString("d MMMM HH:mm");
            _ = LoadAsync();
        }

        public override double Width => 1000;
        public string Caption { get; }
        [ObservableProperty] private Bitmap? _image;

        private async Task LoadAsync()
        {
            try
            {
                Image = await Task.Run(() =>
                {
                    using var stream = new MemoryStream(_bytes);
                    return Bitmap.DecodeToWidth(stream, 2000);
                });
            }
            catch { /* çözülemezse boş kalır */ }
        }

        [RelayCommand]
        private async Task Save()
        {
            try
            {
                string dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "vulu Launcher");
                Directory.CreateDirectory(dir);
                string path = Path.Combine(dir, $"sohbet-{DateTime.Now:yyyy-MM-dd_HH-mm-ss}{_extension}");
                await File.WriteAllBytesAsync(path, _bytes);
                _main.ShowToast("Kaydedildi", "Resimler\\vulu Launcher klasörüne kaydedildi.");
            }
            catch (Exception ex) { await _main.AlertAsync("Kaydedilemedi", ex.Message); }
        }
    }
}
