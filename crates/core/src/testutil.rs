use std::path::Path;
use tempfile::TempDir;

pub fn temp_dir() -> TempDir {
    tempfile::tempdir().expect("temp dir")
}

/// Schreibt eine Mono-16-bit-WAV mit `frames` Samples Stille-plus-Rampe.
pub fn write_wav(path: &Path, sample_rate: u32, frames: u32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).expect("create wav");
    for i in 0..frames {
        w.write_sample((i % 100) as i16 * 100).unwrap();
    }
    w.finalize().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_wav_reads_back() {
        let dir = temp_dir();
        let p = dir.path().join("a.wav");
        write_wav(&p, 44100, 441);
        let r = hound::WavReader::open(&p).unwrap();
        assert_eq!(r.spec().sample_rate, 44100);
        assert_eq!(r.duration(), 441);
    }
}
