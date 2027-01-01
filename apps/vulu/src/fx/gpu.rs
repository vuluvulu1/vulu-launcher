//! Ekran kartı tarafı: wgpu cihazı, ısınma, koridorun çizimi, uyarlanır çözünürlük, cihaz kaybı (tasarım §4).
//!
//! Yaşam döngüsü:
//! - `warm_in_background()` (fare bir vulu paketinin ya da temanın üstüne gelince, `trigger::hint`) bütün `Gpu`yu bir işçi iş parçacığında kurar
//!   (wgpu `Device`/`Queue` Send+Sync), sonra `slint::invoke_from_event_loop` ile arayüz iş parçacığındaki tekile koyar.
//! - `warm()` (tıklamada) tekili verir; arka planda bir ısınma sürüyorsa onu bekler, yoksa kendisi kurar.
//! - `release()` efektten kısa süre sonra (ya da pencere gizlenince, oyun açılınca) tekili bırakır; boştayken ~180 MB geri gelir.
//! - Cihaz kaybı ya da herhangi bir wgpu hatası → `mark_failed()`; oturumun geri kalanında sade geçiş.
//!
//! Renk uzayı: taslak gamma uzayında çalışır. Dokular `Rgba8Unorm` (sRGB değil), hedef görünümü de sRGB olmayan
//! biçimdedir; böylece bayt değerleri olduğu gibi shader'a girer ve olduğu gibi ekrana çıkar.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use slint::{Rgba8Pixel, SharedPixelBuffer};
use wgpu::util::DeviceExt as _;

use super::{KORIDOR_WGSL, KUANTUM_WGSL, MASK_PNG, YAZI_PNG};

/// Bir temanın efekt takımı: gölgelendiricisi ve yazı dokusu. Aynı anda yalnız biri ekran kartında durur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kit {
    /// vulu: malikâne koridoru.
    Koridor,
    /// Kuantum: ışık heykeli ve açılış.
    Kuantum,
}

/// Isınmada ölçülen kare zamanı (koridorun en pahalı anı: yazı ve meşaleler).
const MEASURE_T: f32 = 2.0;
/// Ölçüm hedefi: tam ekran 1080p (en kötü yaygın durum).
const MEASURE_SIZE: (u32, u32) = (1920, 1080);
/// Ölçümde ısıtma (1) + ölçülen (3) çizim.
const MEASURE_RUNS: u32 = 4;
/// Kare dokularının, ara dokunun ve ekran dışı ölçüm hedefinin biçimi (gamma uzayı, sRGB değil).
const FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Ölçek < 1 iken ara dokuyu hedefe doğrusal büyüten basit geçiş.
const BLIT_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

struct V {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> V {
    var p = array<vec2<f32>, 3>(vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    var o: V;
    o.pos = vec4(p[vi], 0., 1.);
    o.uv = vec2(p[vi].x * .5 + .5, .5 - p[vi].y * .5);
    return o;
}

@fragment
fn fs_main(v: V) -> @location(0) vec4<f32> {
    return textureSampleLevel(src, samp, v.uv, 0.);
}
"#;

#[derive(Debug)]
pub enum FxError {
    NoAdapter,
    Device(String),
    Surface(String),
    Lost,
}

impl std::fmt::Display for FxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FxError::NoAdapter => write!(f, "ekran kartı adaptörü yok"),
            FxError::Device(m) => write!(f, "cihaz: {m}"),
            FxError::Surface(m) => write!(f, "yüzey: {m}"),
            FxError::Lost => write!(f, "cihaz kayboldu"),
        }
    }
}

// ---- oturum boyu başarısızlık bayrağı ----
// Testler paralel koştuğu için orada iş parçacığına özel; uygulamada süreç geneli.

#[cfg(not(test))]
static FAILED: AtomicBool = AtomicBool::new(false);

#[cfg(not(test))]
fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

#[cfg(not(test))]
fn set_failed() {
    FAILED.store(true, Ordering::Relaxed);
}

#[cfg(test)]
thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
fn failed() -> bool {
    FAILED.with(Cell::get)
}

#[cfg(test)]
fn set_failed() {
    FAILED.with(|f| f.set(true));
}

/// Bu oturumda başarısızlık yoksa ve Wayland değilse true.
pub fn available() -> bool {
    !failed() && !is_wayland()
}

fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland")
}

/// Bir daha denenmez; elde tutulan tekil de bırakılır (arayüz iş parçacığında çağrıldıysa).
pub fn mark_failed() {
    if !failed() {
        tracing::warn!("paket geçişi efekti: ekran kartı bu oturumda devre dışı");
    }
    set_failed();
    // `try_with`: iş parçacığı kapanırken ya da başka iş parçacığından çağrılınca sessizce geçer
    let _ = SLOT.try_with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            *s = None;
        }
    });
}

// ---- tekil ----

thread_local! {
    /// Arayüz iş parçacığındaki tekil.
    static SLOT: RefCell<Option<Rc<Gpu>>> = const { RefCell::new(None) };
}

/// Arka planda süren ısınmanın sonucu (işçi doldurur, `warm()` ya da olay döngüsü alır).
type Pending = Arc<(Mutex<Option<Result<Gpu, FxError>>>, Condvar)>;
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// Takım başına ölçülen çizim süresi (ms).
static MEASURED: Mutex<[Option<f32>; 2]> = Mutex::new([None; 2]);

/// Tekili verir; yoksa oluşturur (arka planda kuruluyorsa onu bekler) ve en pahalı kareyi ölçer.
pub fn warm(kit: Kit) -> Result<Rc<Gpu>, FxError> {
    if !available() {
        return Err(FxError::Device("bu oturumda kullanılamaz".into()));
    }
    if let Some(g) = SLOT.with(|s| s.borrow().clone()).filter(|g| g.kit == kit) {
        return Ok(g);
    }
    let pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner).take();
    let result = match pending {
        Some(p) => {
            let (lock, cv) = &*p;
            let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(r) = guard.take() {
                    // tema arada değiştiyse gelen takım işe yaramaz
                    break if r.as_ref().is_ok_and(|g| g.kit != kit) { Gpu::new(kit) } else { r };
                }
                guard = cv.wait(guard).unwrap_or_else(PoisonError::into_inner);
            }
        }
        None => Gpu::new(kit),
    };
    install(result)
}

/// Tekil kurulu mu (bekletmeden). `overlay::start` buna bakar; kurulu değilse engelleyici `warm()` yoluna girilmez.
pub fn installed(kit: Kit) -> bool {
    available() && SLOT.with(|s| s.borrow().as_ref().is_some_and(|g| g.kit == kit))
}

/// Bütün `Gpu`yu bir işçi iş parçacığında kurar, sonra arayüz iş parçacığındaki tekile koyar.
/// Zaten hazırsa ya da kuruluyorsa bir şey yapmaz. Slint olay döngüsü gerektirir (testlerde çağrılmaz).
pub fn warm_in_background(kit: Kit) {
    if !available() || installed(kit) {
        return;
    }
    let p: Pending = {
        let mut g = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        if g.is_some() {
            return;
        }
        let p = Pending::default();
        *g = Some(p.clone());
        p
    };
    let worker = p.clone();
    let spawned = std::thread::Builder::new().name("fx-gpu-isinma".into()).spawn(move || {
        // wgpu içinde panik olursa `warm()` sonsuza dek beklemesin
        let r = std::panic::catch_unwind(move || Gpu::new(kit)).unwrap_or_else(|_| Err(FxError::Device("ısınmada panik".into())));
        *worker.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(r);
        worker.1.notify_all();
        let _ = slint::invoke_from_event_loop(move || {
            // bu ısınma hâlâ bekleyen ısınmaysa (arada `warm()` almadıysa) tekile koy
            let mine = {
                let mut g = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
                match &*g {
                    Some(q) if Arc::ptr_eq(q, &worker) => g.take(),
                    _ => None,
                }
            };
            if let Some(p) = mine
                && let Some(r) = p.0.lock().unwrap_or_else(PoisonError::into_inner).take()
            {
                install_background(r);
            }
        });
    });
    if spawned.is_err() {
        PENDING.lock().unwrap_or_else(PoisonError::into_inner).take();
    }
}

fn install(result: Result<Gpu, FxError>) -> Result<Rc<Gpu>, FxError> {
    match result {
        Ok(g) => {
            let g = Rc::new(g);
            SLOT.with(|s| *s.borrow_mut() = Some(g.clone()));
            Ok(g)
        }
        Err(e) => {
            tracing::warn!("paket geçişi efekti: ekran kartı hazırlanamadı: {e}");
            mark_failed();
            Err(e)
        }
    }
}

/// Arka plan ısınmasının sonucu olay döngüsüne vardığında: arada başarısızlık işaretlendiyse kurulmaz, bırakılır.
fn install_background(result: Result<Gpu, FxError>) {
    if !available() {
        tracing::debug!("paket geçişi efekti: geç gelen ısınma bırakıldı (ekran kartı devre dışı)");
        return;
    }
    let _ = install(result);
}

/// Tekili bırakır; efekt hâlâ tutuyorsa bırakmaz.
pub fn release() {
    SLOT.with(|s| {
        let mut s = s.borrow_mut();
        if s.as_ref().is_some_and(|g| Rc::strong_count(g) == 1) {
            tracing::debug!("paket geçişi efekti: ekran kartı bırakıldı");
            *s = None;
        }
    });
}

/// Ekran kartı çizim süresinden (ms) çözünürlük ölçeği; ölçüm yoksa uyarlama yok.
fn pick_scale(gpu_ms: Option<f32>) -> f32 {
    match gpu_ms {
        Some(ms) if ms > 18.0 => 0.5,
        Some(ms) if ms > 10.0 => 0.75,
        _ => 1.0,
    }
}

/// Ölçüm `MEASURE_SIZE`'da yapılır; çizim süresi piksel sayısıyla orantılı varsayılıp hedef boyuta göre ölçek seçilir.
fn scale_for(gpu_ms: Option<f32>, size: (u32, u32)) -> f32 {
    let measured = (MEASURE_SIZE.0 * MEASURE_SIZE.1) as f32;
    pick_scale(gpu_ms.map(|ms| ms * (size.0 as f32 * size.1 as f32) / measured))
}

/// Takımın iki dokusu (ikisi de `w`×`h`): koridorda yazı maskesi ve kabartması, Kuantum'da el yazısı (ikincisi boş).
#[derive(Clone)]
struct Art {
    mask: Vec<u8>,
    emboss: Vec<u8>,
    w: u32,
    h: u32,
}

fn art(kit: Kit) -> Result<Art, FxError> {
    match kit {
        Kit::Koridor => {
            let (mask, w, h) = decode_mask()?;
            let emboss = super::emboss::emboss(&mask, w, h);
            Ok(Art { mask, emboss, w, h })
        }
        Kit::Kuantum => {
            let img = image::load_from_memory(YAZI_PNG).map_err(|e| FxError::Device(format!("yazı: {e}")))?.to_rgba8();
            let (w, h) = img.dimensions();
            Ok(Art { mask: img.into_raw(), emboss: Vec::new(), w, h })
        }
    }
}

fn make_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn decode_mask() -> Result<(Vec<u8>, u32, u32), FxError> {
    let img = image::load_from_memory(MASK_PNG).map_err(|e| FxError::Device(format!("maske: {e}")))?;
    let l = img.to_luma8();
    let (w, h) = l.dimensions();
    Ok((l.into_raw(), w, h))
}

/// Shader'ın tek biçimli arabelleği (48 bayt): res@0, t@8, scale@12, mask_aspect@16, mode@20, dpi@24.
fn params_bytes(res: (u32, u32), t: f32, scale: f32, mask_aspect: f32, (mode, dpi): (u32, f32)) -> [u8; 48] {
    let mut f = [0f32; 12];
    f[0] = res.0 as f32;
    f[1] = res.1 as f32;
    f[2] = t;
    f[3] = scale;
    f[4] = mask_aspect;
    f[5] = mode as f32;
    f[6] = dpi;
    let mut out = [0u8; 48];
    for (i, v) in f.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Çizim sabiti kadar üste karışır (`pass`teki `over`).
const FADE: wgpu::BlendState = {
    let c = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Constant,
        dst_factor: wgpu::BlendFactor::OneMinusConstant,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState { color: c, alpha: c }
};

/// Koridorun çizildiği ara doku (hedef boyutu × ölçek) ve onu hedefe kopyalayan/büyüten bağlama.
struct Inter {
    size: (u32, u32),
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

pub struct Gpu {
    kit: Kit,
    /// Takımın hangi efekti çizilecek ve pencerenin ölçeği.
    play: Cell<(u32, f32)>,
    /// Efekt erken bitirilirken yeni ekranın üste ne kadar karıştığı (0 … 1).
    fade: Cell<f32>,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    blit_module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    blit_layout: wgpu::BindGroupLayout,
    blit_pipe_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    mask: wgpu::TextureView,
    emboss: wgpu::TextureView,
    mask_aspect: f32,
    /// Kare verilmeden çizilirse (ölçüm) kullanılan 1×1 siyah.
    blank: wgpu::TextureView,
    /// Koridor boru hattı: yalnız ara doku biçimi (`FRAME_FORMAT`) için, ısınmada bir kez derlenir.
    pipeline: wgpu::RenderPipeline,
    /// Ara dokuyu hedefe kopyalayan küçük boru hatları, hedef biçimi başına (yüzey biçimi ancak sonra bilinir).
    blit_pipelines: RefCell<HashMap<(wgpu::TextureFormat, bool), wgpu::RenderPipeline>>,
    old: RefCell<Option<wgpu::TextureView>>,
    new: RefCell<Option<wgpu::TextureView>>,
    bind: RefCell<Option<wgpu::BindGroup>>,
    inter: RefCell<Option<Inter>>,
    /// Bir sonraki karede yüzey yeniden yapılandırılsın (Suboptimal).
    reconfigure: Cell<bool>,
    /// Cihaz kaybı ya da yakalanmamış wgpu hatası (başka iş parçacığından gelebilir).
    lost: Arc<AtomicBool>,
    gpu_ms: Option<f32>,
    /// Son çizilen boyut için seçilen ölçek.
    scale: Cell<f32>,
    /// Testte ölçeği zorlamak için.
    forced_scale: Option<f32>,
}

impl Gpu {
    /// Maskeyi çözer, kabartmayı üretir, cihazı kurar ve ölçer. İşlemci kopyaları yüklemeden sonra bırakılır.
    fn new(kit: Kit) -> Result<Gpu, FxError> {
        let started = Instant::now();
        // dokular, ekran kartı kurulurken ve gölgelendirici derlenirken ayrı iş parçacığında hazırlanır
        let art = std::thread::spawn(move || art(kit));
        let g = Gpu::build(kit, || art.join().unwrap_or_else(|_| Err(FxError::Device("doku hazırlanamadı".into()))))?;
        tracing::info!(
            "{kit:?} efektleri: ekran kartı hazır ({:?}), {:.0} ms, çizim {:?} ms → ölçek {}",
            g.adapter.get_info().backend,
            started.elapsed().as_secs_f32() * 1000.0,
            g.gpu_ms,
            g.scale()
        );
        Ok(g)
    }

    fn build(kit: Kit, art: impl FnOnce() -> Result<Art, FxError>) -> Result<Gpu, FxError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::VULKAN | wgpu::Backends::GL
        };
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|_| FxError::NoAdapter)?;
        let features = adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("vulu fx"),
            required_features: features,
            // büyük pencere/yüksek DPI için adaptörün doku sınırları
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| FxError::Device(e.to_string()))?;

        let lost = Arc::new(AtomicBool::new(false));
        {
            let lost = lost.clone();
            device.set_device_lost_callback(move |reason, msg| {
                // `Destroyed` bizim bırakmamız; yalnız beklenmeyen kayıp başarısızlıktır
                if reason == wgpu::DeviceLostReason::Unknown {
                    tracing::warn!("paket geçişi efekti: ekran kartı cihazı kayboldu: {msg}");
                    lost.store(true, Ordering::Relaxed);
                    mark_failed();
                }
            });
        }
        {
            let lost = lost.clone();
            // varsayılan işleyici panikler; burada efekt biter, uygulama sürer
            device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
                tracing::error!("paket geçişi efekti: wgpu hatası: {e}");
                #[cfg(test)]
                eprintln!("wgpu hatası: {e}");
                lost.store(true, Ordering::Relaxed);
            }));
        }

        let desc = wgpu::ShaderModuleDescriptor {
            label: Some("koridor"),
            source: wgpu::ShaderSource::Wgsl(
                match kit {
                    Kit::Koridor => KORIDOR_WGSL,
                    Kit::Kuantum => KUANTUM_WGSL,
                }
                .into(),
            ),
        };
        // SAFETY: gölgelendirici uygulamanın kendi sabit metni; döngülerinin sınırı sabit, dizi erişimi yalnız köşe
        // numarasıyla (0–2). wgpu'nun eklediği döngü sayaçları derlemeyi uzatır.
        let module = unsafe { device.create_shader_module_trusted(desc, wgpu::ShaderRuntimeChecks::unchecked()) };
        let blit_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("büyütme"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });

        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koridor"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(48),
                    },
                    count: None,
                },
                tex_entry(1),
                tex_entry(2),
                tex_entry(3),
                tex_entry(4),
                sampler_entry(5),
            ],
        });
        let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("koridor"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("büyütme"),
            entries: &[tex_entry(0), sampler_entry(1)],
        });
        let blit_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("büyütme"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("doğrusal"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Params"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let upload = |label, format, (tw, th): (u32, u32), data: &[u8]| {
            device
                .create_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: tw, height: th, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    data,
                )
                .create_view(&Default::default())
        };
        // büyük shader tıklamada değil burada, tek kez derlenir (kopyalama boru hatları küçük, ilk karede)
        let pipeline = make_pipeline(&device, "koridor", &pipe_layout, &module, FRAME_FORMAT, None);
        let art = art()?;
        let (w, h) = (art.w, art.h);
        let blank = upload("boş", FRAME_FORMAT, (1, 1), &[0, 0, 0, 255]);
        let (mask_view, emboss_view) = match kit {
            Kit::Koridor => (
                upload("maske", wgpu::TextureFormat::R8Unorm, (w, h), &art.mask),
                upload("kabartma", wgpu::TextureFormat::Rgba8Unorm, (w, h), &art.emboss),
            ),
            Kit::Kuantum => (upload("yazı", wgpu::TextureFormat::Rgba8Unorm, (w, h), &art.mask), blank.clone()),
        };

        let mut g = Gpu {
            kit,
            play: Cell::new((1, 1.0)),
            fade: Cell::new(0.0),
            instance,
            adapter,
            device,
            queue,
            blit_module,
            layout,
            blit_layout,
            blit_pipe_layout,
            sampler,
            params,
            mask: mask_view,
            emboss: emboss_view,
            mask_aspect: w as f32 / h as f32,
            blank,
            pipeline,
            blit_pipelines: RefCell::default(),
            old: RefCell::default(),
            new: RefCell::default(),
            bind: RefCell::default(),
            inter: RefCell::default(),
            reconfigure: Cell::new(false),
            lost,
            gpu_ms: None,
            scale: Cell::new(1.0),
            forced_scale: None,
        };
        // ölçüm oturumda bir kez: ekran kartı her gerektiğinde yeniden kurulur
        let slot = kit as usize;
        let known = MEASURED.lock().unwrap_or_else(PoisonError::into_inner)[slot];
        g.gpu_ms = known.or_else(|| g.measure());
        MEASURED.lock().unwrap_or_else(PoisonError::into_inner)[slot] = g.gpu_ms;
        g.scale.set(scale_for(g.gpu_ms, MEASURE_SIZE));
        g.check_lost()?;
        Ok(g)
    }

    /// Çizilecek efekt (gölgelendiricideki `mode`) ve pencerenin ölçeği.
    pub fn set_play(&self, mode: u32, dpi: f32) {
        self.play.set((mode, dpi));
        self.fade.set(0.0);
    }

    /// Yeni ekran efektin üstünde bu kadar görünür (0 … 1). Yeni kare yokken etkisizdir.
    pub fn set_fade(&self, k: f32) {
        self.fade.set(k.clamp(0.0, 1.0));
    }

    /// Pencere yüzeyi bu örnekle oluşturulur (`instance().create_surface(...)`).
    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    /// 1.0 | 0.75 | 0.5: son çizilen boyut için (henüz çizilmediyse 1920×1080 için).
    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    /// Isınmada ölçülen ekran kartı çizim süresi (1080p, t=2,0); zaman damgası yoksa `None`.
    #[cfg(test)]
    pub fn measured_ms(&self) -> Option<f32> {
        self.gpu_ms
    }

    fn check_lost(&self) -> Result<(), FxError> {
        if self.lost.load(Ordering::Relaxed) {
            mark_failed();
            return Err(FxError::Lost);
        }
        Ok(())
    }

    #[cfg(test)]
    fn inject_lost(&self) {
        self.lost.store(true, Ordering::Relaxed);
    }

    /// Eski ve yeni kareyi yükler. `new` henüz yoksa `t_new` için `old` kullanılır.
    pub fn set_frames(&self, old: &SharedPixelBuffer<Rgba8Pixel>, new: Option<&SharedPixelBuffer<Rgba8Pixel>>) {
        self.upload_frame(&self.old, Some(old));
        self.upload_frame(&self.new, new);
        self.bind.borrow_mut().take();
    }

    /// Efekt bitince kare dokularını ve ara dokuyu bırakır (efektler arasında ekran belleği tutulmasın).
    /// Cihaz, boru hatları ve maske/kabartma dokuları kalır.
    pub fn clear_frames(&self) {
        self.bind.borrow_mut().take();
        self.old.borrow_mut().take();
        self.new.borrow_mut().take();
        self.inter.borrow_mut().take();
    }

    /// Her çağrıda yeniden yükler (işaretçi karşılaştırmalı önbellek ABA riski taşırdı).
    fn upload_frame(&self, slot: &RefCell<Option<wgpu::TextureView>>, buf: Option<&SharedPixelBuffer<Rgba8Pixel>>) {
        let Some(buf) = buf else {
            slot.borrow_mut().take();
            return;
        };
        let (w, h) = (buf.width().max(1), buf.height().max(1));
        let view = if buf.width() == 0 || buf.height() == 0 {
            self.blank.clone()
        } else {
            self.device
                .create_texture_with_data(
                    &self.queue,
                    &wgpu::TextureDescriptor {
                        label: Some("kare"),
                        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: FRAME_FORMAT,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    buf.as_bytes(),
                )
                .create_view(&Default::default())
        };
        *slot.borrow_mut() = Some(view);
    }

    fn bind_group(&self) -> wgpu::BindGroup {
        if let Some(b) = self.bind.borrow().as_ref() {
            return b.clone();
        }
        let old = self.old.borrow();
        let new = self.new.borrow();
        let old_view = old.as_ref().unwrap_or(&self.blank);
        let new_view = new.as_ref().unwrap_or(old_view);
        let b = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("koridor"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(old_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(new_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.mask) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.emboss) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        *self.bind.borrow_mut() = Some(b.clone());
        b
    }

    fn blit_pipeline(&self, format: wgpu::TextureFormat, fade: bool) -> wgpu::RenderPipeline {
        if let Some(p) = self.blit_pipelines.borrow().get(&(format, fade)) {
            return p.clone();
        }
        let p = make_pipeline(&self.device, "büyütme", &self.blit_pipe_layout, &self.blit_module, format, fade.then_some(FADE));
        self.blit_pipelines.borrow_mut().insert((format, fade), p.clone());
        p
    }

    fn blit_bind(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("büyütme"),
            layout: &self.blit_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        })
    }

    fn inter(&self, size: (u32, u32)) -> (wgpu::TextureView, wgpu::BindGroup) {
        if let Some(i) = self.inter.borrow().as_ref()
            && i.size == size
        {
            return (i.view.clone(), i.bind.clone());
        }
        let view = self
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("ara doku"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FRAME_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let bind = self.blit_bind(&view);
        *self.inter.borrow_mut() = Some(Inter { size, view: view.clone(), bind: bind.clone() });
        (view, bind)
    }

    /// `over`: temizlemeden, hedefin üstüne bu kadar karıştırarak (`FADE`).
    fn pass(
        enc: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        bind: &wgpu::BindGroup,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        over: Option<f32>,
    ) {
        let load = if over.is_some() { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::BLACK) };
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamps,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(pipeline);
        rp.set_bind_group(0, bind, &[]);
        if let Some(k) = over.map(f64::from) {
            rp.set_blend_constant(wgpu::Color { r: k, g: k, b: k, a: k });
        }
        rp.draw(0..3, 0..1);
    }

    /// `render`'ın içi: `view`'a (biçimi `format`, boyutu `size`) `t` anını çizen komutlar.
    /// Koridor her zaman ara dokuya çizilir (ölçek 1'de tam boyut, değilse ölçekli; ölçek hedef boyuttan seçilir),
    /// sonra küçük bir geçiş onu hedefe doğrusal kopyalar/büyütür. Böylece büyük shader tek biçim için derlenir.
    fn encode(
        &self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        t: f32,
    ) -> Result<wgpu::CommandBuffer, FxError> {
        self.check_lost()?;
        let size = (size.0.max(1), size.1.max(1));
        let scale = self.forced_scale.unwrap_or_else(|| scale_for(self.gpu_ms, size));
        self.scale.set(scale);
        let max = self.device.limits().max_texture_dimension_2d;
        let s = |v: u32| ((v as f32 * scale).round() as u32).clamp(1, max);
        let small = (s(size.0), s(size.1));
        self.queue.write_buffer(&self.params, 0, &params_bytes(small, t, scale, self.mask_aspect, self.play.get()));
        let bind = self.bind_group();
        let (inter_view, inter_bind) = self.inter(small);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("koridor") });
        Self::pass(&mut enc, &inter_view, &self.pipeline, &bind, None, None);
        Self::pass(&mut enc, view, &self.blit_pipeline(format, false), &inter_bind, None, None);
        // erken bitiş: yeni ekran tam çözünürlükte üste karışır
        let fade = self.fade.get();
        if fade > 0.0
            && let Some(new) = self.new.borrow().as_ref()
        {
            Self::pass(&mut enc, view, &self.blit_pipeline(format, true), &self.blit_bind(new), None, Some(fade));
        }
        Ok(enc.finish())
    }

    /// Koridorun en pahalı anını (t≈2,0) 1 kez ısıtma + 3 kez ölçerek çizer; ekran kartı süresinin ortalaması (ms).
    /// Zaman damgası sorgusu yoksa `None` (uyarlama yapılmaz).
    fn measure(&self) -> Option<f32> {
        if !self.device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let period = self.queue.get_timestamp_period();
        if period <= 0.0 {
            return None;
        }
        let (w, h) = MEASURE_SIZE;
        let max = self.device.limits().max_texture_dimension_2d;
        let (w, h) = (w.min(max), h.min(max));
        let target = self
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("ölçüm hedefi"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FRAME_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let count = MEASURE_RUNS * 2;
        let qs = self.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("ölçüm"),
            ty: wgpu::QueryType::Timestamp,
            count,
        });
        let bytes = count as u64 * 8;
        let resolve = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ölçüm çözüm"),
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ölçüm okuma"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&self.params, 0, &params_bytes((w, h), MEASURE_T, 1.0, self.mask_aspect, self.play.get()));
        let bind = self.bind_group();
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ölçüm") });
        for i in 0..MEASURE_RUNS {
            let ts = wgpu::RenderPassTimestampWrites {
                query_set: &qs,
                beginning_of_pass_write_index: Some(i * 2),
                end_of_pass_write_index: Some(i * 2 + 1),
            };
            Self::pass(&mut enc, &target, &self.pipeline, &bind, Some(ts), None);
        }
        enc.resolve_query_set(&qs, 0..count, &resolve, 0);
        enc.copy_buffer_to_buffer(&resolve, 0, &read, 0, bytes);
        self.queue.submit([enc.finish()]);
        read.map_async(wgpu::MapMode::Read, .., |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let ticks: Vec<u64> = {
            let data = read.get_mapped_range(..).ok()?;
            data.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect()
        };
        read.unmap();
        // ilk çizim ısıtma; geri kalanların ortalaması
        let mut sum = 0.0f64;
        for i in 1..MEASURE_RUNS as usize {
            let (a, b) = (ticks[i * 2], ticks[i * 2 + 1]);
            if b <= a {
                return None;
            }
            sum += (b - a) as f64 * period as f64 / 1e6;
        }
        Some((sum / (MEASURE_RUNS - 1) as f64) as f32)
    }

    /// Yüzeye `t` anını çizip sunar. Yüzey bu `Gpu`nun örneğiyle oluşturulmuş olmalı; gerekirse burada yapılandırılır
    /// (sRGB olmayan görünüm, Fifo). Örtülü/zaman aşımı karede sessizce geçer.
    pub fn render(&self, surface: &wgpu::Surface<'_>, size: (u32, u32), t: f32) -> Result<(), FxError> {
        self.check_lost()?;
        let size = (size.0.max(1), size.1.max(1));
        let view_format = self.configure(surface, size, false)?;
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.reconfigure.set(true);
                f
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return Ok(()),
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.configure(surface, size, true)?;
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Lost => return Err(FxError::Surface("yüzey kayboldu".into())),
            wgpu::CurrentSurfaceTexture::Validation => return Err(FxError::Surface("doğrulama hatası".into())),
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(view_format),
            ..Default::default()
        });
        let cb = self.encode(&view, view_format, size, t)?;
        self.queue.submit([cb]);
        self.queue.present(frame);
        self.check_lost()
    }

    /// Yüzeyi gerekiyorsa yapılandırır; çizimde kullanılacak (sRGB olmayan) görünüm biçimini döndürür.
    fn configure(&self, surface: &wgpu::Surface<'_>, size: (u32, u32), force: bool) -> Result<wgpu::TextureFormat, FxError> {
        let force = force || self.reconfigure.replace(false);
        if !force
            && let Some(c) = surface.get_configuration()
            && (c.width, c.height) == size
        {
            return Ok(c.format.remove_srgb_suffix());
        }
        let caps = surface.get_capabilities(&self.adapter);
        let is8 = |f: wgpu::TextureFormat| {
            matches!(f.remove_srgb_suffix(), wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm)
        };
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| is8(*f) && !f.is_srgb())
            .or_else(|| caps.formats.iter().copied().find(|f| is8(*f)))
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| FxError::Surface("yüzey bu adaptörle uyumsuz".into()))?;
        let view_format = format.remove_srgb_suffix();
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            wgpu::CompositeAlphaMode::Auto
        };
        surface.configure(
            &self.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width: size.0,
                height: size.1,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode,
                view_formats: if view_format == format { vec![] } else { vec![view_format] },
            },
        );
        Ok(view_format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    /// Maske + kabartma işlemcide bir kez (hata ayıklama derlemesinde kabartma birkaç saniye sürer).
    fn test_gpu() -> Option<Gpu> {
        static DATA: OnceLock<Art> = OnceLock::new();
        built(Gpu::build(Kit::Koridor, || Ok(DATA.get_or_init(|| art(Kit::Koridor).expect("maske")).clone())))
    }

    fn kuantum_gpu() -> Option<Gpu> {
        built(Gpu::build(Kit::Kuantum, || art(Kit::Kuantum)))
    }

    fn built(g: Result<Gpu, FxError>) -> Option<Gpu> {
        match g {
            Ok(g) => Some(g),
            Err(FxError::NoAdapter) => {
                eprintln!("ekran kartı adaptörü yok; test atlandı");
                None
            }
            Err(e) => panic!("cihaz kurulamadı: {e:?}"),
        }
    }

    fn solid(w: u32, h: u32, rgb: [u8; 3]) -> SharedPixelBuffer<Rgba8Pixel> {
        let mut b = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
        for p in b.make_mut_slice() {
            *p = Rgba8Pixel { r: rgb[0], g: rgb[1], b: rgb[2], a: 255 };
        }
        b
    }

    /// Ekran dışı Rgba8Unorm dokuya çizip RGBA baytlarını geri okur (64 px genişlik → satır 256 bayt).
    fn draw_offscreen(g: &Gpu, w: u32, h: u32, t: f32) -> Vec<u8> {
        assert_eq!(w * 4 % 256, 0, "satır hizası");
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test hedefi"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let cb = g.encode(&view, fmt, (w, h), t).expect("encode");
        let buf = g.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("geri okuma"),
            size: (w * h * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = g.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        g.queue.submit([cb, enc.finish()]);
        buf.map_async(wgpu::MapMode::Read, .., |r| r.expect("eşleme"));
        g.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let out = buf.get_mapped_range(..).expect("aralık").to_vec();
        out
    }

    fn share(px: &[u8], f: impl Fn(&[u8]) -> bool) -> f32 {
        let n = px.chunks_exact(4).filter(|p| f(p)).count();
        n as f32 / (px.len() / 4) as f32
    }

    fn last_frame_is_new(scale: Option<f32>) {
        let Some(mut g) = test_gpu() else { return };
        if let Some(s) = scale {
            g.forced_scale = Some(s);
        }
        g.set_frames(&solid(64, 40, [255, 0, 0]), Some(&solid(64, 40, [0, 0, 255])));
        let px = draw_offscreen(&g, 64, 40, 3.9);
        let blue = share(&px, |p| p[2] > 200 && p[0] < 60);
        assert!(blue >= 0.95, "mavi oranı {blue}");
    }

    #[test]
    fn kuantum_effects_start_dark_or_old_and_end_on_the_new_image() {
        let Some(g) = kuantum_gpu() else { return };
        eprintln!("Kuantum: {:?}, çizim {:?} ms (1080p)", g.adapter.get_info().name, g.measured_ms());
        g.set_frames(&solid(64, 40, [255, 0, 0]), Some(&solid(64, 40, [0, 0, 255])));
        let blue = |px: &[u8]| share(px, |p| p[2] > 200 && p[0] < 60);
        g.set_play(1, 1.0);
        assert!(share(&draw_offscreen(&g, 64, 40, 0.0), |p| p[0] > 200 && p[2] < 60) >= 0.95, "heykel eski ekranla başlar");
        assert!(blue(&draw_offscreen(&g, 64, 40, 4.3)) >= 0.95, "heykel yeni ekranla biter");
        g.set_play(2, 0.0625);
        assert!(share(&draw_offscreen(&g, 64, 40, 0.0), |p| p[0] < 30 && p[2] < 30) >= 0.9, "açılış karanlıktan başlar");
        assert!(blue(&draw_offscreen(&g, 64, 40, 3.0)) >= 0.95, "açılış ekranla biter");
        g.set_play(3, 1.0);
        assert!(share(&draw_offscreen(&g, 64, 40, 0.0), |p| p[0] > 200 && p[2] < 60) >= 0.9, "geçiş eski temayla başlar");
        assert!(blue(&draw_offscreen(&g, 64, 40, 2.5)) >= 0.95, "geçiş yeni temayla biter");
        g.set_play(4, 1.0);
        assert!(share(&draw_offscreen(&g, 64, 40, 0.0), |p| p[0] > 200 && p[2] < 60) >= 0.9, "sayfa eski temayla başlar");
        assert!(blue(&draw_offscreen(&g, 64, 40, 1.7)) >= 0.95, "sayfa yeni temayla biter");
    }

    #[test]
    fn skipping_fades_to_the_new_image() {
        let Some(g) = kuantum_gpu() else { return };
        let (red, blue) = (solid(64, 40, [255, 0, 0]), solid(64, 40, [0, 0, 255]));
        let is_blue = |px: &[u8]| share(px, |p| p[2] > 250 && p[0] < 5);
        g.set_play(1, 1.0);
        g.set_fade(1.0);
        g.set_frames(&red, None);
        assert!(is_blue(&draw_offscreen(&g, 64, 40, 0.0)) < 0.01, "yeni ekran yokken solmaz");
        g.set_frames(&red, Some(&blue));
        assert!(is_blue(&draw_offscreen(&g, 64, 40, 0.0)) > 0.99, "sonunda yalnız yeni ekran");
        g.set_fade(0.5);
        let half = draw_offscreen(&g, 64, 40, 0.0);
        assert!(share(&half, |p| (100..156).contains(&p[0]) && (100..156).contains(&p[2])) > 0.9, "yarısında ikisi birden");
        g.set_play(1, 1.0);
        assert!(is_blue(&draw_offscreen(&g, 64, 40, 0.0)) < 0.01, "yeni oynatma solmadan başlar");
    }

    #[test]
    fn offscreen_last_frame_is_new_image() {
        last_frame_is_new(None);
    }

    #[test]
    fn offscreen_last_frame_is_new_image_when_scaled() {
        // ölçek < 1: ara dokuya çizip hedefe büyüten ikinci geçiş
        last_frame_is_new(Some(0.5));
    }

    #[test]
    fn offscreen_first_frame_is_old_image() {
        let Some(g) = test_gpu() else { return };
        g.set_frames(&solid(64, 40, [255, 0, 0]), Some(&solid(64, 40, [0, 0, 255])));
        let px = draw_offscreen(&g, 64, 40, 0.0);
        let red = share(&px, |p| p[0] > 200 && p[2] < 60);
        assert!(red >= 0.95, "kırmızı oranı {red}");
    }

    #[test]
    fn new_frame_missing_uses_old() {
        // `new` henüz yoksa t_new için `old` kullanılır
        let Some(g) = test_gpu() else { return };
        g.set_frames(&solid(64, 40, [255, 0, 0]), None);
        let px = draw_offscreen(&g, 64, 40, 3.9);
        let red = share(&px, |p| p[0] > 200 && p[2] < 60);
        assert!(red >= 0.95, "kırmızı oranı {red}");
    }

    #[test]
    fn device_lost_marks_gpu_failed() {
        // başarısızlık bayrağı testlerde iş parçacığına özel: diğer testleri etkilemez
        let Some(g) = test_gpu() else { return };
        assert!(available());
        g.set_frames(&solid(64, 40, [255, 0, 0]), None);
        g.inject_lost();
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let r = g.encode(&tex.create_view(&Default::default()), fmt, (8, 8), 1.0);
        assert!(matches!(r, Err(FxError::Lost)), "{:?}", r.err());
        assert!(!available());
        assert!(warm(Kit::Koridor).is_err(), "başarısızlıktan sonra bir daha denenmez");
    }

    #[test]
    fn scale_follows_target_size() {
        // ölçüm 1920×1080'de; küçük pencere orantılı olarak ucuzdur
        assert_eq!(scale_for(None, (1920, 1080)), 1.0);
        assert_eq!(scale_for(Some(20.0), (1920, 1080)), 0.5);
        assert_eq!(scale_for(Some(20.0), (880, 540)), 1.0);
        assert_eq!(scale_for(Some(20.0), (1600, 900)), 0.75);
    }

    #[test]
    fn scale_reports_last_rendered_size() {
        let Some(mut g) = test_gpu() else { return };
        g.gpu_ms = Some(20.0);
        g.set_frames(&solid(64, 40, [255, 0, 0]), None);
        let tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 64, height: 40, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        g.queue.submit([g.encode(&view, fmt, (880, 540), 1.0).expect("encode")]);
        assert_eq!(g.scale(), 1.0);
        g.queue.submit([g.encode(&view, fmt, (1920, 1080), 1.0).expect("encode")]);
        assert_eq!(g.scale(), 0.5);
    }

    #[test]
    fn late_background_result_after_failure_is_dropped() {
        let Some(g) = test_gpu() else { return };
        mark_failed();
        install_background(Ok(g));
        assert!(SLOT.with(|s| s.borrow().is_none()), "başarısızlıktan sonra gelen ısınma kurulmaz");
    }

    #[test]
    fn clear_frames_frees_frame_textures() {
        let Some(g) = test_gpu() else { return };
        g.set_frames(&solid(64, 40, [255, 0, 0]), Some(&solid(64, 40, [0, 0, 255])));
        draw_offscreen(&g, 64, 40, 1.0);
        assert!(g.old.borrow().is_some() && g.new.borrow().is_some() && g.inter.borrow().is_some());
        g.clear_frames();
        assert!(g.old.borrow().is_none() && g.new.borrow().is_none());
        assert!(g.inter.borrow().is_none() && g.bind.borrow().is_none());
    }

    #[test]
    fn scale_thresholds() {
        assert_eq!(pick_scale(None), 1.0);
        assert_eq!(pick_scale(Some(9.9)), 1.0);
        assert_eq!(pick_scale(Some(10.1)), 0.75);
        assert_eq!(pick_scale(Some(18.1)), 0.5);
    }

    #[test]
    fn warm_reuses_and_releases() {
        assert!(available());
        let started = Instant::now();
        let a = match warm(Kit::Koridor) {
            Ok(g) => g,
            Err(FxError::NoAdapter) => {
                eprintln!("ekran kartı adaptörü yok; test atlandı");
                return;
            }
            Err(e) => panic!("{e:?}"),
        };
        let b = warm(Kit::Koridor).expect("ikinci ısınma");
        assert!(Rc::ptr_eq(&a, &b), "tekil yeniden kullanılır");
        assert!([1.0, 0.75, 0.5].contains(&a.scale()));
        eprintln!(
            "ısınma: {:?} ({:?}), toplam {:?}, çizim {:?} ms, ölçek {}",
            a.adapter.get_info().name,
            a.adapter.get_info().backend,
            started.elapsed(),
            a.measured_ms(),
            a.scale()
        );
        drop(a);
        release();
        assert!(SLOT.with(|s| s.borrow().is_some()), "kullanılırken bırakılmaz");
        drop(b);
        release();
        assert!(SLOT.with(|s| s.borrow().is_none()));
    }
}
