//! „Klingt ähnlich“: ein paar Zahlen je Sample und der Abstand zwischen ihnen. Ohne Modell.
use crate::scan::Entry;
use rusqlite::Connection;
use std::collections::HashMap;

const RATE: u32 = 22050;
const FRAME: usize = 1024;
const BANDS: usize = 26;
const CEPSTRA: usize = 12;
/// Je Merkmal ein Gewicht: Klangfarbe zählt am meisten, dann Helligkeit, Rauschen, Anschlag, Länge.
const DIMS: usize = 2 * CEPSTRA + 4;
fn weight(dim: usize) -> f32 {
    match dim {
        d if d < 2 * CEPSTRA => 4.0 / (2 * CEPSTRA) as f32,
        d if d == 2 * CEPSTRA => 2.0, // Helligkeit
        _ => 1.0,                     // Rauschanteil, Anschlag, Länge
    }
}

/// Merkmale aus den ersten 10 s; leer: stumm oder nicht lesbar. Lautstärke zählt nicht.
pub(crate) fn features(path: &std::path::Path) -> Vec<f32> {
    let Ok(stereo) = crate::engine::load(path, RATE) else { return Vec::new() };
    // shortcut: dekodiert die ganze Datei und nimmt den Anfang; bei sehr langen Dateien früher abbrechen.
    let mono: Vec<f32> = stereo.chunks_exact(2).take(RATE as usize * 10).map(|f| (f[0] + f[1]) * 0.5).collect();
    let peak = mono.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak < 1e-4 {
        return Vec::new();
    }
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let mel = |hz: f32| 2595.0 * (1.0 + hz / 700.0).log10();
    let top = mel(RATE as f32 / 2.0);
    let edges: Vec<f32> = (0..BANDS + 2).map(|i| 700.0 * (10f32.powf(top * i as f32 / (BANDS + 1) as f32 / 2595.0) - 1.0)).collect();
    let bin_hz = RATE as f32 / FRAME as f32;

    let mut frames: Vec<[f32; CEPSTRA + 2]> = Vec::new();
    let mut buf = vec![rustfft::num_complex::Complex::new(0.0f32, 0.0); FRAME];
    for start in (0..mono.len()).step_by(FRAME / 2) {
        let part = &mono[start..(start + FRAME).min(mono.len())];
        // Stille Abschnitte (unter -50 dB zum Spitzenpegel) sagen nichts über den Klang.
        if part.iter().all(|s| s.abs() < peak * 0.003) {
            continue;
        }
        for (i, c) in buf.iter_mut().enumerate() {
            let window = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos();
            *c = rustfft::num_complex::Complex::new(part.get(i).copied().unwrap_or(0.0) * window / peak, 0.0);
        }
        fft.process(&mut buf);
        let power: Vec<f32> = buf[..FRAME / 2].iter().map(|c| c.norm_sqr() + 1e-6).collect();
        let total: f32 = power.iter().sum();
        let centroid = power.iter().enumerate().map(|(i, p)| i as f32 * bin_hz * p).sum::<f32>() / total;
        // Flachheit: geometrisches durch arithmetisches Mittel; Rauschen nahe 1, ein Ton nahe 0.
        let flatness = (power.iter().map(|p| p.ln()).sum::<f32>() / power.len() as f32).exp() / (total / power.len() as f32);
        let bands: Vec<f32> = edges
            .windows(3)
            .map(|e| {
                let energy: f32 = power
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let hz = i as f32 * bin_hz;
                        let rise = (hz - e[0]) / (e[1] - e[0]);
                        let fall = (e[2] - hz) / (e[2] - e[1]);
                        p * rise.min(fall).max(0.0)
                    })
                    .sum();
                (energy + 1e-3).ln()
            })
            .collect();
        let mut frame = [0.0; CEPSTRA + 2];
        // DCT ohne den ersten Koeffizienten, der nur die Lautstärke trägt.
        for (k, v) in frame.iter_mut().take(CEPSTRA).enumerate() {
            *v = bands.iter().enumerate().map(|(n, b)| b * (std::f32::consts::PI / BANDS as f32 * (n as f32 + 0.5) * (k + 1) as f32).cos()).sum();
        }
        frame[CEPSTRA] = (centroid + 1.0).ln();
        frame[CEPSTRA + 1] = flatness;
        frames.push(frame);
    }
    if frames.is_empty() {
        return Vec::new();
    }
    let n = frames.len() as f32;
    let mean: Vec<f32> = (0..CEPSTRA + 2).map(|d| frames.iter().map(|f| f[d]).sum::<f32>() / n).collect();
    let deviation = |d: usize| (frames.iter().map(|f| (f[d] - mean[d]).powi(2)).sum::<f32>() / n).sqrt();
    let attack = mono.iter().position(|s| s.abs() >= peak * 0.9).unwrap_or(0) as f32 / RATE as f32;
    let mut out = mean[..CEPSTRA].to_vec();
    out.extend((0..CEPSTRA).map(deviation));
    out.extend([mean[CEPSTRA], mean[CEPSTRA + 1], (attack + 0.005).ln(), (mono.len() as f32 / RATE as f32 + 0.02).ln()]);
    out
}

/// `entries` nach Klangnähe zu `reference`; ohne Merkmale fällt ein Eintrag heraus.
pub(crate) fn sort(conn: &Connection, reference: &str, entries: Vec<Entry>) -> rusqlite::Result<Vec<Entry>> {
    let mut stmt = conn.prepare("SELECT s.path, f.data FROM feature f JOIN sample s ON s.id = f.sample_id WHERE length(f.data) = ?1")?;
    let all: HashMap<String, Vec<f32>> = stmt
        .query_map([DIMS * 4], |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)))?
        .map(|r| r.map(|(p, b)| (p, b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())))
        .collect::<rusqlite::Result<_>>()?;
    let Some(reference_features) = all.get(reference) else { return Ok(Vec::new()) };
    let found: Vec<Entry> = entries.into_iter().filter(|e| !e.missing && all.contains_key(&e.path)).collect();
    let library: Vec<&[f32]> = all.values().map(Vec::as_slice).collect();
    let spread = spread(&library);
    let mut ranked: Vec<(bool, f32, Entry)> = found
        .into_iter()
        .map(|e| (e.path != reference, distance(reference_features, &all[&e.path], &spread), e))
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    Ok(ranked.into_iter().map(|r| r.2).collect())
}

/// Streuung je Merkmal in der Library, damit jedes unabhängig von seiner Einheit zählt.
fn spread(all: &[&[f32]]) -> Vec<f32> {
    let n = all.len().max(1) as f32;
    (0..DIMS)
        .map(|d| {
            let mean = all.iter().map(|f| f[d]).sum::<f32>() / n;
            (all.iter().map(|f| (f[d] - mean).powi(2)).sum::<f32>() / n).sqrt().max(0.05)
        })
        .collect()
}

fn distance(a: &[f32], b: &[f32], spread: &[f32]) -> f32 {
    (0..DIMS).map(|d| weight(d) * ((a[d] - b[d]) / spread[d]).powi(2)).sum()
}

#[cfg(test)]
mod tests {
    use crate::{analysis, db, scan::{list_batched, scan_folder, View}};
    use std::path::Path;

    /// `secs` Sekunden bei 44,1 kHz; `f` liefert den Wert zur Zeit t.
    fn wav(path: &Path, secs: f32, f: impl Fn(f32) -> f32) {
        let spec = hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(44100.0 * secs) as u32 {
            w.write_sample((f(i as f32 / 44100.0) * 30000.0) as i16).unwrap();
        }
        w.finalize().unwrap();
    }

    fn noise(t: f32) -> f32 {
        ((t * 44100.0 * 12.9898).sin() * 43758.547).fract()
    }

    #[test]
    fn similar_view_orders_by_sound_not_by_name_or_volume() {
        let dir = crate::testutil::temp_dir();
        let tone = |hz: f32, decay: f32, amp: f32| move |t: f32| amp * (-t * decay).exp() * (t * hz * std::f32::consts::TAU).sin();
        wav(&dir.path().join("z_kick.wav"), 0.3, tone(60.0, 12.0, 0.9));
        wav(&dir.path().join("y_leiser_kick.wav"), 0.3, tone(65.0, 12.0, 0.2));
        wav(&dir.path().join("a_hat.wav"), 0.1, |t| noise(t) * (-t * 60.0).exp());
        wav(&dir.path().join("b_hat.wav"), 0.12, |t| noise(t) * (-t * 55.0).exp() * 0.7);
        wav(&dir.path().join("c_pad.wav"), 3.0, tone(440.0, 0.0, 0.5));
        wav(&dir.path().join("stumm.wav"), 0.2, |_| 0.0);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        while analysis::analyze_next(&conn).unwrap() {}

        let order = |reference: &str, query: &str| {
            let path = dir.path().join(reference).to_string_lossy().into_owned();
            let mut names = Vec::new();
            list_batched(&conn, query, false, "", None, "", "", View::Similar(&path), 10, &Default::default(), |b| {
                names.extend(b.iter().map(|e| Path::new(&e.path).file_name().unwrap().to_string_lossy().into_owned()))
            })
            .unwrap();
            names
        };
        let kick = order("z_kick.wav", "");
        assert_eq!(kick[..2], ["z_kick.wav", "y_leiser_kick.wav"], "{kick:?}");
        assert_eq!(kick.len(), 5, "das stumme Sample fehlt: {kick:?}");
        let hat = order("a_hat.wav", "");
        assert_eq!(hat[..2], ["a_hat.wav", "b_hat.wav"], "{hat:?}");
        let mut hats = order("z_kick.wav", "hat");
        hats.sort();
        assert_eq!(hats, ["a_hat.wav", "b_hat.wav"]);
    }
}
