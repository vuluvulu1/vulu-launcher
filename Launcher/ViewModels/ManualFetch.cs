using System.Text.Json;
using VuluLauncher.Native;
using VuluLauncher.Views;

namespace VuluLauncher.ViewModels
{
    /// <summary>
    /// Kurulumdan sonra elle indirilecek CurseForge dosyaları: önce launcher'ın küçük tarayıcı penceresinde sırayla
    /// alınır (indirme sayfası açılır, dosya inince doğrulanıp yerine konur, pencere kendiliğinden kapanır). Gömülü
    /// tarayıcı yoksa ya da kullanıcı pencereyi erken kapatırsa kalanlar için her zamanki liste penceresi açılır.
    /// </summary>
    internal static class ManualFetch
    {
        /// <summary>Hepsi yerine konduysa true. <paramref name="progress"/>: (sıra, toplam, dosya adı).</summary>
        public static async Task<bool> RunAsync(MainViewModel main, JsonElement manual, string? instanceId,
            bool closeWhenDone = false, Action<int, int, string>? progress = null)
        {
            if (!manual.Items().Any()) return true;
            if (instanceId != null && await FetchAsync(main, manual, instanceId, progress) is { } left)
            {
                if (!left.Items().Any()) return true;
                manual = left;
            }
            var modal = new ManualDownloadsModal(manual, instanceId) { CloseWhenDone = closeWhenDone };
            await main.ShowAsync(modal);
            return modal.AllPlaced;
        }

        /// <summary>
        /// Yalnız tarayıcı adımı: dosyaları küçük pencerede alır, kalan bekleyenleri döner. Tarayıcı açılamadıysa null
        /// (çağıran liste penceresini gösterir).
        /// </summary>
        public static async Task<JsonElement?> FetchAsync(MainViewModel main, JsonElement manual, string instanceId, Action<int, int, string>? progress = null)
        {
            var items = manual.Items()
                .Select(m => new ManualItem(m.Get("fileId").ToString(), m.Text("title") ?? m.Text("fileName") ?? "", m.Text("url") ?? ""))
                .Where(i => ManualUrl(i.Url))
                .ToList();
            if (items.Count == 0) return null;
            main.Home.AppendLog(items.Count == 1
                ? L.F("{0} CurseForge sayfasından alınıyor (yapımcısı başka uygulamalardan indirilmesine izin vermiyor).", items[0].Title)
                : L.F("{0} dosya CurseForge sayfalarından alınıyor (yapımcıları başka uygulamalardan indirilmelerine izin vermiyor).", items.Count), "accent");
            bool opened;
            try { opened = await ManualBrowserWindow.RunAsync(items, instanceId, progress); }
            catch { opened = false; }
            if (!opened) return null;
            try
            {
                // Son durum: kullanıcı pencereyi erken kapatmış olabilir; İndirilenler'e düşenler de burada yerine konur
                var r = await CoreClient.Instance.Call("cf.manualPlace", new { instanceId });
                var left = r.Get("pending").Clone();
                int placed = items.Count - left.Items().Count(p => items.Any(i => i.FileId == p.Get("fileId").ToString()));
                if (placed > 0) main.Home.AppendLog(L.F("Elle indirilecek {0} dosya yerine kondu.", placed), "ok");
                return left;
            }
            catch { return null; }
        }

        /// <summary>Yalnız CurseForge indirme sayfaları gömülü pencerede açılır.</summary>
        private static bool ManualUrl(string url) =>
            Uri.TryCreate(url, UriKind.Absolute, out var u) && u.Scheme == Uri.UriSchemeHttps && u.Host is "www.curseforge.com" or "curseforge.com";
    }
}
