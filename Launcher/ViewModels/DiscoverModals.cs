using System.Collections.ObjectModel;
using System.Text.Json;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using VuluLauncher.Native;

namespace VuluLauncher.ViewModels
{
    /// <summary>Paketin ayrıntıları: bütün etiketler, değişiklikler ve işlemler. Sonuç "act" ya da "delete".</summary>
    internal sealed partial class PackDetailsModal(PackCard card) : ModalViewModel
    {
        public override double Width => 640;
        public PackCard Card { get; } = card;
        public IReadOnlyList<ChangeEntry> RecentChanges => Card.Changelog.Take(5).ToList();
        public bool HasChanges => Card.Changelog.Count > 0;

        /// <summary>Bütün geçmiş: önce son beşi, istenince hepsi.</summary>
        [ObservableProperty] private bool _showAll;
        public bool CanShowAll => Card.Changelog.Count > 5 && !ShowAll;
        public string ShowAllText => L.F("Bütün geçmiş ({0})", Card.Changelog.Count);
        public IReadOnlyList<ChangeEntry> Changes => ShowAll ? Card.Changelog : RecentChanges;

        partial void OnShowAllChanged(bool value)
        {
            OnPropertyChanged(nameof(Changes));
            OnPropertyChanged(nameof(CanShowAll));
        }

        [RelayCommand] private void ExpandChanges() => ShowAll = true;
        [RelayCommand] private void Act() => Close("act");
        [RelayCommand] private void Delete() => Close("delete");
        [RelayCommand] private void Send() => Close("send");
        [RelayCommand] private void Feedback() => Close("feedback");
        [RelayCommand] private void Access() => Close("access");
    }

    /// <summary>"Güncellensin mi?": son kurulandan bu yana değişenler. Sonuç true ise güncellenir.</summary>
    internal sealed partial class PackUpdateModal(PackCard card, IReadOnlyList<ChangeEntry> changes) : ModalViewModel
    {
        public override double Width => changes.Count > 0 ? 600 : 440;
        public string Title => L.F("{0} güncellensin mi?", card.Name);
        public string Revisions => card.InstalledRevision > 0 ? $"rev {card.InstalledRevision} → rev {card.Revision}" : $"rev {card.Revision}";
        public IReadOnlyList<ChangeEntry> Changes { get; } = changes;

        [RelayCommand] private void Ok() => Close(true);
    }

    /// <summary>Kurulacak sürümün seçimi. Sonuç seçilen sürümün kimliği.</summary>
    /// <summary>Kurulu modpack'in sürümleri: kurulu olan işaretli; seçilen sürümün kimliği döner.</summary>
    internal sealed partial class ModpackVersionModal(string packName) : ModalViewModel
    {
        public override double Width => 640;
        public string Title => L.F("{0} — sürüm değiştir", packName);
        public string Note => "Paketin modları seçtiğin sürümünkilerle değişir; sonradan eklediğin modlar ve dünyalar kalır. Ayarlar (config) önce yedeklenir.";
        public ObservableCollection<ModpackVersionRow> Versions { get; } = new();
        [ObservableProperty] private string? _message = "Sürümler yükleniyor...";
        [ObservableProperty] private bool _isError;

        public async Task LoadAsync(string instanceId)
        {
            try
            {
                var r = await CoreClient.Instance.Call("instances.modpackVersions", new { id = instanceId });
                foreach (var v in r.Items("versions"))
                {
                    string type = v.Text("type") ?? "release";
                    string meta = string.Join(" · ", new[]
                    {
                        string.Join(", ", v.Items("mc").Select(g => g.GetString()).TakeLast(2)),
                        Names.Ago(v.Text("date")),
                    }.Where(s => !string.IsNullOrEmpty(s)));
                    Versions.Add(new ModpackVersionRow(this, v.Text("id") ?? "", v.Text("name") ?? "", type switch { "beta" => "Beta", "alpha" => "Alfa", _ => null },
                        v.Bool("current"), v.Get("available").ValueKind != System.Text.Json.JsonValueKind.False, meta));
                }
                Message = Versions.Count == 0 ? "Sürüm bulunamadı." : null;
            }
            catch (Exception ex) { Message = ex.Message; IsError = true; }
        }
    }

    internal sealed partial class ModpackVersionRow(ModpackVersionModal owner, string id, string name, string? badge, bool current, bool available, string meta) : ObservableObject
    {
        public string Name { get; } = name;
        public string? Badge { get; } = badge;
        public bool HasBadge => Badge != null;
        public bool IsCurrent { get; } = current;
        public bool CanPick => !current && available;
        public string ActionText => current ? "Kurulu" : available ? "Bu sürüme geç" : "İndirilemez";
        public string Meta { get; } = meta;
        [RelayCommand] private void Pick() { if (CanPick) owner.Close(id); }
    }

    internal sealed partial class VersionPickerModal(ContentHit hit) : ModalViewModel
    {
        private static readonly Dictionary<string, string> TypeNames = new() { ["release"] = "Kararlı", ["beta"] = "Beta", ["alpha"] = "Alfa" };

        public override double Width => 640;
        public string Title => L.F("{0} — sürüm seç", hit.Title);
        public ObservableCollection<VersionRow> Versions { get; } = new();
        [ObservableProperty] private string? _message = "Sürümler yükleniyor...";
        [ObservableProperty] private bool _isError;

        public async Task LoadAsync(string command, string instanceId)
        {
            try
            {
                var versions = await CoreClient.Instance.Call(command, new { projectId = hit.Id, instanceId });
                foreach (var v in versions.Items())
                {
                    string type = v.Text("type") ?? "release";
                    var meta = new[]
                    {
                        v.Text("number"),
                        string.Join(", ", v.Items("gameVersions").Select(g => g.GetString()).TakeLast(3)),
                        string.Join(", ", v.Items("loaders").Select(l => Names.Loader(l.GetString()))),
                        Names.Ago(v.Text("published")),
                    }.Where(s => !string.IsNullOrEmpty(s));
                    Versions.Add(new VersionRow(this, v.Text("id") ?? "", v.Text("name") is { Length: > 0 } n ? n : v.Text("number") ?? "",
                        type == "release" ? null : TypeNames.GetValueOrDefault(type, type), v.Bool("manualOnly"), string.Join(" · ", meta)));
                }
                Message = Versions.Count == 0 ? "Uyumlu sürüm bulunamadı." : null;
            }
            catch (Exception ex)
            {
                Message = "Sürümler alınamadı: " + ex.Message;
                IsError = true;
            }
        }
    }

    internal sealed partial class VersionRow(VersionPickerModal owner, string id, string name, string? badge, bool manualOnly, string meta)
    {
        public string Name { get; } = name;
        public string? Badge { get; } = badge;
        public bool HasBadge => Badge != null;
        public bool ManualOnly { get; } = manualOnly;
        public string Meta { get; } = meta;

        [RelayCommand] private void Pick() => owner.Close(id);
    }

    /// <summary>"Nereye kurulsun?": uyumlu instance'lar önce. Sonuç seçilen instance kimliği.</summary>
    internal sealed partial class TargetPickerModal : ModalViewModel
    {
        public TargetPickerModal(ContentHit hit, IReadOnlyList<InstanceItem> customs)
        {
            Title = L.F("{0} nereye kurulsun?", hit.Title);
            foreach (var row in customs.Select(i => new TargetRow(this, i, Problem(hit, i))).OrderBy(r => r.Problem != null ? 1 : 0))
                Rows.Add(row);
        }

        public string Title { get; }
        public ObservableCollection<TargetRow> Rows { get; } = new();
        public bool IsEmpty => Rows.Count == 0;

        /// <summary>İçerik bu instance'a uymuyorsa nedeni; uyuyorsa null.</summary>
        private static string? Problem(ContentHit hit, InstanceItem instance)
        {
            if (hit.GameVersions.Count > 0 && !hit.GameVersions.Contains(instance.McVersion)) return $"Minecraft {instance.McVersion} desteklenmiyor";
            if (hit.Type != "mod") return null;
            if (instance.Loader == "vanilla") return "Vanilla'ya mod kurulamaz";
            bool fits = hit.Loaders.Contains(instance.Loader) || (instance.Loader == "quilt" && hit.Loaders.Contains("fabric"));
            return fits ? null : $"{Names.Loader(instance.Loader)} desteklenmiyor";
        }
    }

    internal sealed partial class TargetRow(TargetPickerModal owner, InstanceItem instance, string? problem)
    {
        public string Name { get; } = instance.Name;
        public string? Problem { get; } = problem;
        public bool Fits => Problem == null;
        public string Meta => Problem ?? instance.Subtitle;

        [RelayCommand] private void Pick() => owner.Close(instance.Id);
    }

    /// <summary>
    /// Yapımcısı başka uygulamalardan indirmeye izin vermeyen CurseForge dosyaları: kullanıcı CurseForge sayfasından indirir,
    /// launcher İndirilenler klasöründe bulup doğrular ve yerine koyar. CurseForge'un kuralı; launcher bunları kendisi indirmez.
    /// </summary>
    internal sealed partial class ManualDownloadsModal : ModalViewModel
    {
        private readonly string? _instanceId;
        private readonly Avalonia.Threading.DispatcherTimer? _watch;

        public ManualDownloadsModal(JsonElement manual, string? instanceId)
        {
            _instanceId = instanceId;
            foreach (var m in manual.Items())
                Rows.Add(new ManualRow(m.Get("fileId").ToString(), m.Text("title") ?? "", L.F("{0}/ · tam olarak bu dosya: {1}", m.Text("folder"), m.Text("fileName")), m.Text("url") ?? "")
                {
                    Status = instanceId != null ? "İndirilmesi bekleniyor…" : "",
                    OpenInApp = instanceId != null ? OpenInAppAsync : null,
                });
            // İndirilenler klasörü izlenir: inen her dosya kendiliğinden doğrulanıp yerine konur (Prism gibi)
            if (instanceId != null)
            {
                _watch = new Avalonia.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
                _watch.Tick += async (_, _) => { if (!_busy) await CheckCore(quiet: true); };
                _watch.Start();
                _ = Result.ContinueWith(_ => Avalonia.Threading.Dispatcher.UIThread.Post(() => _watch.Stop()));
            }
            Title = Rows.Count == 1 ? L.F("{0} elle indirilmeli", Rows[0].Title) : L.F("{0} dosya elle indirilmeli", Rows.Count);
            Intro = Rows.Count == 1
                ? "Bu modun yapımcısı, modun başka uygulamalardan indirilmesine izin vermiyor. CurseForge sayfasından yazan dosyayı indir; sayfadaki en yeni sürümü değil, tam olarak bu dosyayı."
                : "Bu dosyaların yapımcıları başka uygulamalardan indirilmelerine izin vermiyor. Her birini CurseForge sayfasından indir; sayfadaki en yeni sürümü değil, tam olarak yazan dosyayı.";
        }

        public override double Width => Rows.Count > 1 ? 640 : 480;
        public string Title { get; }
        public string Intro { get; }
        public ObservableCollection<ManualRow> Rows { get; } = new();
        public bool HasInstance => _instanceId != null;
        public string Help => HasInstance
            ? "Dosyaları indirmen yeterli: launcher İndirilenler klasörünü izliyor, inen her dosyanın doğru dosya olduğunu kontrol edip kendiliğinden yerine taşıyor (İndirilenler'de kopyası kalmaz)."
            : "Dosyaları instance klasöründe yazan klasöre koy.";
        public bool HasMany => Rows.Count > 1;

        [ObservableProperty] private string? _note;
        [ObservableProperty] private bool _allPlaced;
        [ObservableProperty] private bool _checking;

        [RelayCommand] private Task Check() => CheckCore(quiet: false);

        /// <summary>
        /// Bütün sayfaları açar: gömülü tarayıcıda sırayla tek pencerede, yoksa dış tarayıcıda her biri ayrı (her sayfa
        /// dosyayı kendiliğinden indirmeye başlar, İndirilenler izlemesi yerine koyar).
        /// </summary>
        [RelayCommand]
        private async Task OpenAll()
        {
            var open = Rows.Where(r => !r.Placed).ToList();
            if (_instanceId != null && await Views.ManualBrowserWindow.RunAsync(open.Select(r => new Views.ManualItem(r.FileId, r.Title, r.Url)).ToList(), _instanceId))
            {
                await CheckCore(quiet: true);
                return;
            }
            foreach (var row in open) await row.OpenExternalAsync();
        }

        /// <summary>Bir tarama sürüyor: zamanlayıcı yenisini başlatmaz (sessiz taramalarda Checking açılmaz).</summary>
        private bool _busy;

        private async Task CheckCore(bool quiet)
        {
            if (_instanceId == null || AllPlaced || _busy) return;
            _busy = true;
            Checking = !quiet;
            try
            {
                var r = await CoreClient.Instance.Call("cf.manualPlace", new { instanceId = _instanceId });
                Apply(r);
            }
            catch (Exception ex) { if (!quiet) Note = ex.Message; }
            finally { Checking = false; _busy = false; }
        }

        /// <summary>Core'un yerleştirme sonucunu satırlara yansıtır (izleme ve gömülü tarayıcı indirmesi aynı yoldan geçer).</summary>
        private void Apply(JsonElement r)
        {
            foreach (var res in r.Items("results"))
            {
                var row = Rows.FirstOrDefault(x => x.FileId == res.Get("fileId").ToString());
                if (row == null) continue;
                string status = res.Text("status") ?? "";
                row.Placed = status == "placed";
                row.Status = status == "placed" ? "✓ Yerine kondu" : status == "problem" ? res.Text("problem") ?? "" : "İndirilmesi bekleniyor…";
                row.IsProblem = status == "problem";
            }
            Note = r.Get("downloads").ValueKind is JsonValueKind.Null or JsonValueKind.Undefined or JsonValueKind.False
                ? "İndirilenler klasörü bulunamadı; dosyaları instance klasöründe yazan klasöre kendin koy." : null;
            AllPlaced = Rows.All(x => x.Placed);
            if (AllPlaced)
            {
                _watch?.Stop();
                Note = null;
                Done = CloseWhenDone ? (Rows.Count == 1 ? "Dosya yerine kondu; oyun açılıyor…" : "Hepsi yerine kondu; oyun açılıyor…")
                    : Rows.Count == 1 ? "Dosya yerine kondu; kapatıp devam edebilirsin." : "Hepsi yerine kondu; kapatıp devam edebilirsin.";
                if (CloseWhenDone) Avalonia.Threading.DispatcherTimer.RunOnce(() => Close(null), TimeSpan.FromMilliseconds(1200));
            }
        }

        /// <summary>
        /// Sayfayı launcher'ın küçük tarayıcı penceresinde açar; dosya inince doğrulanıp yerine konur, pencere kapanır.
        /// Gömülü tarayıcı bu bilgisayarda çalışmıyorsa sayfa dış tarayıcıda açılır ve İndirilenler izlenir.
        /// </summary>
        private async Task OpenInAppAsync(ManualRow row)
        {
            bool opened = await Views.ManualBrowserWindow.RunAsync(new[] { new Views.ManualItem(row.FileId, row.Title, row.Url) }, _instanceId!);
            if (!opened) { await row.OpenExternalAsync(); return; }
            await CheckCore(quiet: true);
        }

        [ObservableProperty] private string? _done;

        /// <summary>Oyun açılışından gelindiyse: hepsi yerine konunca pencere kendiliğinden kapanır, açılış sürer.</summary>
        public bool CloseWhenDone { get; init; }

        [RelayCommand]
        private async Task OpenFolder()
        {
            try { await CoreClient.Instance.Call("files.open", new { target = "instance", id = _instanceId }); }
            catch { /* klasör açılamadı */ }
        }
    }

    internal sealed partial class ManualRow(string fileId, string title, string detail, string url) : ObservableObject
    {
        public string FileId { get; } = fileId;
        public string Title { get; } = title;
        public string Detail { get; } = detail;
        [ObservableProperty] private string _status = "";
        [ObservableProperty] private bool _placed;
        [ObservableProperty] private bool _isProblem;

        public string Url { get; } = url;
        /// <summary>Kurulu bir instance için açılıyorsa launcher'ın kendi tarayıcısı (yoksa dış tarayıcı).</summary>
        public Func<ManualRow, Task>? OpenInApp { get; init; }

        [RelayCommand]
        private Task Open() => OpenInApp != null ? OpenInApp(this) : OpenExternalAsync();

        public async Task OpenExternalAsync()
        {
            try { await CoreClient.Instance.Call("cf.openPage", new { url = Url }); }
            catch { /* tarayıcı açılamadı */ }
        }
    }
}
