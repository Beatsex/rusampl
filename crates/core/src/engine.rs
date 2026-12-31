//! Wiedergabe-Engine: `Engine::render` läuft im Audio-Callback (keine Locks, keine
//! Allokation); `Player` steuert Decoding, Device-Lebenszyklus und Freigabe.
use crate::stretch::Fit;
use basedrop::{Collector, Handle, Shared};
use rtrb::{Consumer, Producer, RingBuffer};
use std::any::Any;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Dekodiertes Sample: interleaved Stereo in der Samplerate des Ausgabegeräts.
pub struct Sample(Vec<f32>);

/// Vorhör-Ausschnitt: Start/Ende als Anteil der Datei (0..=1) und linearer Gain.
/// Die Datei selbst bleibt unverändert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trim {
    pub start: f32,
    pub end: f32,
    pub gain: f32,
}

impl Default for Trim {
    fn default() -> Self {
        Trim { start: 0.0, end: 1.0, gain: 1.0 }
    }
}

pub enum Cmd {
    /// Ersetzt alles Laufende (monophones Vorhören).
    Play(Shared<Sample>, Trim),
    /// Legt eine Stimme dazu (polyphones Antippen in der Kit-Ansicht).
    Layer(Shared<Sample>, Trim),
    Stop,
}

/// Gleichzeitige Stimmen; ist die Grenze erreicht, fliegt die älteste raus.
const MAX_VOICES: usize = 32;

struct Voice {
    sample: Shared<Sample>,
    pos: usize,
    end: usize,
    gain: f32,
}

/// Gehört dem Audio-Callback.
pub struct Engine {
    rx: Consumer<Cmd>,
    voices: Vec<Voice>,
    out_channels: usize,
    active: Arc<AtomicBool>,
}

impl Engine {
    pub fn new(rx: Consumer<Cmd>, out_channels: u16, active: Arc<AtomicBool>) -> Self {
        Engine { rx, voices: Vec::with_capacity(MAX_VOICES), out_channels: out_channels.max(1) as usize, active }
    }

    /// Füllt `out` (interleaved, `out_channels` Kanäle). Wird vom Callback aufgerufen.
    pub fn render(&mut self, out: &mut [f32]) {
        while let Ok(cmd) = self.rx.pop() {
            // Abgegebene Stimmen (clear, remove, retain) reihen nur in den Collector ein; die Kapazität ist reserviert.
            match cmd {
                Cmd::Play(sample, t) => {
                    self.voices.clear();
                    self.push(sample, t);
                }
                Cmd::Layer(sample, t) => {
                    if self.voices.len() == MAX_VOICES {
                        self.voices.remove(0);
                    }
                    self.push(sample, t);
                }
                Cmd::Stop => self.voices.clear(),
            }
        }
        out.fill(0.0);
        // shortcut: Stimmen werden ohne Limiter addiert, viele laute Layer können übersteuern; bei Bedarf Soft-Clip.
        for v in &mut self.voices {
            let data = &v.sample.0;
            for frame in out.chunks_exact_mut(self.out_channels) {
                let Some(lr) = data.get(v.pos..v.pos + 2).filter(|_| v.pos < v.end) else { break };
                v.pos += 2;
                let (a, b) = (lr[0] * v.gain, lr[1] * v.gain);
                match frame {
                    [m] => *m += (a + b) * 0.5,
                    [l, r, ..] => {
                        *l += a;
                        *r += b;
                    }
                    [] => {}
                }
            }
        }
        self.voices.retain(|v| v.pos < v.end);
        self.active.store(!self.voices.is_empty(), Ordering::Relaxed);
    }

    fn push(&mut self, sample: Shared<Sample>, t: Trim) {
        let frames = (sample.0.len() / 2) as f32;
        let at = |x: f32| (x.clamp(0.0, 1.0) * frames) as usize * 2;
        let (pos, end) = (at(t.start), at(t.end));
        self.voices.push(Voice { sample, pos, end: end.max(pos), gain: t.gain });
    }
}

/// Dekodiert `path` per symphonia zu interleaved Stereo bei `rate` (läuft nie im Callback).
pub fn load(path: &Path, rate: u32) -> Result<Vec<f32>, String> {
    load_until(path, rate, &mut || false).map(Option::unwrap_or_default)
}

/// Wie `load`; liefert `None`, sobald `stop` (je Paket gefragt) wahr wird.
fn load_until(path: &Path, rate: u32, stop: &mut dyn FnMut() -> bool) -> Result<Option<Vec<f32>>, String> {
    let data = decode_until(path, stop)?.map(|(stereo, src_rate)| resample(&stereo, src_rate, rate));
    // Noch einmal fragen: eine Auswahl während des letzten Pakets oder des Resamplens gilt auch.
    Ok(data.filter(|_| !stop()))
}

/// Dekodiert `path` zu interleaved Stereo in der Samplerate der Datei (für den Export).
pub fn decode(path: &Path) -> Result<(Vec<f32>, u32), String> {
    decode_until(path, &mut || false).map(Option::unwrap_or_default)
}

fn decode_until(path: &Path, stop: &mut dyn FnMut() -> bool) -> Result<Option<(Vec<f32>, u32)>, String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| err(&e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| err(&e))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| err(&"keine Audiospur"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| err(&"keine Audio-Parameter"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| err(&e))?;
    let track_id = track.id;

    let (mut stereo, mut src_rate) = (Vec::new(), 0);
    let mut buf: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet().map_err(|e| err(&e))? {
        if stop() {
            return Ok(None);
        }
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio) => {
                src_rate = audio.spec().rate();
                let ch = audio.spec().channels().count().max(1);
                buf.resize(audio.samples_interleaved(), 0.0);
                audio.copy_to_slice_interleaved(&mut buf);
                // shortcut: Mehrkanal wird auf die ersten zwei Kanäle gekürzt, bei Bedarf Downmix.
                for f in buf.chunks_exact(ch) {
                    stereo.push(f[0]);
                    stereo.push(f[ch.min(2) - 1]);
                }
            }
            Err(Error::DecodeError(_)) => {}
            Err(e) => return Err(err(&e)),
        }
    }
    Ok(Some((stereo, src_rate)))
}

/// Wellenform-Peaks: `buckets` Maxima des Betrags (0..=1) über die ganze Datei, für den Canvas.
pub fn peaks(path: &Path, buckets: usize) -> Result<Vec<f32>, String> {
    Ok(band_peaks(path, buckets)?.into_iter().map(|p| p[0]).collect())
}

/// Wie `peaks`, dazu je Bucket die Maxima der Bänder: [gesamt, Bässe < 250 Hz, Mitten, Höhen > 4 kHz].
// shortcut: dekodiert die ganze Datei bei jedem Aufruf (kein Cache), bei Bedarf Peaks in der DB ablegen.
// shortcut: Bänder aus zwei einpoligen Filtern (12 dB/Okt.) auf der Monosumme; reicht zum Einfärben.
pub fn band_peaks(path: &Path, buckets: usize) -> Result<Vec<[f32; 4]>, String> {
    const RATE: u32 = 44100;
    let data = load(path, RATE)?;
    let frames = data.len() / 2;
    let coef = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / RATE as f32).exp();
    let (low, high) = (coef(250.0), coef(4000.0));
    let lp = |state: &mut f32, a: f32, x: f32| {
        *state += a * (x - *state);
        *state
    };
    let mut z = [0.0f32; 8];
    let mut out = vec![[0.0f32; 4]; buckets];
    for (i, f) in data.chunks_exact(2).enumerate() {
        let x = (f[0] + f[1]) / 2.0;
        let bass = lp(&mut z[0], low, x);
        let bass = lp(&mut z[1], low, bass);
        let below = lp(&mut z[2], high, x);
        let below = lp(&mut z[3], high, below);
        let mid = below - lp(&mut z[4], low, below);
        let mid = mid - lp(&mut z[5], low, mid);
        let treble = x - lp(&mut z[6], high, x);
        let treble = treble - lp(&mut z[7], high, treble);
        let o = &mut out[i * buckets / frames];
        for (v, s) in o.iter_mut().zip([f[0].abs().max(f[1].abs()), bass.abs(), mid.abs(), treble.abs()]) {
            *v = v.max(s).min(1.0);
        }
    }
    Ok(out)
}

// shortcut: lineare Interpolation (hörbare Aliasing-Reste bei großen Faktoren), bei Bedarf rubato.
fn resample(stereo: &[f32], from: u32, to: u32) -> Vec<f32> {
    let frames = stereo.len() / 2;
    if from == to || frames == 0 {
        return stereo.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_frames = (frames as f64 / ratio).round() as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let src = i as f64 * ratio;
        let i0 = (src as usize).min(frames - 1);
        let i1 = (i0 + 1).min(frames - 1);
        let t = (src - i0 as f64) as f32;
        for c in 0..2 {
            out.push(stereo[i0 * 2 + c] * (1.0 - t) + stereo[i1 * 2 + c] * t);
        }
    }
    out
}

/// Öffnet ein Ausgabegerät und startet die Engine darauf. Liefert (Wächter, der den Stream am
/// Leben hält, Samplerate). Läuft auf dem Audio-Verwaltungs-Thread.
pub type Opener = Box<dyn FnMut(Consumer<Cmd>, Arc<AtomicBool>) -> Result<(Box<dyn Any>, u32), String> + Send>;

fn open_cpal(rx: Consumer<Cmd>, active: Arc<AtomicBool>) -> Result<(Box<dyn Any>, u32), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_output_device().ok_or("kein Ausgabegerät")?;
    let cfg = device.default_output_config().map_err(|e| e.to_string())?;
    // shortcut: nur f32-Geräte (WASAPI/CoreAudio-Standard), bei Bedarf Formatwandlung ohne Allokation.
    if cfg.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!("Sample-Format {} nicht unterstützt", cfg.sample_format()));
    }
    let (rate, channels) = (cfg.sample_rate(), cfg.channels());
    let mut engine = Engine::new(rx, channels, active);
    let stream = device
        .build_output_stream(
            cfg.into(),
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| engine.render(data),
            |e| eprintln!("Audio-Stream: {e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((Box::new(stream), rate))
}

enum Ctl {
    Play(PathBuf, Trim, bool, Fit),
    Stop,
}

impl Ctl {
    /// Macht `self` alle früheren Kommandos überflüssig? Ein Layer ersetzt nichts.
    fn supersedes(&self) -> bool {
        matches!(self, Ctl::Play(_, _, false, _) | Ctl::Stop)
    }
}

/// Handle für die Oberfläche; die Arbeit passiert auf einem eigenen Thread (cpal-Streams sind
/// nicht überall `Send`).
pub struct Player {
    tx: Sender<Ctl>,
    started: Arc<Mutex<Option<Instant>>>,
    /// Tempo des zuletzt gestarteten Samples; die Position zählt in seiner eigenen Zeit.
    speed: Mutex<f32>,
}

impl Player {
    pub fn new() -> Self {
        Self::with_opener(Box::new(open_cpal), Duration::from_secs(5))
    }

    pub fn with_idle(idle: Duration) -> Self {
        Self::with_opener(Box::new(open_cpal), idle)
    }

    /// Fehler beim Öffnen oder Decodieren landen auf stderr; `play` meldet sie nicht zurück.
    pub fn with_opener(open: Opener, idle: Duration) -> Self {
        let (tx, rx) = mpsc::channel();
        let started = Arc::new(Mutex::new(None));
        let s = started.clone();
        std::thread::spawn(move || manage(rx, open, idle, s));
        Player { tx, started, speed: Mutex::new(1.0) }
    }

    /// Stelle im aktuellen Sample, seit Start und in dessen eigenem Tempo; `None`, wenn nichts läuft. Ob es schon zu Ende
    /// ist, weiß der Aufrufer über die Dauer.
    // shortcut: Uhr statt Callback-Position (Gerätepuffer ~10-50 ms Versatz), bei Bedarf Position per Atomic aus der Engine.
    pub fn position(&self) -> Option<Duration> {
        let speed = *self.speed.lock().ok()?;
        self.started.lock().ok()?.map(|t| t.elapsed().mul_f32(speed))
    }

    pub fn play(&self, path: PathBuf, trim: Trim) {
        self.play_fitted(path, trim, Fit::NONE)
    }

    /// Wie `play`, in Tempo und Tonart angepasst.
    pub fn play_fitted(&self, path: PathBuf, trim: Trim, fit: Fit) {
        if let Ok(mut s) = self.speed.lock() {
            *s = fit.speed;
        }
        // Bis das neue Sample dekodiert ist, gibt es keine Position (statt der des alten).
        if let Ok(mut s) = self.started.lock() {
            *s = None;
        }
        let _ = self.tx.send(Ctl::Play(path, trim, false, fit));
    }

    /// Legt das Sample über das Laufende (Kit-Ansicht, polyphon).
    // shortcut: dekodiert bei jedem Antippen neu (kurze One-Shots: wenige ms), bei Bedarf Decode-Cache.
    pub fn layer(&self, path: PathBuf, trim: Trim) {
        let _ = self.tx.send(Ctl::Play(path, trim, true, Fit::NONE));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Ctl::Stop);
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

struct Open {
    _stream: Box<dyn Any>,
    tx: Producer<Cmd>,
    rate: u32,
    active: Arc<AtomicBool>,
}

fn manage(rx: mpsc::Receiver<Ctl>, mut open: Opener, idle: Duration, started: Arc<Mutex<Option<Instant>>>) {
    let set = |t: Option<Instant>| {
        if let Ok(mut s) = started.lock() {
            *s = t;
        }
    };
    let mut collector = Collector::new();
    let handle: Handle = collector.handle();
    let mut out: Option<Open> = None;
    let mut pending = VecDeque::new();
    loop {
        let msg = match pending.pop_front() {
            Some(ctl) => Ok(ctl),
            None => rx.recv_timeout(idle),
        };
        // Schneller Auswahlwechsel: nur das zuletzt Gewählte wird noch decodiert.
        pending.extend(rx.try_iter());
        if msg.is_ok() && pending.iter().any(Ctl::supersedes) {
            continue;
        }
        match msg {
            Ok(Ctl::Play(path, trim, layer, fit)) => {
                if out.is_none() {
                    let (tx, cons) = RingBuffer::new(16);
                    let active = Arc::new(AtomicBool::new(false));
                    match open(cons, active.clone()) {
                        Ok((_stream, rate)) => out = Some(Open { _stream, tx, rate, active }),
                        Err(e) => eprintln!("Gerät öffnen: {e}"),
                    }
                }
                if let Some(o) = &mut out {
                    let mut superseded = || {
                        pending.extend(rx.try_iter());
                        pending.iter().any(Ctl::supersedes)
                    };
                    match load_until(&path, o.rate, &mut superseded) {
                        Ok(None) => {}
                        Ok(Some(data)) => {
                            let data = crate::stretch::apply(data, o.rate, fit);
                            // Während des Dehnens kann schon anderes gewählt sein.
                            if superseded() {
                                continue;
                            }
                            let s = Shared::new(&handle, Sample(data));
                            let cmd = if layer { Cmd::Layer(s, trim) } else { Cmd::Play(s, trim) };
                            if o.tx.push(cmd).is_ok() && !layer {
                                set(Some(Instant::now()));
                            }
                        }
                        Err(e) => eprintln!("Laden: {e}"),
                    }
                }
            }
            Ok(Ctl::Stop) => {
                if let Some(o) = &mut out {
                    let _ = o.tx.push(Cmd::Stop);
                }
                set(None);
            }
            Err(RecvTimeoutError::Timeout) => {
                if out.as_ref().is_some_and(|o| !o.active.load(Ordering::Relaxed)) {
                    out = None; // gibt das Device frei, andere Programme (DAW) können es nutzen
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        collector.collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_play_or_stop_supersedes_earlier_commands() {
        let play = |layer| Ctl::Play(PathBuf::new(), Trim::default(), layer, Fit::NONE);
        assert!(play(false).supersedes());
        assert!(Ctl::Stop.supersedes());
        assert!(!play(true).supersedes());
    }

    #[test]
    fn superseded_decoding_stops_and_yields_nothing() {
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 44100, 441);
        assert!(load_until(&p, 44100, &mut || true).unwrap().is_none());
        assert!(load_until(&p, 44100, &mut || false).unwrap().is_some());
    }

    #[test]
    fn result_superseded_after_the_last_packet_is_discarded() {
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 44100, 441);
        let mut calls = 0;
        load_until(&p, 44100, &mut || {
            calls += 1;
            false
        })
        .unwrap();
        // Erst die letzte Frage, nach dem Dekodieren, meldet die neue Auswahl.
        let mut n = 0;
        let got = load_until(&p, 44100, &mut || {
            n += 1;
            n == calls
        });
        assert!(got.unwrap().is_none());
    }
    use crate::testutil::{temp_dir, write_wav};
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::AtomicUsize;

    // Zählt Allokationen und Freigaben des aktuellen Threads, solange er "scharf" ist.
    struct Guard;
    thread_local! { static ARMED: Cell<bool> = const { Cell::new(false) }; }
    static HITS: AtomicUsize = AtomicUsize::new(0);
    fn hit() {
        if ARMED.try_with(Cell::get).unwrap_or(false) {
            HITS.fetch_add(1, Ordering::Relaxed);
        }
    }
    unsafe impl GlobalAlloc for Guard {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            hit();
            System.alloc(l)
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            hit();
            System.dealloc(p, l)
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            hit();
            System.realloc(p, l, n)
        }
    }
    #[global_allocator]
    static A: Guard = Guard;

    /// Führt `f` aus und liefert die Zahl der Allokationen/Freigaben darin.
    fn allocs(f: impl FnOnce()) -> usize {
        HITS.store(0, Ordering::Relaxed);
        ARMED.with(|a| a.set(true));
        f();
        ARMED.with(|a| a.set(false));
        HITS.load(Ordering::Relaxed)
    }

    struct Rig {
        engine: Engine,
        tx: Producer<Cmd>,
        collector: Collector,
        active: Arc<AtomicBool>,
    }
    fn rig(channels: u16) -> Rig {
        let (tx, rx) = RingBuffer::new(16);
        let active = Arc::new(AtomicBool::new(false));
        Rig { engine: Engine::new(rx, channels, active.clone()), tx, collector: Collector::new(), active }
    }
    impl Rig {
        fn play(&mut self, frames: &[(f32, f32)]) {
            self.play_trimmed(frames, Trim::default());
        }
        fn play_trimmed(&mut self, frames: &[(f32, f32)], t: Trim) {
            let data = frames.iter().flat_map(|&(l, r)| [l, r]).collect();
            self.tx.push(Cmd::Play(Shared::new(&self.collector.handle(), Sample(data)), t)).ok().unwrap();
        }
    }

    #[test]
    fn plays_then_falls_silent() {
        let mut r = rig(2);
        r.play(&[(0.1, 0.2), (0.3, 0.4), (0.5, 0.6)]);
        let mut out = [9.0; 8];
        r.engine.render(&mut out);
        assert_eq!(out, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.0, 0.0]);
        assert!(!r.active.load(Ordering::Relaxed));
    }

    #[test]
    fn continues_across_blocks_and_reports_active() {
        let mut r = rig(2);
        r.play(&[(1.0, 1.0), (2.0, 2.0), (3.0, 3.0)]);
        let mut out = [0.0; 4];
        r.engine.render(&mut out);
        assert!(r.active.load(Ordering::Relaxed));
        r.engine.render(&mut out);
        assert_eq!(out, [3.0, 3.0, 0.0, 0.0]);
    }

    #[test]
    fn stop_silences() {
        let mut r = rig(2);
        r.play(&[(1.0, 1.0); 10]);
        r.engine.render(&mut [0.0; 4]);
        r.tx.push(Cmd::Stop).ok().unwrap();
        let mut out = [9.0; 4];
        r.engine.render(&mut out);
        assert_eq!(out, [0.0; 4]);
        assert!(!r.active.load(Ordering::Relaxed));
    }

    #[test]
    fn new_sample_aborts_previous() {
        let mut r = rig(2);
        r.play(&[(1.0, 1.0); 10]);
        r.engine.render(&mut [0.0; 4]);
        r.play(&[(5.0, 6.0)]);
        let mut out = [0.0; 4];
        r.engine.render(&mut out);
        assert_eq!(out, [5.0, 6.0, 0.0, 0.0]);
    }

    #[test]
    fn maps_to_device_channels() {
        let mut r = rig(1);
        r.play(&[(0.2, 0.4)]);
        let mut mono = [0.0; 2];
        r.engine.render(&mut mono);
        assert!((mono[0] - 0.3).abs() < 1e-6 && mono[1] == 0.0);
        let mut r = rig(4);
        r.play(&[(0.2, 0.4)]);
        let mut quad = [9.0; 4];
        r.engine.render(&mut quad);
        assert_eq!(quad, [0.2, 0.4, 0.0, 0.0]);
    }

    #[test]
    fn trim_limits_playback_to_the_range() {
        let mut r = rig(2);
        let f: Vec<_> = (1..=10).map(|i| (i as f32, i as f32)).collect();
        r.play_trimmed(&f, Trim { start: 0.2, end: 0.5, gain: 1.0 });
        let mut out = [9.0; 10];
        r.engine.render(&mut out);
        assert_eq!(out, [3.0, 3.0, 4.0, 4.0, 5.0, 5.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(!r.active.load(Ordering::Relaxed));
    }

    #[test]
    fn gain_scales_output() {
        let mut r = rig(2);
        r.play_trimmed(&[(0.5, -0.5)], Trim { gain: 0.5, ..Trim::default() });
        let mut out = [0.0; 2];
        r.engine.render(&mut out);
        assert_eq!(out, [0.25, -0.25]);
    }

    fn layer(r: &mut Rig, frames: &[(f32, f32)], t: Trim) {
        let data = frames.iter().flat_map(|&(l, r)| [l, r]).collect();
        r.tx.push(Cmd::Layer(Shared::new(&r.collector.handle(), Sample(data)), t)).ok().unwrap();
    }

    #[test]
    fn layers_overlap_and_end_independently() {
        let mut r = rig(2);
        layer(&mut r, &[(1.0, 1.0); 3], Trim::default());
        let mut out = [0.0; 2];
        r.engine.render(&mut out); // erste Stimme läuft schon
        layer(&mut r, &[(0.5, 0.25); 1], Trim { gain: 2.0, ..Trim::default() });
        let mut out = [0.0; 6];
        r.engine.render(&mut out);
        assert_eq!(out, [2.0, 1.5, 1.0, 1.0, 0.0, 0.0]);
        assert!(!r.active.load(Ordering::Relaxed));
    }

    #[test]
    fn play_replaces_layers_and_stop_clears_them() {
        let mut r = rig(2);
        layer(&mut r, &[(1.0, 1.0); 4], Trim::default());
        layer(&mut r, &[(1.0, 1.0); 4], Trim::default());
        r.play(&[(0.5, 0.5)]);
        let mut out = [0.0; 4];
        r.engine.render(&mut out);
        assert_eq!(out, [0.5, 0.5, 0.0, 0.0]);
        layer(&mut r, &[(1.0, 1.0); 4], Trim::default());
        r.tx.push(Cmd::Stop).ok().unwrap();
        r.engine.render(&mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn oldest_layer_is_dropped_at_the_voice_limit() {
        let mut r = rig(2);
        for i in 0..MAX_VOICES + 1 {
            layer(&mut r, &[(1.0, 1.0); 2], Trim { gain: if i == 0 { 100.0 } else { 1.0 }, ..Trim::default() });
            r.engine.render(&mut [0.0; 0]);
        }
        let mut out = [0.0; 2];
        r.engine.render(&mut out);
        assert_eq!(out, [MAX_VOICES as f32; 2]); // die laute erste Stimme ist weg
    }

    #[test]
    fn inverted_or_out_of_range_trim_does_not_panic() {
        let mut r = rig(2);
        r.play_trimmed(&[(1.0, 1.0); 4], Trim { start: 0.8, end: 0.2, gain: 1.0 });
        let mut out = [9.0; 4];
        r.engine.render(&mut out);
        assert_eq!(out, [0.0; 4]);
        r.play_trimmed(&[(1.0, 1.0); 4], Trim { start: -1.0, end: 5.0, gain: 1.0 });
        r.engine.render(&mut out);
        assert_eq!(out, [1.0; 4]);
    }

    #[test]
    fn guard_detects_allocation() {
        assert!(allocs(|| drop(std::hint::black_box(vec![1u8; 16]))) > 0);
    }

    #[test]
    fn render_does_not_allocate() {
        let mut r = rig(2);
        r.play_trimmed(&[(1.0, 1.0); 5], Trim { start: 0.2, end: 1.0, gain: 0.5 });
        let mut out = [0.0; 4];
        r.engine.render(&mut out); // Voice erstellen und mitten im Sample sein
        r.play(&[(2.0, 2.0); 3]); // Ersetzen: alte Voice wird im Callback abgegeben
        r.tx.push(Cmd::Stop).ok().unwrap();
        r.play(&[(3.0, 3.0); 2]);
        for _ in 0..MAX_VOICES + 2 {
            layer(&mut r, &[(0.1, 0.1); 100], Trim::default()); // inkl. Überlauf: älteste Stimme fliegt raus
            r.engine.render(&mut out);
        }
        layer(&mut r, &[(0.1, 0.1); 100], Trim::default());
        let n = allocs(|| {
            for _ in 0..4 {
                r.engine.render(&mut out); // inkl. Sample-Ende und Stille
            }
        });
        assert_eq!(n, 0);
        r.collector.collect();
    }

    #[test]
    fn load_converts_mono_to_stereo_at_device_rate() {
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 22050, 441);
        let same = load(&p, 22050).unwrap();
        assert_eq!(same.len(), 882);
        assert_eq!(same[2 * 5], same[2 * 5 + 1]);
        let up = load(&p, 44100).unwrap();
        assert_eq!(up.len(), 882 * 2);
    }

    #[test]
    fn load_reports_bad_file() {
        let dir = temp_dir();
        let p = dir.path().join("x.wav");
        std::fs::write(&p, b"kein audio").unwrap();
        assert!(load(&p, 44100).is_err());
    }

    #[test]
    fn device_is_released_when_idle_and_reopened() {
        use std::sync::atomic::AtomicUsize;
        struct Dev(Arc<AtomicUsize>);
        impl Drop for Dev {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let (opened, closed) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (o, c) = (opened.clone(), closed.clone());
        let player = Player::with_opener(
            Box::new(move |_rx, _active| {
                o.fetch_add(1, Ordering::SeqCst);
                Ok((Box::new(Dev(c.clone())), 44100))
            }),
            Duration::from_millis(60),
        );
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 44100, 100);
        let wait = |cond: &dyn Fn() -> bool| {
            for _ in 0..200 {
                if cond() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("Zeitüberschreitung");
        };
        player.play(p.clone(), Trim::default());
        wait(&|| opened.load(Ordering::SeqCst) == 1);
        wait(&|| closed.load(Ordering::SeqCst) == 1);
        player.play(p, Trim::default());
        wait(&|| opened.load(Ordering::SeqCst) == 2);
    }

    #[test]
    fn peaks_have_requested_length_and_follow_amplitude() {
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 44100, 4410);
        let pk = peaks(&p, 50).unwrap();
        assert_eq!(pk.len(), 50);
        assert!(pk.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(pk.iter().any(|v| *v > 0.1));
        assert!(peaks(&dir.path().join("fehlt.wav"), 50).is_err());
    }

    #[test]
    fn bands_follow_the_frequency() {
        let dir = temp_dir();
        for (hz, band) in [(60.0, 1), (1000.0, 2), (12000.0, 3)] {
            let p = dir.path().join(format!("{band}.wav"));
            let spec = hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            let mut w = hound::WavWriter::create(&p, spec).unwrap();
            for i in 0..4410 {
                let v = (std::f32::consts::TAU * hz * i as f32 / 44100.0).sin();
                w.write_sample((v * 16000.0) as i16).unwrap();
            }
            w.finalize().unwrap();
            // Das Einschwingen der Filter im ersten Bucket zählt nicht.
            let got = band_peaks(&p, 10).unwrap()[5];
            assert!((1..4).all(|b| b == band || got[b] * 2.0 < got[band]), "{hz} Hz: {got:?}");
        }
    }

    #[test]
    fn position_runs_while_playing_and_clears_on_stop() {
        let player = Player::with_opener(
            Box::new(|_rx, _active| Ok((Box::new(()), 44100))),
            Duration::from_secs(5),
        );
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 44100, 44100);
        assert!(player.position().is_none());
        player.play(p, Trim::default());
        let wait =|cond: &dyn Fn() -> bool| {
            for _ in 0..200 {
                if cond() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("Zeitüberschreitung");
        };
        wait(&|| player.position().is_some());
        player.stop();
        wait(&|| player.position().is_none());
    }
}
