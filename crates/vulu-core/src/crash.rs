//! Çökme yardımcısı: oyun kapandıktan sonra çökme raporu, `logs/latest.log` ve oyun çıktısı bilinen hata kalıplarına göre
//! sade bir bulguya çevrilir. Yalnız okur; okunan miktar sınırlıdır. Kalıplar C# `CrashAnalyzer`'dan olduğu gibidir
//! (Rust `regex` geri başvuru/ileri bakış bilmediğinden bunlar kodda denetlenir).

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use regex::Regex;

const READ_MAX: u64 = 768 * 1024;
const ID: &str = r"[a-z0-9_.\-]{1,64}";
/// Oyunun kendisi ya da yükleyici: suçlu mod sayılmaz.
const NOT_MODS: &[&str] = &["minecraft", "neoforge", "forge", "fml", "java.base", "fabricloader", "mixin", "mixinextras", "loader", "javafml"];
/// Yığın izinde mod sayılmayan paketler.
const NOT_MOD_PACKAGES: &[&str] = &[
    "net.minecraft.", "com.mojang.", "java.", "javax.", "jdk.", "sun.", "org.spongepowered.", "net.fabricmc.", "org.quiltmc.",
    "net.neoforged.", "net.minecraftforge.", "cpw.mods.", "org.lwjgl.", "io.netty.", "com.google.", "it.unimi.", "org.apache.",
    "org.slf4j.", "org.objectweb.", "com.llamalad7.", "kotlin.", "org.joml.", "oshi.",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Missing,
    Mismatch,
    Mixin,
    ModError,
    Java,
    RamStart,
    RamHeap,
    Duplicate,
    Driver,
    Unknown,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Missing => "missing",
            Kind::Mismatch => "mismatch",
            Kind::Mixin => "mixin",
            Kind::ModError => "modError",
            Kind::Java => "java",
            Kind::RamStart => "ram-start",
            Kind::RamHeap => "ram-heap",
            Kind::Duplicate => "duplicate",
            Kind::Driver => "driver",
            Kind::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub fix: String,
    /// Bulguyla ilgili mod kimlikleri (eksikler ya da suçlu mod), en çok 12.
    pub mod_ids: Vec<String>,
}

/// Oyunun çıkışı hakkında bilinenler.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExitFacts {
    pub code: Option<i32>,
    /// Oyun klasörüne bu çalıştırmada `hs_err_pid*.log` yazıldı (Java'nın kendisi çöktü).
    pub jvm_crashed: bool,
}

/// Bir sınıf adını (com.ornek.mod.Sinif) içeren modun kimliği.
pub type ClassOwner<'a> = &'a dyn Fn(&str) -> Option<String>;

fn re(cell: &'static OnceLock<Regex>, pat: impl FnOnce() -> String) -> &'static Regex {
    cell.get_or_init(|| Regex::new(&pat()).expect("regex"))
}

fn is_not_mod(id: &str) -> bool {
    NOT_MODS.iter().any(|n| n.eq_ignore_ascii_case(id))
}

fn push_unique(v: &mut Vec<String>, s: &str) {
    if !v.iter().any(|x| x.eq_ignore_ascii_case(s)) {
        v.push(s.to_string());
    }
}

fn add(found: &mut Vec<Finding>, kind: Kind, title: String, detail: String, fix: &str, ids: Vec<String>) {
    if found.iter().any(|f| f.kind == kind) {
        return;
    }
    let mut mod_ids = vec![];
    for i in &ids {
        push_unique(&mut mod_ids, i);
    }
    mod_ids.truncate(12);
    found.push(Finding { kind, title, detail, fix: fix.to_string(), mod_ids });
}

/// Çökme bulgularını üretir; çökme sayılmıyorsa boş döner.
pub fn analyze(exit: ExitFacts, report: &str, log: &str, output: &str, class_owner: Option<ClassOwner>) -> Vec<Finding> {
    static LOAD: OnceLock<Regex> = OnceLock::new();
    static STARTED: OnceLock<Regex> = OnceLock::new();
    static QUIT: OnceLock<Regex> = OnceLock::new();
    let text = format!("{report}\n{log}\n{output}");

    let mut load_error = re(&LOAD, || {
        r"Error loading mods|ModLoadingException|LoadingFailedException|Missing or unsupported mandatory dependencies|Incompatible mods? found|requires [^\n]{0,200}which is missing!".into()
    })
    .is_match(&text);
    // Oyun tam açıldıktan sonra kanıtsız sıfırdan farklı çıkış çökme sayılmaz
    let started = re(&STARTED, || r"Stopping!|Created: \d+x\d+x\d+ minecraft:textures/atlas/".into()).is_match(&text);
    if started {
        load_error = false;
    }
    let mut evidence = !report.is_empty() || load_error || exit.jvm_crashed || text.contains("java.lang.OutOfMemoryError");
    // Oyuncu oyundan çıkmışsa kapanış sırasındaki çöküş çökme penceresiyle gösterilmez; Minecraft'ın kendi raporu sayılır
    let quitting = re(&QUIT, || r"Stopping!|Stopping worker threads".into()).is_match(log);
    if quitting && report.is_empty() && !load_error {
        evidence = false;
    }
    let crashed = evidence || (exit.code != Some(0) && !started && !quitting);
    if !crashed {
        return vec![];
    }

    let mut found: Vec<Finding> = vec![];
    // Eksik bağımlılık
    let mut missing: Vec<(String, String)> = vec![]; // (eksik, isteyen)
    static NEO: OnceLock<Regex> = OnceLock::new();
    for m in re(&NEO, || format!(r"Mod ({ID}) requires ({ID}) [^\n]{{0,80}}\n?[^\n]{{0,20}}Currently, ({ID}) is not installed")).captures_iter(&text) {
        if m[3] == m[2] {
            missing.push((m[2].to_string(), m[1].to_string()));
        }
    }
    static FAB: OnceLock<Regex> = OnceLock::new();
    static FABID: OnceLock<Regex> = OnceLock::new();
    for m in re(&FAB, || format!(r"Mod '([^'\n]{{1,80}})' \(({ID})\)[^\n]{{0,40}}? requires ([^\n]{{1,200}}?), which is missing")).captures_iter(&text) {
        let ids: Vec<String> = re(&FABID, || format!(r"\(({ID})\)")).captures_iter(&m[3]).map(|x| x[1].to_string()).collect();
        let dep = ids.last().cloned().unwrap_or_else(|| m[3].split(' ').next_back().unwrap_or("").trim_matches('\'').to_string());
        missing.push((dep, m[1].to_string()));
    }
    static FORGE: OnceLock<Regex> = OnceLock::new();
    for m in re(&FORGE, || format!(r"Mod ID: '({ID})', Requested by: '({ID})'")).captures_iter(&text) {
        missing.push((m[1].to_string(), m[2].to_string()));
    }
    if !missing.is_empty() {
        let mut deps: Vec<(String, Vec<String>)> = vec![];
        for (dep, by) in &missing {
            match deps.iter_mut().find(|(d, _)| d == dep) {
                Some((_, bys)) => push_unique(bys, by),
                None => deps.push((dep.clone(), vec![by.clone()])),
            }
        }
        let detail = deps.iter().map(|(d, b)| format!("{d} (isteyen: {})", b.join(", "))).collect::<Vec<_>>().join("; ");
        add(&mut found, Kind::Missing, "Eksik mod".into(), detail, "Eksik modu kurup oyunu yeniden başlat.", missing.iter().map(|x| x.0.clone()).collect());
    }

    // Sürüm uyuşmazlığı
    static MIS: OnceLock<Regex> = OnceLock::new();
    for m in re(&MIS, || format!(r"Mod ({ID}) requires ({ID}) ([^\n]{{1,60}})\n?[^\n]{{0,20}}Currently, ({ID}) is ([^\n\s]{{1,40}})")).captures_iter(&text) {
        let cur = &m[5];
        let negated = cur == "not" || cur.strip_prefix("not").is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
        if m[4] != m[2] || negated {
            continue;
        }
        add(
            &mut found,
            Kind::Mismatch,
            "Bir modun sürümü uymuyor".into(),
            format!("{}, {} için {} istiyor; kurulu olan {}.", &m[1], &m[2], m[3].trim(), cur),
            &format!("{} modunu uygun sürüme güncelle ya da {} modunun başka bir sürümünü dene.", &m[2], &m[1]),
            vec![m[2].to_string(), m[1].to_string()],
        );
        break;
    }

    // Java sürümü
    static JV: OnceLock<Regex> = OnceLock::new();
    if let Some(m) = re(&JV, || r"(?s)UnsupportedClassVersionError.*?class file version (\d+)\.0".into()).captures(&text)
        && let Ok(v) = m[1].parse::<u32>()
    {
        let need = v.saturating_sub(44);
        add(
            &mut found,
            Kind::Java,
            format!("Java {need} gerekiyor"),
            format!("Bir dosya Java {need} ile derlenmiş, ama oyun daha eski bir Java ile açıldı."),
            "Ayarlar → Oyun → Java'yı \"Otomatik\" yap.",
            vec![],
        );
    }

    // Bellek
    static OOM: OnceLock<Regex> = OnceLock::new();
    if text.contains("Could not reserve enough space for object heap") || text.contains("insufficient memory for the Java Runtime") {
        add(
            &mut found,
            Kind::RamStart,
            "Bilgisayarda yeterli boş bellek yok".into(),
            "Java, ayrılan RAM'i işletim sisteminden alamadı.".into(),
            "Diğer programları kapat ya da Oyna'daki RAM ayarını düşür.",
            vec![],
        );
    } else if re(&OOM, || r"java\.lang\.OutOfMemoryError".into()).is_match(&text) {
        add(
            &mut found,
            Kind::RamHeap,
            "Oyunun belleği doldu".into(),
            "Oyun sırasında ayrılan RAM yetmedi (çok mod ya da yüksek görüş mesafesi).".into(),
            "Oyna'daki RAM ayarını artır ya da oyunda görüş mesafesini düşür.",
            vec![],
        );
    }

    // Mixin: oyun açıldıysa logdaki Mixin hataları zorunlu olmayan eklemelerdir
    static MIXERR: OnceLock<Regex> = OnceLock::new();
    static MIX1: OnceLock<Regex> = OnceLock::new();
    static MIX2: OnceLock<Regex> = OnceLock::new();
    let mut mixin_found = false;
    if !started && re(&MIXERR, || r"MixinApplyError|InvalidInjectionException|MixinTransformerError|Mixin apply failed|InvalidMixinException".into()).is_match(&text) {
        let mut mods: Vec<String> = vec![];
        for m in re(&MIX1, || format!(r"Mixin \[[^\]\n]{{1,200}} from mod ({ID})\][^\n]{{0,120}}(?:FAILED|failed)")).captures_iter(&text) {
            mods.push(m[1].to_string());
        }
        for m in re(&MIX2, || format!(r"Mixin apply (?:for mod|failed) ({ID})")).captures_iter(&text) {
            mods.push(m[1].to_string());
        }
        let mut uniq = vec![];
        for m in mods.iter().filter(|m| !is_not_mod(m)) {
            push_unique(&mut uniq, m);
        }
        let title = if uniq.is_empty() { "Modlar arasında uyumsuzluk (Mixin hatası)".to_string() } else { format!("{} bu sürümle uyumsuz", uniq.join(", ")) };
        add(
            &mut found,
            Kind::Mixin,
            title,
            "Mod, Minecraft'ın ya da yükleyicinin kodunu değiştiremedi. Genelde modun bu Minecraft/yükleyici sürümüne uymadığını gösterir.".into(),
            "Modun daha yeni (gerekirse beta) bir sürümünü kur ya da modu geçici olarak kapat.",
            uniq,
        );
        mixin_found = true;
    }

    // Bir modun kendi hatası (çökme raporunun ilk mod satırı)
    if !report.is_empty() && !mixin_found {
        let head = head_chars(report, 12000);
        static CUL: OnceLock<Regex> = OnceLock::new();
        static SUS: OnceLock<Regex> = OnceLock::new();
        static SUSID: OnceLock<Regex> = OnceLock::new();
        let mut culprit = re(&CUL, || format!(r"at (?:TRANSFORMER/|MC-BOOTSTRAP/|PLUGIN/|GAME/)?({ID})@[^/\s]+/"))
            .captures_iter(head)
            .map(|x| x[1].to_string())
            .find(|x| !is_not_mod(x));
        if culprit.is_none()
            && let Some(s) = re(&SUS, || r"Suspected Mods?: ([^\n]{1,300})".into()).captures(report)
        {
            let s = &s[1];
            let lower = s.to_ascii_lowercase();
            if !(lower.starts_with("none") || lower.starts_with("unknown")) {
                culprit = re(&SUSID, || format!(r"\(({ID})\)")).captures(s).map(|m| m[1].to_string());
            }
        }
        if culprit.is_none() {
            culprit = culprit_from_stack(head, class_owner);
        }
        if let Some(c) = culprit {
            add(
                &mut found,
                Kind::ModError,
                format!("{c} modu çöktü"),
                "Çökme bu modun kodunda başladı. Genelde modun bir hatasıdır ya da başka bir modla/sürümle uyuşmazlıktır.".into(),
                "Modu güncelle; düzelmezse geçici olarak kapatıp dene.",
                vec![c],
            );
        }
    }

    // Aynı mod iki kez
    static DUP: OnceLock<Regex> = OnceLock::new();
    static DUPID: OnceLock<Regex> = OnceLock::new();
    if re(&DUP, || r"[Dd]uplicate mods? found|DuplicateModsFoundException|Found a duplicate mod".into()).is_match(&text) {
        let mut dups = vec![];
        for m in re(&DUPID, || format!(r"(?:Mod ID|mod) '({ID})'")).captures_iter(&text) {
            push_unique(&mut dups, &m[1]);
        }
        let detail = if dups.is_empty() { "mods klasöründe aynı modun iki dosyası var.".to_string() } else { format!("Mod: {}", dups.join(", ")) };
        add(&mut found, Kind::Duplicate, "Aynı mod iki kez kurulu".into(), detail, "İçerik'ten eski sürümü sil.", dups);
    }

    // Ekran kartı sürücüsü
    static DLL: OnceLock<Regex> = OnceLock::new();
    static GLFW: OnceLock<Regex> = OnceLock::new();
    if (re(&DLL, || r"(?i)(atio6axx|atioglxx|nvoglv|ig\d+icd)\w*\.dll".into()).is_match(&text) && text.contains("EXCEPTION_ACCESS_VIOLATION"))
        || re(&GLFW, || r"GLFW error 65542|driver does not appear to support OpenGL|Pixel format not accelerated".into()).is_match(&text)
    {
        add(
            &mut found,
            Kind::Driver,
            "Ekran kartı sürücüsü sorunu".into(),
            "Çökme ekran kartı sürücüsünün içinde oldu ya da sürücü OpenGL'i desteklemiyor.".into(),
            "Ekran kartı sürücünü (NVIDIA, AMD ya da Intel) güncelle. Shader kullanıyorsan geçici olarak kapat.",
            vec![],
        );
    }

    if found.is_empty() {
        let description = description(report);
        let detail = match description {
            Some(d) => format!("Çökme raporu: \"{d}\"."),
            None => match exit.code {
                Some(c) => format!("Çıkış kodu {c}; bilinen bir neden bulunamadı."),
                None => "Bilinen bir neden bulunamadı.".to_string(),
            },
        };
        add(&mut found, Kind::Unknown, "Oyun beklenmedik şekilde kapandı".into(), detail, "Çökme raporunu aç; son eklediğin modu kapatıp tekrar dene.", vec![]);
    }
    found
}

/// Çökme raporundaki "Description:" satırı.
pub fn description(report: &str) -> Option<String> {
    static D: OnceLock<Regex> = OnceLock::new();
    re(&D, || r"(?m)^Description: ([^\n]{1,200})".into()).captures(report).map(|m| m[1].trim().to_string())
}

fn head_chars(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    &s[..i]
}

/// Fabric: yığın izinde modun kendi sınıfı ya da oyun sınıfına eklenmiş bir mixin yöntemi aranır; ilk mod suçlu sayılır.
pub fn culprit_from_stack(report: &str, class_owner: Option<ClassOwner>) -> Option<String> {
    static FRAME: OnceLock<Regex> = OnceLock::new();
    static MIXM: OnceLock<Regex> = OnceLock::new();
    let frames = re(&FRAME, || r"(?m)^\s*at ([A-Za-z0-9_$.]{3,300})\.([A-Za-z0-9_$<>]{1,200})\(".into());
    for f in frames.captures_iter(report).take(60) {
        let (cls, method) = (&f[1], &f[2]);
        if let Some(m) = re(&MIXM, || format!(r"^(?:handler|redirect|wrapOperation|wrapWithCondition|modify\w*|localvar|inject)\$\w+?\$({ID})\$")).captures(method)
            && !is_not_mod(&m[1])
        {
            return Some(m[1].to_string());
        }
        let Some(owner) = class_owner else { continue };
        if NOT_MOD_PACKAGES.iter().any(|p| cls.starts_with(p)) {
            continue;
        }
        if let Some(o) = owner(cls)
            && !is_not_mod(&o)
        {
            return Some(o);
        }
    }
    None
}

/// Disk girdileri: bu çalıştırmadan sonra yazılmış en yeni çökme raporu (adı, metni), `latest.log` sonu ve JVM çökmesi.
pub struct Inputs {
    pub report_name: Option<String>,
    pub report: String,
    pub log: String,
    pub jvm_crashed: bool,
}

pub fn read_inputs(instance_dir: &Path, started: SystemTime) -> Inputs {
    let since = started.checked_sub(Duration::from_secs(5)).unwrap_or(started);
    let fresh = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t >= since);
    let mut report_name = None;
    let mut report = String::new();
    if let Ok(rd) = std::fs::read_dir(instance_dir.join("crash-reports")) {
        let newest = rd
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("crash-") && n.ends_with(".txt") && fresh(&e.path())
            })
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
        if let Some(e) = newest {
            report_name = Some(e.file_name().to_string_lossy().to_string());
            report = read_head(&e.path());
        }
    }
    let log_path = instance_dir.join("logs").join("latest.log");
    let log = if fresh(&log_path) { read_tail(&log_path) } else { String::new() };
    let jvm_crashed = std::fs::read_dir(instance_dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("hs_err_pid") && n.ends_with(".log") && fresh(&e.path())
            })
        })
        .unwrap_or(false);
    Inputs { report_name, report, log, jvm_crashed }
}

fn read_head(p: &Path) -> String {
    let Ok(f) = std::fs::File::open(p) else { return String::new() };
    let mut buf = vec![];
    if f.take(READ_MAX).read_to_end(&mut buf).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&buf).replace('\r', "")
}

fn read_tail(p: &Path) -> String {
    let Ok(mut f) = std::fs::File::open(p) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if f.seek(SeekFrom::Start(len.saturating_sub(READ_MAX))).is_err() {
        return String::new();
    }
    let mut buf = vec![];
    if f.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&buf).replace('\r', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    const X1: ExitFacts = ExitFacts { code: Some(1), jvm_crashed: false };

    fn kinds(v: &[Finding]) -> Vec<Kind> {
        v.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn clean_exit_and_player_quit_are_not_crashes() {
        assert!(analyze(ExitFacts { code: Some(0), jvm_crashed: false }, "", "", "", None).is_empty());
        // oyun açıldı, oyuncu kapattı, çıkış kodu bozuk
        assert!(analyze(X1, "", "[Render thread/INFO]: Stopping!", "", None).is_empty());
        assert!(analyze(X1, "", "Created: 1024x512x4 minecraft:textures/atlas/blocks.png", "", None).is_empty());
    }

    #[test]
    fn missing_neoforge_fabric_forge() {
        let neo = "Mod zoomify requires yet_another_config_lib_v3 any\nCurrently, yet_another_config_lib_v3 is not installed";
        let f = analyze(X1, "", "", neo, None);
        assert_eq!(kinds(&f), [Kind::Missing]);
        assert_eq!(f[0].mod_ids, ["yet_another_config_lib_v3"]);
        assert!(f[0].detail.contains("isteyen: zoomify"));
        let fab = "Mod 'Zoomify' (zoomify) 2.1 requires any version of mod 'YACL' (yet_another_config_lib_v3), which is missing!";
        let f = analyze(X1, "", "", fab, None);
        assert_eq!(f[0].mod_ids, ["yet_another_config_lib_v3"]);
        let forge = "Missing or unsupported mandatory dependencies:\n\tMod ID: 'cloth_config', Requested by: 'zoomify', Expected range: '[1,)'";
        let f = analyze(X1, "", "", forge, None);
        assert_eq!((f[0].kind, f[0].mod_ids.as_slice()), (Kind::Missing, ["cloth_config".to_string()].as_slice()));
    }

    #[test]
    fn mismatch_needs_installed_version_not_missing() {
        let t = "Mod zoomify requires yacl 3.0 or above\nCurrently, yacl is 2.1.0";
        let f = analyze(X1, "", "", t, None);
        assert_eq!(kinds(&f), [Kind::Mismatch]);
        assert!(f[0].detail.contains("kurulu olan 2.1.0"));
        // "is not installed" uyuşmazlık değil, eksik
        let t = "Mod zoomify requires yacl 3.0 or above\nCurrently, yacl is not installed";
        assert_eq!(kinds(&analyze(X1, "", "", t, None)), [Kind::Missing]);
    }

    #[test]
    fn java_ram_driver_duplicate_mixin() {
        let f = analyze(X1, "", "", "java.lang.UnsupportedClassVersionError: x has been compiled by a more recent version, class file version 65.0", None);
        assert_eq!((f[0].kind, f[0].title.as_str()), (Kind::Java, "Java 21 gerekiyor"));
        assert_eq!(kinds(&analyze(X1, "", "", "Error occurred during initialization of VM\nCould not reserve enough space for object heap", None)), [Kind::RamStart]);
        assert_eq!(kinds(&analyze(X1, "", "", "java.lang.OutOfMemoryError: Java heap space", None)), [Kind::RamHeap]);
        assert_eq!(kinds(&analyze(X1, "", "", "GLFW error 65542: WGL: The driver does not appear to support OpenGL", None)), [Kind::Driver]);
        let d = analyze(X1, "", "", "DuplicateModsFoundException\nmod 'sodium' found twice", None);
        assert_eq!((d[0].kind, d[0].mod_ids.as_slice()), (Kind::Duplicate, ["sodium".to_string()].as_slice()));
        let m = analyze(X1, "", "", "MixinApplyError: Mixin [a.json:b.C from mod lithium] from phase [DEFAULT] FAILED during APPLY", None);
        assert_eq!((m[0].kind, m[0].mod_ids.as_slice()), (Kind::Mixin, ["lithium".to_string()].as_slice()));
        // oyun açıldıysa Mixin hatası suçlu sayılmaz
        let m = analyze(X1, "", "MixinApplyError ... Created: 1x1x4 minecraft:textures/atlas/x\nStopping!", "", None);
        assert!(m.is_empty());
    }

    #[test]
    fn mod_error_from_report_forms() {
        let r = "---- Minecraft Crash Report ----\nDescription: Ticking entity\n\n\tat TRANSFORMER/minecraft@1.21/net.minecraft.X.y(X.java:1)\n\tat TRANSFORMER/coolmod@1.0/com.cool.Z.tick(Z.java:9)\n";
        let f = analyze(X1, r, "", "", None);
        assert_eq!((f[0].kind, f[0].mod_ids.as_slice()), (Kind::ModError, ["coolmod".to_string()].as_slice()));
        let r = "Description: boom\nSuspected Mods: Cool Mod (coolmod)\n";
        assert_eq!(analyze(X1, r, "", "", None)[0].mod_ids, ["coolmod"]);
        let r = "Description: boom\nSuspected Mods: None\n";
        assert_eq!(kinds(&analyze(X1, r, "", "", None)), [Kind::Unknown]);
        // Fabric: mixin yöntemi ve sınıf sahibi
        let r = "Description: r\n\tat net.minecraft.client.Foo.handler$abc000$justquests$render(Foo.java:1)\n";
        assert_eq!(analyze(X1, r, "", "", None)[0].mod_ids, ["justquests"]);
        let r = "Description: r\n\tat net.minecraft.A.b(A.java:1)\n\tat com.erik.quests.Screen.render(Screen.java:1)\n";
        let owner = |c: &str| c.starts_with("com.erik.").then(|| "erikquests".to_string());
        assert_eq!(analyze(X1, r, "", "", Some(&owner))[0].mod_ids, ["erikquests"]);
    }

    #[test]
    fn unknown_has_description_or_exit_code() {
        let f = analyze(X1, "Description: Rendering screen\n", "", "", None);
        assert_eq!((f[0].kind, f[0].detail.as_str()), (Kind::Unknown, "Çökme raporu: \"Rendering screen\"."));
        let f = analyze(ExitFacts { code: Some(-1), jvm_crashed: false }, "", "", "", None);
        assert_eq!(f[0].detail, "Çıkış kodu -1; bilinen bir neden bulunamadı.");
        assert_eq!(kinds(&analyze(ExitFacts { code: Some(0), jvm_crashed: true }, "", "", "", None)), [Kind::Unknown]);
    }

    #[test]
    fn read_inputs_picks_fresh_files_only() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("crash-reports")).unwrap();
        std::fs::create_dir_all(d.path().join("logs")).unwrap();
        std::fs::write(d.path().join("crash-reports/crash-2026.txt"), "Description: x\r\n").unwrap();
        std::fs::write(d.path().join("logs/latest.log"), "satir\n").unwrap();
        std::fs::write(d.path().join("hs_err_pid1.log"), "x").unwrap();
        let i = read_inputs(d.path(), SystemTime::now() - Duration::from_secs(60));
        assert_eq!(i.report_name.as_deref(), Some("crash-2026.txt"));
        assert_eq!(i.report, "Description: x\n");
        assert_eq!(i.log, "satir\n");
        assert!(i.jvm_crashed);
        let i = read_inputs(d.path(), SystemTime::now() + Duration::from_secs(600));
        assert!(i.report_name.is_none() && i.log.is_empty() && !i.jvm_crashed, "eski dosyalar sayılmaz");
    }
}
