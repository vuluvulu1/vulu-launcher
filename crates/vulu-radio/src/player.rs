//! Çalar: symphonia ile çözer, cpal ile ses aygıtına verir; dış program yok. Bir denetim iş parçacığı ses aygıtını tutar,
//! her çalış için ayrı bir çözücü iş parçacığı açılır. İnternet yayını ağdan parça parça gelir (tokio görevi → kanal → okuyucu).
//! Ses aygıtı yalnız çalarken açıktır (durdurunca bırakılır).

use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use vulu_net::{Net, Request};

/// Çalınacak kaynak.
#[derive(Debug, Clone)]
pub enum Source {
    Url(String),
    File(PathBuf),
    /// İnmekte olan şarkı: indikçe çalınır.
    Growing(crate::songs::Growing),
}

/// Çalar olayları; sayı, `play`'e verilen çalış numarası (eski çalışın olayı yok sayılabilsin).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Playing(u64),
    /// Dosya bitti ya da yayın kapandı.
    Ended(u64),
    Failed(u64, String),
}

pub type Events = Arc<dyn Fn(Event) + Send + Sync>;

enum Ctl {
    Play(u64, Source),
    Stop(u64),
    /// Çözücü bitti (sona erdi ya da hata); hâlâ son çalışsa ses aygıtı bırakılır.
    Done(u64),
    /// Uygulama kapanıyor: çalan durur, aygıt bırakılır, denetim iş parçacığı biter.
    Exit,
}

/// Ses aygıtında en çok bu kadar ses bekletilir.
const BUFFER_SECS: usize = 2;
/// Yayından bu kadar süre veri gelmezse kesilmiş sayılır.
const STALL: Duration = Duration::from_secs(20);

pub struct Player {
    tx: mpsc::Sender<Ctl>,
    volume: Arc<AtomicU32>,
}

impl Player {
    /// `rt`: yayınları indiren görevler için.
    pub fn new(rt: tokio::runtime::Handle, net: Net, events: Events, volume: f32) -> Self {
        let (tx, rx) = mpsc::channel();
        let vol = Arc::new(AtomicU32::new(volume.clamp(0.0, 1.0).to_bits()));
        let v2 = vol.clone();
        let done = tx.clone();
        let _ = std::thread::Builder::new().name("radyo".into()).spawn(move || control(rx, done, rt, net, events, v2));
        Self { tx, volume: vol }
    }

    /// Çal; daha yeni bir `run` ile çal/durdur gelmişse yok sayılır.
    pub fn play(&self, run: u64, src: Source) {
        let _ = self.tx.send(Ctl::Play(run, src));
    }

    /// Durdur; `run`dan eski çalma istekleri artık çalmaz.
    pub fn stop(&self, run: u64) {
        let _ = self.tx.send(Ctl::Stop(run));
    }

    /// Kapanışta: ses hemen kesilir.
    pub fn shutdown(&self) {
        let _ = self.tx.send(Ctl::Exit);
    }

    /// 0.0–1.0; hemen uygulanır.
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

/// Açık ses aygıtı.
struct Output {
    _stream: cpal::Stream,
    rate: u32,
    channels: usize,
    buf: Arc<Mutex<VecDeque<f32>>>,
    /// Aygıt hata verdi (çıkarıldı, değişti): bu çıkış bir daha kullanılmaz.
    dead: Arc<AtomicBool>,
}

fn control(rx: mpsc::Receiver<Ctl>, done: mpsc::Sender<Ctl>, rt: tokio::runtime::Handle, net: Net, events: Events, volume: Arc<AtomicU32>) {
    let mut out: Option<Output> = None;
    let mut stop: Option<Arc<AtomicBool>> = None;
    // en son görülen çal/durdur numarası ve çalan çalış
    let mut latest: u64 = 0;
    let mut current: Option<u64> = None;
    while let Ok(c) = rx.recv() {
        match &c {
            Ctl::Exit => break,
            Ctl::Done(run) => {
                if current == Some(*run) {
                    current = None;
                    stop = None;
                    out = None;
                }
                continue;
            }
            Ctl::Play(run, _) | Ctl::Stop(run) => {
                if *run < latest {
                    continue;
                }
                latest = *run;
            }
        }
        if let Some(s) = stop.take() {
            s.store(true, Ordering::SeqCst);
        }
        current = None;
        if let Some(o) = &out {
            o.buf.lock().unwrap().clear();
        }
        match c {
            Ctl::Done(_) | Ctl::Exit => {}
            Ctl::Stop(_) => out = None,
            Ctl::Play(run, src) => {
                if out.as_ref().is_some_and(|o| o.dead.load(Ordering::SeqCst)) {
                    out = None;
                }
                if out.is_none() {
                    match open_output(volume.clone()) {
                        Ok(o) => out = Some(o),
                        Err(e) => {
                            events(Event::Failed(run, e));
                            continue;
                        }
                    }
                }
                let o = out.as_ref().expect("açık");
                let flag = Arc::new(AtomicBool::new(false));
                stop = Some(flag.clone());
                current = Some(run);
                let sink = Sink { buf: o.buf.clone(), rate: o.rate, channels: o.channels, stop: flag, dead: o.dead.clone() };
                let (rt, net, events, done) = (rt.clone(), net.clone(), events.clone(), done.clone());
                let _ = std::thread::Builder::new().name("radyo-çöz".into()).spawn(move || {
                    let stopped = sink.stop.clone();
                    let r = decode(src, &rt, &net, &sink, &|| events(Event::Playing(run))).and_then(|()| sink.drain());
                    if stopped.load(Ordering::SeqCst) {
                        return;
                    }
                    match r {
                        Ok(()) => events(Event::Ended(run)),
                        Err(e) => events(Event::Failed(run, e)),
                    }
                    let _ = done.send(Ctl::Done(run));
                });
            }
        }
    }
    if let Some(s) = stop {
        s.store(true, Ordering::SeqCst);
    }
}

fn open_output(volume: Arc<AtomicU32>) -> Result<Output, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or_else(|| "Ses çıkışı bulunamadı.".to_string())?;
    let cfg = device.default_output_config().map_err(|e| format!("Ses çıkışı açılamadı: {e}"))?;
    let format = cfg.sample_format();
    let config: cpal::StreamConfig = cfg.into();
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let buf = Arc::new(Mutex::new(VecDeque::with_capacity(rate as usize * channels * BUFFER_SECS)));
    let dead = Arc::new(AtomicBool::new(false));
    let d = dead.clone();
    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, buf.clone(), volume, d),
        cpal::SampleFormat::I16 => build::<i16>(&device, config, buf.clone(), volume, d),
        cpal::SampleFormat::U16 => build::<u16>(&device, config, buf.clone(), volume, d),
        cpal::SampleFormat::I32 => build::<i32>(&device, config, buf.clone(), volume, d),
        other => return Err(format!("Ses biçimi desteklenmiyor: {other}")),
    }?;
    stream.play().map_err(|e| format!("Ses çıkışı başlatılamadı: {e}"))?;
    Ok(Output { _stream: stream, rate, channels, buf, dead })
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    buf: Arc<Mutex<VecDeque<f32>>>,
    volume: Arc<AtomicU32>,
    dead: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let v = f32::from_bits(volume.load(Ordering::Relaxed));
                // aygıt beklemesin: kilit alınamazsa bu tur sessiz
                let mut q = buf.try_lock().ok();
                for s in data.iter_mut() {
                    let x = q.as_mut().and_then(|q| q.pop_front()).unwrap_or(0.0);
                    *s = T::from_sample(x * v);
                }
            },
            move |e: cpal::Error| {
                use cpal::ErrorKind as K;
                // alt taşma (oyun açılırken işlemci yükü) ve yol değişimi akışı bitirmez; yalnız aygıt/sunucu kaybı biter
                let fatal = matches!(e.kind(), K::DeviceNotAvailable | K::HostUnavailable | K::StreamInvalidated | K::BackendError);
                tracing::warn!("radyo ses akışı: {e}");
                if fatal {
                    dead.store(true, Ordering::SeqCst);
                }
            },
            None,
        )
        .map_err(|e| format!("Ses çıkışı açılamadı: {e}"))
}

/// Çözülen sesin gittiği yer (aygıtın hızında ve kanal sayısında).
struct Sink {
    buf: Arc<Mutex<VecDeque<f32>>>,
    rate: u32,
    channels: usize,
    stop: Arc<AtomicBool>,
    dead: Arc<AtomicBool>,
}

const DEVICE_LOST: &str = "Ses çıkışı kesildi.";

impl Sink {
    /// Arabellek doluysa bekler; durdurulduysa `Ok(false)`, aygıt gittiyse hata.
    fn push(&self, samples: &[f32]) -> Result<bool, String> {
        let max = self.rate as usize * self.channels * BUFFER_SECS;
        loop {
            if self.dead.load(Ordering::SeqCst) {
                return Err(DEVICE_LOST.into());
            }
            {
                // durdurma denetimi ekleme ile aynı kilitte: denetim aygıtı temizledikten sonra eski ses eklenmez
                let mut q = self.buf.lock().unwrap();
                if self.stop.load(Ordering::SeqCst) {
                    return Ok(false);
                }
                if q.len() < max {
                    q.extend(samples);
                    return Ok(true);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Kalan ses çalınana (ya da durdurulana) kadar bekler.
    fn drain(&self) -> Result<(), String> {
        while !self.stop.load(Ordering::SeqCst) && !self.buf.lock().unwrap().is_empty() {
            if self.dead.load(Ordering::SeqCst) {
                return Err(DEVICE_LOST.into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

/// Ağdan gelen parçaları okuyan kaynak.
struct NetReader {
    rx: Mutex<tokio::sync::mpsc::Receiver<Result<bytes::Bytes, String>>>,
    cur: bytes::Bytes,
}

impl Read for NetReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.cur.is_empty() {
            match self.rx.get_mut().unwrap().blocking_recv() {
                Some(Ok(b)) => self.cur = b,
                Some(Err(e)) => return Err(std::io::Error::other(e)),
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.cur.len());
        out[..n].copy_from_slice(&self.cur[..n]);
        bytes::Buf::advance(&mut self.cur, n);
        Ok(n)
    }
}

/// Yayını açar: içerik türü ve okuyucu. İndiren görev, okuyucu düşünce (durdurma) kendiliğinden biter.
fn open_url(rt: &tokio::runtime::Handle, net: &Net, url: &str) -> Result<(String, NetReader), String> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<bytes::Bytes, String>>(64);
    let (head_tx, head_rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
    let (net, url) = (net.clone(), url.to_string());
    rt.spawn(async move {
        use futures_util::StreamExt;
        let resp = match tokio::time::timeout(Duration::from_secs(15), net.send(Request::get(&url))).await {
            Ok(Ok(r)) if r.status().is_success() => r,
            Ok(Ok(r)) => {
                let _ = head_tx.send(Err(format!("Yayın açılamadı ({}).", r.status().as_u16())));
                return;
            }
            Ok(Err(e)) => {
                let _ = head_tx.send(Err(format!("Yayın açılamadı: {e}")));
                return;
            }
            Err(_) => {
                let _ = head_tx.send(Err("Yayın açılamadı: zaman aşımı.".into()));
                return;
            }
        };
        let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let _ = head_tx.send(Ok(ct));
        let mut body = resp.bytes_stream();
        loop {
            let item = tokio::select! {
                r = tokio::time::timeout(STALL, body.next()) => r,
                // çözücü durdu (okuyucu düştü): veri beklenmez
                _ = tx.closed() => break,
            };
            match item {
                Ok(Some(Ok(chunk))) => {
                    if tx.send(Ok(chunk)).await.is_err() {
                        break;
                    }
                }
                Ok(Some(Err(e))) => {
                    let _ = tx.send(Err(format!("Yayın kesildi: {e}"))).await;
                    break;
                }
                Ok(None) => break,
                Err(_) => {
                    let _ = tx.send(Err("Yayın kesildi: veri gelmiyor.".into())).await;
                    break;
                }
            }
        }
    });
    let ct = head_rx.blocking_recv().map_err(|_| "Yayın açılamadı.".to_string())??;
    Ok((ct, NetReader { rx: Mutex::new(rx), cur: bytes::Bytes::new() }))
}

/// İçerik türünden ya da uzantıdan çözücü ipucu.
fn hint_for(content_type: &str, path: &str) -> Hint {
    let mut h = Hint::new();
    let ext = if content_type.contains("ogg") {
        Some("ogg")
    } else if content_type.contains("aac") {
        Some("aac")
    } else if content_type.contains("mpeg") || content_type.contains("mp3") {
        Some("mp3")
    } else if content_type.contains("mp4") {
        Some("m4a")
    } else {
        path.rsplit('.').next().filter(|e| e.len() <= 4)
    };
    if let Some(e) = ext {
        h.with_extension(e);
    }
    h
}

/// Kaynağı sonuna (ya da durdurulana) kadar çözüp `sink`e verir. İlk ses gidince `started` çağrılır.
fn decode(src: Source, rt: &tokio::runtime::Handle, net: &Net, sink: &Sink, started: &dyn Fn()) -> Result<(), String> {
    let (mss, hint) = match &src {
        Source::File(p) => {
            let f = std::fs::File::open(p).map_err(|e| format!("Şarkı açılamadı: {e}"))?;
            (MediaSourceStream::new(Box::new(f), Default::default()), hint_for("", &p.to_string_lossy()))
        }
        Source::Growing(g) => {
            let reader = g.clone().reader(rt.clone())?;
            (MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default()), Hint::new())
        }
        Source::Url(u) => {
            let (ct, reader) = open_url(rt, net, u)?;
            (MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default()), hint_for(&ct, u))
        }
    };
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| format!("Ses biçimi tanınmadı: {e}"))?;
    let (mut id, mut dec) = open_track(format.as_ref())?;
    let mut raw: Vec<f32> = Vec::new();
    let mut out: Vec<f32> = Vec::new();
    let mut rs: Option<Resampler> = None;
    let mut started_sent = false;
    let mut bad = 0;
    loop {
        if sink.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        let pkt = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(()),
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(SymError::ResetRequired) => {
                // zincirli Ogg: yeni akış, yeni iz ve çözücü
                (id, dec) = open_track(format.as_ref())?;
                continue;
            }
            Err(e) => return Err(format!("Yayın okunamadı: {e}")),
        };
        if pkt.track_id != id {
            continue;
        }
        let (rate, ch) = match dec.decode(&pkt) {
            Ok(b) => {
                b.copy_to_vec_interleaved(&mut raw);
                (b.spec().rate(), b.spec().channels().count().max(1))
            }
            // bozuk/eksik parça (çözücü okurken dosya sonu da dahil)
            Err(SymError::DecodeError(_) | SymError::IoError(_)) => {
                // bozuk parça atlanır; art arda çok olursa vazgeçilir
                bad += 1;
                if bad > 50 {
                    return Err("Yayın çözülemiyor.".into());
                }
                continue;
            }
            Err(e) => return Err(format!("Ses çözülemiyor: {e}")),
        };
        bad = 0;
        // bozuk başlık: 0 ya da saçma hız dönüştürücüyü sonsuz döngüye sokar
        if !(1000..=768_000).contains(&rate) {
            return Err("Ses çözülemiyor: geçersiz örnekleme hızı.".into());
        }
        let r = rs.get_or_insert_with(|| Resampler::new(rate, sink.rate, sink.channels));
        if r.from != rate {
            *r = Resampler::new(rate, sink.rate, sink.channels);
        }
        let mapped = map_channels(&raw, ch, sink.channels);
        out.clear();
        r.process(&mapped, &mut out);
        if !sink.push(&out)? {
            return Ok(());
        }
        if !started_sent && !out.is_empty() {
            started_sent = true;
            started();
        }
    }
}

/// Varsayılan ses izi ve çözücüsü.
fn open_track(format: &dyn symphonia::core::formats::FormatReader) -> Result<(u32, Box<dyn symphonia::core::codecs::audio::AudioDecoder>), String> {
    let track = format.default_track(TrackType::Audio).ok_or_else(|| "Ses bulunamadı.".to_string())?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| "Ses bulunamadı.".to_string())?;
    let dec = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| format!("Ses çözülemiyor: {e}"))?;
    Ok((track.id, dec))
}

/// Kanal sayısını aygıta uydurur: tek kanal çoğaltılır, aygıt tek kanalsa ortalama alınır, fazlası atılır / sessiz.
fn map_channels(input: &[f32], from: usize, to: usize) -> Vec<f32> {
    if from == to {
        return input.to_vec();
    }
    let frames = input.len() / from;
    let mut out = Vec::with_capacity(frames * to);
    for f in input.chunks_exact(from) {
        if to == 1 {
            out.push(f.iter().sum::<f32>() / from as f32);
        } else if from == 1 {
            out.extend(std::iter::repeat_n(f[0], to));
        } else {
            out.extend((0..to).map(|c| f.get(c).copied().unwrap_or(0.0)));
        }
    }
    out
}

/// Doğrusal örnek hızı dönüştürücü (parçalar arasında süreklilik korunur).
struct Resampler {
    from: u32,
    /// giriş kare adımı (from / to)
    step: f64,
    /// sonraki çıkışın konumu; -1 önceki parçanın son karesi
    t: f64,
    prev: Vec<f32>,
    ch: usize,
}

impl Resampler {
    fn new(from: u32, to: u32, ch: usize) -> Self {
        Self { from, step: from as f64 / to.max(1) as f64, t: 0.0, prev: vec![0.0; ch], ch }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.ch;
        let n = input.len() / ch;
        if n == 0 {
            return;
        }
        let get = |i: isize, c: usize| if i < 0 { self.prev[c] } else { input[i as usize * ch + c] };
        let mut p = self.t;
        while p < (n - 1) as f64 + 1e-9 {
            let i = p.floor();
            let frac = (p - i) as f32;
            let i = i as isize;
            for c in 0..ch {
                let a = get(i, c);
                let b = if i < (n - 1) as isize { get(i + 1, c) } else { a };
                out.push(a + (b - a) * frac);
            }
            p += self.step;
        }
        self.t = p - n as f64;
        self.prev.copy_from_slice(&input[(n - 1) * ch..n * ch]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_mapped() {
        assert_eq!(map_channels(&[0.5, 1.0], 1, 2), [0.5, 0.5, 1.0, 1.0]);
        assert_eq!(map_channels(&[0.2, 0.4, 1.0, 0.0], 2, 1), [0.3f32, 0.5]);
        assert_eq!(map_channels(&[1.0, 2.0], 2, 4), [1.0, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn resampler_keeps_rate_and_continuity() {
        // aynı hız: örnekler aynen
        let mut r = Resampler::new(48_000, 48_000, 1);
        let mut out = Vec::new();
        r.process(&[1.0, 2.0, 3.0], &mut out);
        r.process(&[4.0, 5.0], &mut out);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0, 5.0]);
        // 24 kHz → 48 kHz: iki kat, araları doğrusal (parça sınırında da)
        let mut r = Resampler::new(24_000, 48_000, 1);
        let mut out = Vec::new();
        r.process(&[0.0, 2.0], &mut out);
        r.process(&[4.0], &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0, 4.0]);
        // 44.1 → 48 kHz: 1 sn giriş ≈ 1 sn çıkış
        let mut r = Resampler::new(44_100, 48_000, 2);
        let mut out = Vec::new();
        for _ in 0..10 {
            r.process(&vec![0.1; 4410 * 2], &mut out);
        }
        assert!((out.len() as i64 / 2 - 48_000).abs() < 10, "{}", out.len() / 2);
    }

    #[test]
    fn hints_from_type_or_extension() {
        // ipucu kurulabiliyor (içi gizli); yalnız paniksiz olsun
        let _ = hint_for("audio/aacp", "http://x/stream");
        let _ = hint_for("", "/c/a.ogg");
    }

    #[test]
    fn net_reader_reads_chunks_then_eof() {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.try_send(Ok(bytes::Bytes::from_static(b"abc"))).unwrap();
        tx.try_send(Ok(bytes::Bytes::from_static(b"de"))).unwrap();
        drop(tx);
        let mut r = NetReader { rx: Mutex::new(rx), cur: bytes::Bytes::new() };
        let mut s = String::new();
        r.read_to_string(&mut s).unwrap();
        assert_eq!(s, "abcde");
    }

    #[test]
    fn sink_stops_waiting_when_stopped() {
        let sink = Sink { rate: 1, channels: 1, ..sink() };
        assert_eq!(sink.push(&[0.0; 4]), Ok(true));
        sink.stop.store(true, Ordering::SeqCst);
        assert_eq!(sink.push(&[0.0]), Ok(false), "dolu ve durdurulmuş: beklemeden döner");
        assert_eq!(sink.push(&[0.0; 4]), Ok(false), "durdurulmuşa ses eklenmez");
        assert_eq!(sink.buf.lock().unwrap().len(), 4);
    }

    #[test]
    fn lost_device_fails_push_and_drain() {
        let s = Sink { rate: 1, channels: 1, ..sink() };
        s.push(&[0.0; 4]).unwrap();
        s.dead.store(true, Ordering::SeqCst);
        assert!(s.push(&[0.0]).is_err(), "dolu arabellekte sonsuza dek beklenmez");
        assert!(s.drain().is_err());
    }

    #[test]
    fn reader_reports_stream_error() {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.try_send(Ok(bytes::Bytes::from_static(b"ab"))).unwrap();
        tx.try_send(Err("Yayın kesildi: veri gelmiyor.".into())).unwrap();
        let mut r = NetReader { rx: Mutex::new(rx), cur: bytes::Bytes::new() };
        let mut s = Vec::new();
        let e = r.read_to_end(&mut s).unwrap_err();
        assert_eq!(e.to_string(), "Yayın kesildi: veri gelmiyor.");
    }

    fn sink() -> Sink {
        Sink {
            buf: Arc::new(Mutex::new(VecDeque::new())),
            rate: 48_000,
            channels: 2,
            stop: Arc::new(AtomicBool::new(false)),
            dead: Arc::new(AtomicBool::new(false)),
        }
    }

    fn asset(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/assets").join(name)
    }

    #[test]
    fn decodes_mp3_ogg_and_adts_aac_files() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let net = Net::new().unwrap();
        for name in ["tone.mp3", "tone.ogg", "tone.aac"] {
            let s = sink();
            let started = AtomicBool::new(false);
            decode(Source::File(asset(name)), rt.handle(), &net, &s, &|| started.store(true, Ordering::SeqCst)).unwrap();
            let frames = s.buf.lock().unwrap().len() / 2;
            // 0,5 sn → 48 kHz'de ~24 000 kare (kodlayıcı dolgusu payıyla)
            assert!((20_000..30_000).contains(&frames), "{name}: {frames}");
            assert!(started.load(Ordering::SeqCst), "{name}");
            assert!(s.buf.lock().unwrap().iter().any(|x| x.abs() > 0.05), "{name}: ses var");
        }
    }

    #[test]
    fn streams_from_http_without_seeking() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let body = std::fs::read(asset("tone.mp3")).unwrap();
        let srv = rt.block_on(vulu_net::testsrv::serve(move |_, _| vulu_net::testsrv::Reply {
            status: 200,
            content_type: "audio/mpeg",
            body: body.clone(),
        }));
        let s = sink();
        let net = Net::new().unwrap();
        decode(Source::Url(format!("http://127.0.0.1:{}/yayin", srv.port)), rt.handle(), &net, &s, &|| {}).unwrap();
        assert!(s.buf.lock().unwrap().len() / 2 > 20_000);
        let e = decode(Source::Url("http://127.0.0.1:1/yok".into()), rt.handle(), &net, &sink(), &|| {}).unwrap_err();
        assert!(e.starts_with("Yayın açılamadı"), "{e}");
    }

    /// Icecast Ogg yayınları her şarkıda yeni akış (zincir) başlatır: ikinci akış da çalınmalı.
    #[test]
    fn chained_ogg_stream_keeps_playing() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let body = std::fs::read(asset("chained.ogg")).unwrap();
        let srv = rt.block_on(vulu_net::testsrv::serve(move |_, _| vulu_net::testsrv::Reply {
            status: 200,
            content_type: "application/ogg",
            body: body.clone(),
        }));
        let s = sink();
        decode(Source::Url(format!("http://127.0.0.1:{}/zincir", srv.port)), rt.handle(), &Net::new().unwrap(), &s, &|| {}).unwrap();
        let frames = s.buf.lock().unwrap().len() / 2;
        assert!((40_000..60_000).contains(&frames), "iki akış da çözülür: {frames}");
    }

    /// Gerçek ses aygıtını açar (yalnız sessizlik verir); elle: `cargo test -p vulu-radio -- --ignored`.
    #[test]
    #[ignore]
    fn opens_real_output_device() {
        let o = open_output(Arc::new(AtomicU32::new(0f32.to_bits()))).unwrap();
        assert!(o.rate >= 8000 && o.channels >= 1, "{} Hz, {} kanal", o.rate, o.channels);
        std::thread::sleep(Duration::from_millis(300));
        eprintln!("aygıt: {} Hz, {} kanal", o.rate, o.channels);
    }
}
