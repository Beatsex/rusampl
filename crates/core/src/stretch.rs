//! Vorhören in Tempo und Tonart des eigenen Tracks (Signalsmith Stretch, MIT). Nur fürs Hören,
//! Dateien bleiben unberührt. Läuft im Lade-Thread, nie im Audio-Callback.

/// Wie ein Sample angepasst wird: `speed` > 1 ist schneller, `semitones` verschiebt die Tonhöhe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub speed: f32,
    pub semitones: f32,
}

impl Fit {
    pub const NONE: Fit = Fit { speed: 1.0, semitones: 0.0 };
}

/// Tonvorrat einer Tonart als Stufe 0..12: Moll zählt wie seine Paralleltonart (Am wie C).
fn pitch_class(key: &str) -> Option<i32> {
    let mut chars = key.trim().chars();
    let root: i32 = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    let (accidental, mode) = match rest.chars().next() {
        Some('#') => (1, &rest[1..]),
        Some('b') => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let minor = match mode.trim().to_ascii_lowercase().as_str() {
        "" | "maj" | "dur" => 0,
        "m" | "min" | "moll" => 3,
        _ => return None,
    };
    Some((root + accidental + minor).rem_euclid(12))
}

/// Vom Sample (BPM, Tonart) zum Track. Was auf einer Seite fehlt, bleibt unverändert.
pub fn fit(track_bpm: Option<f64>, track_key: &str, bpm: Option<f64>, key: Option<&str>) -> Fit {
    let valid = |v: f64| v.is_finite() && (1.0..=999.0).contains(&v);
    let speed = match (track_bpm.filter(|v| valid(*v)), bpm.filter(|v| valid(*v))) {
        (Some(track), Some(own)) => {
            // Halbes oder doppeltes Tempo passt genauso: auf höchstens eine halbe Oktave Abstand falten.
            let ratio = (track / own).log2();
            (ratio - ratio.round()).exp2() as f32
        }
        _ => 1.0,
    };
    let semitones = match (pitch_class(track_key), key.and_then(pitch_class)) {
        (Some(track), Some(own)) => ((track - own + 6).rem_euclid(12) - 6) as f32,
        _ => 0.0,
    };
    Fit { speed, semitones }
}

/// Interleaved Stereo bei `rate`, nach `fit` gedehnt und verschoben.
// shortcut: rechnet die ganze Datei vor dem ersten Ton; bei spürbarer Wartezeit blockweise in die Engine.
pub(crate) fn apply(stereo: Vec<f32>, rate: u32, fit: Fit) -> Vec<f32> {
    let frames = stereo.len() / 2;
    if fit == Fit::NONE || frames == 0 {
        return stereo;
    }
    let mut stretch = ssstretch::Stretch::new();
    stretch.preset_default(2, rate as f32);
    stretch.set_transpose_semitones(fit.semitones, None);
    let speed = fit.speed as f64;
    let (in_latency, out_latency) = (stretch.input_latency() as usize, stretch.output_latency() as usize);
    // Die Ausgabe hinkt um beide Verzögerungen nach: hinten Stille anhängen und vorne abschneiden.
    let skip = (in_latency as f64 / speed).round() as usize + out_latency;
    let want = (frames as f64 / speed).round() as usize;
    let padded = ((skip + want) as f64 * speed).ceil() as usize;
    let input: Vec<Vec<f32>> = (0..2)
        .map(|c| stereo.iter().skip(c).step_by(2).copied().chain(std::iter::repeat(0.0)).take(padded).collect())
        .collect();
    let mut output = vec![vec![0.0f32; skip + want]; 2];
    stretch.process_vec(&input, padded as i32, &mut output, (skip + want) as i32);
    (skip..skip + want).flat_map(|i| [output[0][i], output[1][i]]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_takes_the_nearest_of_half_and_double_time() {
        let speed = |track, sample| fit(Some(track), "", Some(sample), None).speed;
        assert_eq!(speed(128.0, 100.0), 1.28);
        assert_eq!(speed(128.0, 64.0), 1.0);
        assert_eq!(speed(87.0, 174.0), 1.0);
        assert_eq!(fit(Some(128.0), "", None, None), Fit::NONE);
        assert_eq!(fit(None, "", Some(100.0), None), Fit::NONE);
        assert_eq!(fit(Some(f64::NAN), "", Some(100.0), None), Fit::NONE);
    }

    #[test]
    fn pitch_takes_the_shortest_way_and_relative_keys_match() {
        let shift = |track, sample| fit(None, track, None, Some(sample)).semitones;
        assert_eq!(shift("Am", "C"), 0.0);
        assert_eq!(shift("am", "Bm"), -2.0);
        assert_eq!(shift("Am", "Em"), 5.0);
        assert_eq!(shift("Db", "C#"), 0.0);
        assert_eq!(shift("F#", "C"), -6.0);
        assert_eq!(shift("x", "C"), 0.0);
        assert_eq!(shift("", "C"), 0.0);
    }

    #[test]
    fn stretching_changes_length_or_pitch_but_not_both() {
        const RATE: u32 = 44100;
        let tone: Vec<f32> = (0..RATE).flat_map(|i| {
            let s = (i as f32 / RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            [s, s]
        }).collect();
        // Nulldurchgänge nach oben in der mittleren Hälfte, auf die Sekunde gerechnet.
        let hz = |x: &[f32]| {
            let left: Vec<f32> = x.iter().step_by(2).copied().collect();
            let mid = &left[left.len() / 4..left.len() * 3 / 4];
            mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 * RATE as f32 / mid.len() as f32
        };
        let fast = apply(tone.clone(), RATE, Fit { speed: 2.0, semitones: 0.0 });
        assert_eq!(fast.len(), RATE as usize);
        assert!((hz(&fast) - 440.0).abs() < 8.0, "{}", hz(&fast));
        let up = apply(tone.clone(), RATE, Fit { speed: 1.0, semitones: 12.0 });
        assert_eq!(up.len(), tone.len());
        assert!((hz(&up) - 880.0).abs() < 16.0, "{}", hz(&up));
        // Kein stiller Vorlauf: der Klang beginnt sofort.
        assert!(up[..RATE as usize / 25].iter().any(|s| s.abs() > 0.2));
        assert_eq!(apply(tone.clone(), RATE, Fit::NONE), tone);
    }
}
