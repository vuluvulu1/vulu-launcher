# Paket geçişi efekti (malikâne koridoru) — uygulama planı

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Hedef:** Bir vulu paketine (paylaşımlı paket) tıklayınca launcher'ın üstünde 3,9 sn'lik "vulu exclusive" koridor efekti
ekran kartında oynar. Diğer paketlerde 0,3 sn'lik sade geçiş olur.

**Mimari:** Launcher yazılım çizicisinde kalır. Efekt, Slint'in winit arka ucuna takılan özel bir işleyicinin açtığı geçici
ve kenarsız bir pencerede, kendi wgpu cihazıyla çizilir. Karar ayrı ve saf bir fonksiyondur. Ekran kartı ilk ihtiyaçta
(ya da fare üstüne gelince) hazırlanır, 30 sn kullanılmazsa bırakılır.

**Teknolojiler:** Rust 2024, Slint 1.19.1 (`unstable-winit-030`), winit 0.30.13 (`slint::winit_030` üzerinden),
wgpu 30.0.2, WGSL, naga (yalnız test).

**Tasarım belgesi:** `docs/superpowers/specs/2026-12-20-pack-transition-effect-design.md` (bölüm numaraları aşağıda "§" ile).
Görsel referans: `.superpowers/brainstorm/paket-gecisi-v3.html`, `fs-J` shader'ı ve ortak GLSL yardımcıları (h21, h22,
vn, fbm, S, goldRamp, glowText, rot).

## Genel kısıtlar

- Launcher varsayılan olarak yazılım çizicisinde kalır. `gpu` özelliği (femtovg) değişmez.
- `slint` bağımlılığına `unstable-winit-030` eklenir; `unstable-wgpu-*` **eklenmez**.
- `wgpu = { version = "=30.0.2", default-features = false, features = ["wgsl", "dx12"] }` Windows'ta;
  Linux'ta `["wgsl", "vulkan", "gles"]` (hedefe göre `[target.'cfg(...)'.dependencies]`). `naga` yalnız
  `[dev-dependencies]`, `Cargo.lock`taki sürümle, `wgsl-in` özelliğiyle.
- winit türleri yalnız `slint::winit_030::winit` üzerinden alınır; `winit` doğrudan bağımlılık olarak eklenmez.
- Koridor süresi `3.9` sn; sade geçiş `300ms`; tekrar bekleme `600` sn; ısınma/bırakma `30` sn;
  yeni karenin alınma gecikmesi `250ms`; tıklamadan ilk kareye hedef `< 150 ms`.
- Uyarlanır çözünürlük eşikleri: ekran kartı çizim süresi `> 10 ms` → ölçek `0.75`, `> 18 ms` → `0.5`.
- Yeni arayüz metinleri `@tr(...)` ile; İngilizcesi `apps/vulu/lang/en/LC_MESSAGES/vulu.po`'ya eklenir.
- Çalışma ağacında bu işle ilgisiz, commit edilmemiş arayüz değişiklikleri var. Her commit **yalnız kendi dosyalarını
  yolla** verir: `git commit -m "..." -- <yollar>`. `git add -A` / `git commit -a` kullanılmaz. Commit mesajlarına ortak yazar (Co-Authored-By) satırı **eklenmez** (kullanıcı kararı).
- Mevcut iki başarısız test (`controller::tests::apply_downloads_swaps_and_reports`, `successful_swap_sets_swapped_flag`)
  bu işten önce de başarısızdı; "yeni başarısız test yok" bu ikisi hariç sayılır.

## İnceleme odağı

1. **Efekt penceresi açıkken ana pencere kapatılır ya da launcher tepsiye gizlenir:** efekt hemen biter, pencere
   kalmaz, süreç asılı kalmaz. → Görev 6'da `ends_on_main_hidden` ve elle kontrol.
2. **Ekran kartı cihazı efekt sırasında kaybolur (sürücü sıfırlama, uyku dönüşü):** çökme yok, efekt biter, oturumun
   geri kalanında sade geçiş. → Görev 5'te `device_lost_marks_gpu_failed`.
3. **Çok yüksek DPI / farklı ölçekli iki monitör:** efekt penceresi ana pencerenin iç alanıyla piksel piksel çakışır.
   → Görev 6'da `overlay_rect_uses_physical_pixels` ve elle 150% ölçekte kontrol.
4. **Hızlı ardışık tıklamalar (efekt bitmeden ve bittikten hemen sonra):** ikinci efekt üst üste açılmaz, tekrar
   bekleme kuralı geçerli. → Görev 1'de `cooldown_blocks_replay`, Görev 7'de `second_select_while_playing_is_plain`.
5. **Paket listesi boş ya da seçili paket silinmiş:** efekt tetiklenmez, panik yok. → Görev 1'de `no_next_is_none`.

---

### Task 1: Karar fonksiyonu ve ayar alanı

**Dosyalar:**
- Oluştur: `apps/vulu/src/fx/mod.rs` (modül kökü, `pub mod decide;` ve ileride diğerleri)
- Oluştur: `apps/vulu/src/fx/decide.rs`
- Değiştir: `apps/vulu/src/main.rs` (`mod fx;`)
- Değiştir: `crates/vulu-core/src/settings.rs` (`pack_fx`)

**Arayüzler:**
- Üretir:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum FxKind { Corridor, Plain, None }
  pub struct FxInput<'a> {
      pub prev: Option<&'a str>,        // önceki seçili paketin klasörü
      pub next: Option<&'a str>,        // yeni seçili paketin klasörü (yoksa None)
      pub next_shared: bool,            // InstanceView::shared_pack
      pub user_initiated: bool,         // yalnız on_select'ten true
      pub setting_on: bool,             // Settings::pack_fx_enabled()
      pub os_animations: bool,          // fx::sys::os_animations_enabled()
      pub gpu_available: bool,          // fx::gpu::available() (Wayland/başarısızlık → false)
      pub window_visible: bool,         // görünür ve küçültülmemiş
      pub since_last_corridor: Option<Duration>, // bu pakete son koridordan beri geçen süre
      pub playing: bool,                // şu an bir efekt oynuyor mu
  }
  pub const REPLAY_COOLDOWN: Duration = Duration::from_secs(600);
  pub fn decide(i: &FxInput) -> FxKind;
  ```
  `Settings::pack_fx: Option<bool>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`) ve
  `Settings::pack_fx_enabled(&self) -> bool` (yoksa `true`).

- [ ] **Adım 1: Başarısız testleri yaz** (`decide.rs` içinde `#[cfg(test)] mod tests`). Bir `base()` yardımcısı her şeyi
  "koridor oynar" durumuna kurar (`prev: Some("a")`, `next: Some("b")`, `next_shared: true`, diğer bool'lar true,
  `playing: false`, `since_last_corridor: None`), testler tek alanı değiştirir:
  - `shared_new_pack_plays_corridor`: `base()` → `Corridor`
  - `non_shared_is_plain`: `next_shared=false` → `Plain`
  - `same_pack_is_none`: `next=Some("a")` → `None`
  - `no_next_is_none`: `next=None` → `None`
  - `not_user_initiated_is_none`: `user_initiated=false` → `None`
  - `hidden_window_is_none`: `window_visible=false` → `None`
  - `setting_off_is_plain`, `os_animations_off_is_plain`, `no_gpu_is_plain`: her biri → `Plain`
  - `cooldown_blocks_replay`: `since_last_corridor=Some(599 s)` → `Plain`; `Some(600 s)` → `Corridor`
  - `playing_is_plain`: `playing=true` → `Plain`
  - `settings.rs`'de `pack_fx_defaults_on`: `Settings::default().pack_fx_enabled() == true`;
    `{"pack_fx":false}` okununca `false`; varsayılan ayar yazılınca JSON'da `pack_fx` anahtarı yok.
- [ ] **Adım 2: Çalıştır, başarısız olduğunu gör:** `cargo test -p vulu fx::decide` ve `cargo test -p vulu-core pack_fx`
  → derleme hatası (tanımsız).
- [ ] **Adım 3: Uygula.** Kural sırası §1'deki gibi: `None` koşulları (next yok, aynı paket, kullanıcı başlatmadı,
  pencere görünmez) önce; sonra `Plain` koşulları; en son `Corridor`.
- [ ] **Adım 4: Testleri çalıştır:** aynı komutlar → PASS.
- [ ] **Adım 5: Commit:** `git commit -m "fx: paket geçişi kararı ve pack_fx ayarı" -- apps/vulu/src/fx apps/vulu/src/main.rs crates/vulu-core/src/settings.rs`

### Task 2: Ayarlarda "Paket geçiş efekti"

**Dosyalar:**
- Değiştir: `apps/vulu/src/state.rs` (`SettingsForm` alanı `pack_fx: bool`, `from_settings`, `apply_to`)
- Değiştir: `apps/vulu/ui/settings.slint` (tray satırının desenini izleyen bir satır: `in property <bool> pack-fx;`,
  `callback set-pack-fx(bool);`, iki `Chip`: `@tr("Efektli")` / `@tr("Sade")`; satır başlığı `@tr("Paket geçişi")`)
- Değiştir: `apps/vulu/ui/main.slint` (özelliği/geri çağrıyı `s-pack-fx` olarak bağla, `s-tray` gibi)
- Değiştir: `apps/vulu/src/ui.rs` (`ui.set_s_pack_fx(f.pack_fx)`), `apps/vulu/src/main.rs` (`on_s_set_pack_fx`, tray
  ile aynı yol)
- Değiştir: `apps/vulu/lang/en/LC_MESSAGES/vulu.po` ("Paket geçişi" → "Pack transition", "Efektli" → "Effects",
  "Sade" → "Simple")

**Arayüzler:** Tüketir: Görev 1'deki `Settings::pack_fx`, `pack_fx_enabled()`.

- [ ] **Adım 1: Başarısız test yaz** (`state.rs` testleri): `settings_form_roundtrips_pack_fx`: `pack_fx: Some(false)`
  olan `Settings`ten `from_settings` → `form.pack_fx == false`; `form.pack_fx = true; form.apply_to(&mut s)` →
  `s.pack_fx == Some(true)`.
- [ ] **Adım 2:** `cargo test -p vulu settings_form_roundtrips_pack_fx` → FAIL.
- [ ] **Adım 3: Uygula** (yukarıdaki dosyalar).
- [ ] **Adım 4:** `cargo test -p vulu` → yeni test PASS, yeni başarısız yok. `cargo build -p vulu` temiz.
- [ ] **Adım 5: Commit** (yukarıdaki yollar).

### Task 3: Sade geçiş

**Dosyalar:**
- Değiştir: `apps/vulu/ui/home.slint` (sağ paket sahnesi, `x: root.side-w` olan blok)
- Değiştir: `apps/vulu/ui/main.slint` (`in-out property <int> scene-tick` ileti, home'a geçir)

**Arayüzler:** Üretir: `MainWindow` özelliği `scene-tick: int`. Rust tarafı (Görev 7) sade geçiş istendiğinde
bunu bir artırır.

- [ ] **Adım 1: Uygula.** Sahne kabında `property <float> enter: 1;` ve `changed scene-tick => { enter = 0; enter = 1; }`
  yerine Slint'te çalışan desen: `scene-tick` değiştiğinde 0'a atlayan, ardından `animate enter { duration: 300ms;
  easing: ease-out; }` ile 1'e giden bir değer (bir `Timer { interval: 1ms; running: ...; }` ile iki aşamalı atama
  gerekebilir). Görünüm: `opacity: enter;` ve dikeyde `y: (1 - enter) * 8px`.
- [ ] **Adım 2: Doğrula.** `VULU_DEV_SCREEN=2 cargo run -p vulu` ile aç, sol listede iki paket arasında tıkla:
  sahne 0,3 sn'de aşağıdan yukarı belirir. Ekran görüntüsü al. Henüz Rust tarafı artırmıyor; doğrulama için geçici
  olarak `on_select`'te `ui.set_scene_tick(ui.get_scene_tick()+1)` ekleyip görüp **geri al** (kalıcı bağlantı Görev 7).
- [ ] **Adım 3: Commit** `-- apps/vulu/ui/home.slint apps/vulu/ui/main.slint`.

### Task 4: Koridor shader'ı ve yazı maskesi

**Dosyalar:**
- Oluştur: `apps/vulu/src/fx/koridor.wgsl`
- Oluştur: `apps/vulu/assets/fx/vulu-exclusive.png`
- Oluştur: `apps/vulu/src/fx/emboss.rs` (yazı maskesinden kabartma dokusu üretimi, işlemcide)
- Değiştir: `apps/vulu/Cargo.toml` (`naga` dev-dependency)
- Test: `apps/vulu/src/fx/koridor_tests.rs` (`#[cfg(test)]`, `fx/mod.rs`'den)

**Arayüzler:**
- Üretir (shader bağlamaları, Görev 5 aynen kullanır):
  - `@group(0) @binding(0) var<uniform> u: Params;` `struct Params { res: vec2<f32>, t: f32, scale: f32, mask_aspect: f32, _pad: vec3<f32> }`
  - `@binding(1) t_old: texture_2d<f32>`, `@binding(2) t_new`, `@binding(3) t_mask` (R8, yazı alfası),
    `@binding(4) t_emboss` (RGBA8: rg = normal xy, b = bulanık yükseklik `glowText(…,2.5)` karşılığı,
    a = geniş hale `glowText(…, r)` karşılığı), `@binding(5) samp: sampler` (doğrusal, kenara kenetli).
  - Giriş noktaları: `vs_main` (tam ekran üçgen, `vertex_index`'ten), `fs_main`.
- Üretir: `pub fn emboss(mask: &[u8], w: u32, h: u32) -> Vec<u8>` (RGBA8, aynı boyut).
- Üretir: `pub const MASK_PNG: &[u8] = include_bytes!("../../assets/fx/vulu-exclusive.png");`

- [ ] **Adım 1: Başarısız test yaz:** `koridor_wgsl_validates`: `naga::front::wgsl::parse_str(include_str!("koridor.wgsl"))`
  ve `naga::valid::Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module)` hata vermez;
  modülde `vs_main` ve `fs_main` giriş noktaları vardır.
  `mask_png_is_expected_size`: `MASK_PNG` çözülünce 1760×1080, tek kanal ya da gri+alfa.
  `emboss_flat_mask_has_up_normal`: tümü 0 maskede her pikselin normal xy'si 128±1 ve b, a = 0.
- [ ] **Adım 2:** `cargo test -p vulu fx::koridor` → FAIL.
- [ ] **Adım 3: Maskeyi üret.** Taslaktaki tuval çizimini 2 katına çıkararak (W=1760, H=1080, siyah zemin, beyaz yazı):
  `"vulu"` `700 352px Georgia`, ortalanmış, taban çizgisi `y=524`; `"exclusive"` `128px 'Segoe Script'`, merkez
  `x=1000`, taban `y=684`, ayrıca `lineWidth 4.4` beyaz kontur. Tarayıcıda (taslak sayfanın içinde ayrı bir tuvalle)
  çizip PNG olarak kaydet, sonra yalnız alfa/gri kanala indir. Font dosyası depoya girmez.
- [ ] **Adım 4: WGSL'i yaz.** `fs-J`'yi ve yardımcıları satır satır taşı; sabitler aynen kalır (T1=1.62, T2=1.92,
  ZD=21.5, kamera `1.5*t + 14*S(.6,3,t) + 3*S(3,3.8,t)`, kapı `S(2.95,3.35,t)`, meşale tutuşma `.75+z*.028`, yaprak 36,
  kıvılcım her meşalede 10, ton eşleme formülü, renkler). Değişen tek şey: `glowText` çağrıları `t_emboss`'tan okunur;
  kabartma normali dört örnek yerine `t_emboss.rg`. Maske koordinatı: yükseklikte ölçeklenip yatayda ortalanır
  (`mask_aspect = 1760/1080`); maske dışı 0. Taslakta `uFlip` gibi yön düzeltmeleri gerekiyorsa wgpu'da doku
  orijini sol üsttür.
- [ ] **Adım 5: `emboss` uygula.** Ayrılabilir Gauss bulanıklığı (yarıçap 2,5 px ve 24 px karşılığı, maske 1760
  genişliğine göre 2 kat), yükseklikten merkezi farkla normal.
- [ ] **Adım 6:** `cargo test -p vulu fx::koridor` → PASS.
- [ ] **Adım 7: Commit** `-- apps/vulu/src/fx apps/vulu/assets/fx apps/vulu/Cargo.toml Cargo.lock`.

### Task 5: Ekran kartı tarafı (cihaz, ısınma, çizim, uyarlama)

**Dosyalar:**
- Oluştur: `apps/vulu/src/fx/gpu.rs`
- Değiştir: `apps/vulu/Cargo.toml` (wgpu, hedefe göre özellikler — bkz. Genel kısıtlar)

**Arayüzler:**
- Tüketir: Görev 4'teki bağlamalar, `MASK_PNG`, `emboss`.
- Üretir:
  ```rust
  pub struct Gpu { /* instance, adapter, device, queue, pipeline (format başına), mask+emboss dokuları, scale: f32 */ }
  pub fn available() -> bool;                 // bu oturumda başarısızlık yoksa ve Wayland değilse true
  pub fn mark_failed();                       // bir daha denenmez
  pub fn warm() -> Result<Rc<Gpu>, FxError>;  // thread-local tekil; yoksa oluşturur ve en pahalı kareyi ölçer
  pub fn release_if_idle(now: Instant);       // son kullanımdan 30 sn geçtiyse tekili bırakır
  impl Gpu {
      pub fn set_frames(&self, old: &SharedPixelBuffer<Rgba8Pixel>, new: Option<&SharedPixelBuffer<Rgba8Pixel>>);
      pub fn render(&self, surface: &wgpu::Surface<'_>, size: (u32, u32), t: f32) -> Result<(), FxError>;
      pub fn scale(&self) -> f32;             // 1.0 | 0.75 | 0.5
  }
  #[derive(Debug)] pub enum FxError { NoAdapter, Device(String), Surface(String), Lost }
  ```
  `new` henüz yoksa (`None`) `t_new` için `old` kullanılır; Görev 7 250 ms sonra yeniden çağırır.

- [ ] **Adım 1: Başarısız testleri yaz** (`gpu.rs` içinde; adaptör yoksa test `eprintln!` ile atlanır, başarısız
  sayılmaz):
  - `offscreen_last_frame_is_new_image`: 64×40 düz kırmızı `old`, düz mavi `new`; `t=3.9`'da ekran dışı bir dokuya
    çiz, geri oku: piksellerin %95'i maviye (b>200, r<60) yakın.
  - `offscreen_first_frame_is_old_image`: `t=0.0`'da piksellerin %95'i kırmızıya yakın.
  - `device_lost_marks_gpu_failed`: `render` `FxError::Lost` döndüğünde çağıran yolun `mark_failed()` çağırdığını ve
    sonra `available()==false` olduğunu, bir sahte hata enjeksiyonuyla (`#[cfg(test)] fn inject_lost()`) doğrula.
  - `scale_thresholds`: saf yardımcı `fn pick_scale(gpu_ms: Option<f32>) -> f32` — `None→1.0`, `9.9→1.0`,
    `10.1→0.75`, `18.1→0.5`.
  Ekran dışı çizim için `render`'ın içini `fn encode(&self, view: &wgpu::TextureView, size, t)` olarak ayır; test bunu
  kullanır.
- [ ] **Adım 2:** `cargo test -p vulu fx::gpu` → FAIL.
- [ ] **Adım 3: Uygula.** `wgpu::Instance::new` (Windows DX12; Linux Vulkan+GL), `PowerPreference::LowPower`,
  `Features::TIMESTAMP_QUERY` varsa iste. Isınmada t≈2.0 karesini 1 kez (sıcaklama) + 3 kez çizip zaman damgasıyla
  ortalama al, `pick_scale`. Ölçek < 1 ise ara dokuya ölçekli çizip yüzeye doğrusal büyüten ikinci bir basit geçiş.
  `device.set_device_lost_callback` → `mark_failed`. Wayland: `available()` `WAYLAND_DISPLAY` varsa ve
  `XDG_SESSION_TYPE=="wayland"` ise false.
- [ ] **Adım 4:** `cargo test -p vulu fx::gpu` → PASS (bu Windows makinesinde adaptör var; atlanmamalı).
- [ ] **Adım 5: Commit** `-- apps/vulu/src/fx/gpu.rs apps/vulu/Cargo.toml Cargo.lock`.

### Task 6: Efekt penceresi

**Dosyalar:**
- Oluştur: `apps/vulu/src/fx/overlay.rs`
- Oluştur: `apps/vulu/src/fx/sys.rs` (`os_animations_enabled() -> bool`: Windows'ta
  `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)`; diğerlerinde true)
- Değiştir: `apps/vulu/Cargo.toml` (`slint` özelliklerine `unstable-winit-030`; `windows-sys`'e
  `Win32_UI_WindowsAndMessaging`)
- Değiştir: `apps/vulu/src/main.rs` (Slint arka ucunu `slint::BackendSelector::new().backend_name("winit".into())
  .with_winit_custom_application_handler(overlay::Handler::default()).select()` ile, ilk pencere oluşturulmadan önce
  kur; `gpu` özelliği açıkken çizici adı femtovg kalır)

**Arayüzler:**
- Tüketir: Görev 5 `Gpu`, `warm`, `release_if_idle`, `mark_failed`, `FxError`.
- Üretir:
  ```rust
  pub struct Overlay; // thread-local durum: pencere, yüzey, başlangıç anı, bitince çağrılacak geri çağrı
  pub fn start(main: &slint::Window, old: SharedPixelBuffer<Rgba8Pixel>, on_end: Box<dyn FnOnce()>) -> Result<(), FxError>;
  pub fn set_new(new: SharedPixelBuffer<Rgba8Pixel>);
  pub fn stop();             // hemen bitir (idempotent)
  pub fn is_playing() -> bool;
  pub fn overlay_rect(inner_pos: PhysicalPosition<i32>, inner_size: PhysicalSize<u32>) -> (PhysicalPosition<i32>, PhysicalSize<u32>);
  pub struct Handler; impl slint::winit_030::CustomApplicationHandler for Handler { ... }
  ```
- Davranış (§2, §3):
  - `start`: `slint::winit_030::invoke_from_active_event_loop` içinde `WindowAttributes`: kenarsız, `visible(false)`,
    `skip_taskbar` (Windows `WindowAttributesExtWindows::with_skip_taskbar(true)` ve ana pencerenin HWND'sine
    `with_owner_window`), konum/boyut `overlay_rect`'ten (ana winit penceresinin `inner_position`/`inner_size`,
    `WinitWindowAccessor::with_winit_window`). Yüzey kurulur, ilk kare çizilir, **sonra** `set_visible(true)` ve
    `focus_window()`.
  - `Handler::window_event`: efekt penceresi kimliği için `MouseInput` basma / `KeyboardInput` basma → `stop()`,
    `RedrawRequested` → `t = başlangıçtan geçen`, `t >= 3.9` → `stop()`, değilse çiz + `request_redraw()`. Bu olaylar
    için `EventResult::PreventDefault`. Ana pencere kimliği için `Moved`, `Resized`, `Occluded(true)`, `CloseRequested`
    → `stop()` ve `Propagate`. `Focused(false)` ana pencereden ve efekt penceresinden geldiğinde, 50 ms içinde hiçbirine
    odak dönmezse `stop()`.
  - `stop`: pencereyi ve yüzeyi bırak, ana pencereyi odakla, `on_end()` çağır, 30 sn sonra `release_if_idle` için
    `slint::Timer::single_shot`.
  - `render` hata dönerse: `Lost` → `mark_failed()`; hepsinde `stop()`.

- [ ] **Adım 1: Başarısız testleri yaz:**
  - `overlay_rect_uses_physical_pixels`: `(PhysicalPosition(100,50), PhysicalSize(1320,810))` → aynısı (ölçek
    uygulanmaz, iç alan aynen).
  - `stop_is_idempotent_and_calls_on_end_once`: test durumunda `start` yerine `#[cfg(test)] fn fake_start(on_end)`
    ile kur, `stop(); stop();` → sayaç 1.
  - `ends_on_main_hidden`: `Handler`'ın saf karar yardımcısı `fn main_event_ends(e: &WindowEvent) -> bool` için
    `Moved`, `Resized`, `Occluded(true)`, `CloseRequested` → true; `CursorMoved` → false.
  - `sys.rs`: `os_animations_enabled()` paniklemeden bir bool döner.
- [ ] **Adım 2:** `cargo test -p vulu fx::overlay fx::sys` → FAIL.
- [ ] **Adım 3: Uygula.**
- [ ] **Adım 4:** `cargo test -p vulu` → yeni testler PASS. `cargo build -p vulu` ve `cargo build -p vulu --release`
  temiz; launcher normal açılıyor (açılış animasyonu, giriş, ana ekran değişmedi — kısa elle kontrol).
- [ ] **Adım 5: Commit** `-- apps/vulu/src/fx apps/vulu/src/main.rs apps/vulu/Cargo.toml Cargo.lock`.

### Task 7: Seçime bağlama ve ısıtma

**Dosyalar:**
- Oluştur: `apps/vulu/src/fx/trigger.rs` (seçimi efekte bağlayan ince katman; son koridor zamanları
  `HashMap<String, Instant>`)
- Değiştir: `apps/vulu/src/main.rs` (`on_select`, yeni `on_pack_hover`)
- Değiştir: `apps/vulu/ui/home.slint` (`callback pack-hover(int)`: paket kartının `TouchArea`sında `has-hover`
  true olduğunda), `apps/vulu/ui/main.slint` (ileti)

**Arayüzler:**
- Tüketir: Görev 1 `decide`/`FxInput`/`FxKind`; Görev 5 `available`, `warm`; Görev 6 `start`, `set_new`,
  `is_playing`; Görev 3 `scene-tick`; `os_animations_enabled`.
- Üretir: `pub fn on_select(ui: &MainWindow, h: &RefCell<Home>, i: usize, apply: impl FnOnce())` ve
  `pub fn on_hover(h: &Home, i: usize)`.
- Akış (§2): `on_select` içinde, `apply` (mevcut `act(...)` çağrısı) **öncesinde** `ui.window().take_snapshot()` (eski),
  `FxInput` doldurulur (`prev` = mevcut seçili klasör, `next` = `h.instances.get(i)`), `apply()`, sonra karar:
  - `Corridor`: `overlay::start(..., old, on_end)`; `slint::Timer::single_shot(250ms, ...)` ile
    `take_snapshot()` → `overlay::set_new`; son koridor zamanını kaydet. `start` hata verirse `Plain`'e düş.
  - `Plain`: `ui.set_scene_tick(ui.get_scene_tick() + 1)`.
  - `None`: hiçbir şey.
  - Tema eşlemesi (§8): `Corridor` kararı `fn effect_for_theme(theme: &str) -> Option<Effect>` üzerinden geçer;
    bugün `"vulu" → Some(Effect::Corridor)`, diğerleri `None` (→ `Plain`). Tema adı şimdilik sabit `"vulu"`.
    Test: `theme_mapping_vulu_is_corridor_other_is_none`.
  - `on_hover`: paket paylaşımlıysa, `available()` ve ayar açıksa ve oynayan efekt yoksa, bir sonraki olay turunda
    `warm()` (sonucu yoksay, hata → `mark_failed`); 30 sn sonra `release_if_idle`.

- [ ] **Adım 1: Başarısız testleri yaz** (`trigger.rs`, saf kısım: `fn build_input(...) -> FxInput` ve son-zaman
  tablosu):
  - `second_select_while_playing_is_plain`: `playing=true` geçirilince karar `Plain`.
  - `records_corridor_time_per_folder`: `record("b", t0)`, `since("b", t0+10s) == Some(10s)`, `since("c", …) == None`.
  - `startup_selection_not_user_initiated`: `render`/yenileme yolundan gelen seçim `user_initiated=false` üretir
    (yalnız `on_select` true geçirir).
- [ ] **Adım 2:** `cargo test -p vulu fx::trigger` → FAIL.
- [ ] **Adım 3: Uygula.**
- [ ] **Adım 4:** `cargo test -p vulu` → PASS (bilinen iki hariç). `cargo build -p vulu --release` temiz.
- [ ] **Adım 5: Elle doğrula (Windows):** `VULU_DEV_SCREEN=2` yetmez; gerçek giriş ya da paylaşımlı paket içeren
  test verisiyle aç. Kontrol listesi: vulu paketine tıkla → koridor; tıkla/tuşla atla; 10 dk içinde aynı pakete dön →
  sade; normal pakete geç → sade; efekt sırasında pencereyi sürükle → biter; küçült → biter; ayarı "Sade"ye al →
  sade; Windows "animasyonları göster" kapalı → sade; %150 ölçekte hizalama; efektte ana pencereyi kapat → süreç
  çıkar. Her biri için sonuç not edilir (Görev 8'deki belgeye).
- [ ] **Adım 6: Commit** `-- apps/vulu/src/fx apps/vulu/src/main.rs apps/vulu/ui/home.slint apps/vulu/ui/main.slint`.

### Task 8: Ölçüm ve kayıt

**Dosyalar:**
- Oluştur: `docs/measurements/fx.md`
- Oluştur (isteğe bağlı, ölçüm kolaylığı): `VULU_FX_PROBE=1` ortam değişkeniyle efekt sırasında kare ve ekran kartı
  sürelerini `eprintln!` eden kod, `fx/gpu.rs` içinde (yalnız ortam değişkeni varken)

- [ ] **Adım 1: Ölç** (bu PC, `--release`), §9: ikili boyutu (önce/sonra), efekt sırasında kare süresi ortalama ve
  en kötü %5 (880×540 ve ekranı kaplayan pencere), işlemci kullanımı, bellek (boşta / efekt sırasında / efektten
  30 sn sonra / yalnız üstüne gelip tıklamadan 30 sn sonra), tıklamadan ilk kareye süre (ısıtmalı ve ısıtmasız).
  Bellek için Görev Yöneticisi "Bellek (etkin özel çalışma kümesi)" ve "Kaydedilen boyut"; ikisi de yazılır.
- [ ] **Adım 2: Yaz:** ölçümler, Görev 7'nin elle kontrol listesinin sonuçları ve uyarlanır ölçeğin bu makinede
  seçtiği değer. Bellek farkı kullanıcıya gösterilecek (tasarıma göre kabul kararı onun).
- [ ] **Adım 3: Commit** `-- docs/measurements/fx.md apps/vulu/src/fx/gpu.rs`.
