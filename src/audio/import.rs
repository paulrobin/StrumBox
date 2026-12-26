use std::fs::File;
#[cfg(test)]
use std::io::Cursor;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use super::resampler::{LinearResampler, INTERNAL_SAMPLE_RATE};

/// Decoded and resampled 48 kHz audio ready to drop onto a StrumBox backing track lane.
pub struct ImportedAudio {
    pub name: String,
    pub left: Vec<f32>,
    pub right: Option<Vec<f32>>,
    #[allow(dead_code)]
    pub source_rate: u32,
}

/// Decode a `.wav` or `.mp3` backing track file into 48 kHz mono or stereo `f32` buffers.
pub fn decode_audio_file(path: &Path) -> Result<ImportedAudio, String> {
    let file = File::open(path).map_err(|e| format!("Could not open file: {e}"))?;

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Backing Track")
        .to_string();

    decode_from_source(Box::new(file), hint, name)
}

#[cfg(test)]
fn decode_audio_bytes(bytes: Vec<u8>, ext: &str, name: &str) -> Result<ImportedAudio, String> {
    let mut hint = Hint::new();
    hint.with_extension(ext);
    decode_from_source(Box::new(Cursor::new(bytes)), hint, name.to_string())
}

fn decode_from_source(
    source: Box<dyn MediaSource>,
    hint: Hint,
    name: String,
) -> Result<ImportedAudio, String> {
    let mss = MediaSourceStream::new(source, Default::default());

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Unsupported or unreadable audio file: {e}"))?;

    let mut format = probed.format;

    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "No playable audio track found in file.".to_string())?;

    let track_id = track.id;
    let mut source_rate = track.codec_params.sample_rate.unwrap_or(INTERNAL_SAMPLE_RATE);
    let mut source_channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(0);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Could not initialize decoder for this file: {e}"))?;

    let mut raw_left: Vec<f32> = Vec::new();
    let mut raw_right: Vec<f32> = Vec::new();
    let mut is_stereo = source_channels >= 2;
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(format!("Error reading audio file: {e}")),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue, // Skip corrupted MP3 frames gracefully
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(e) => return Err(format!("Error decoding audio packet: {e}")),
        };

        let spec = *decoded.spec();
        if spec.rate > 0 {
            source_rate = spec.rate;
        }
        let ch = spec.channels.count().max(1);
        if source_channels == 0 {
            source_channels = ch;
            is_stereo = ch >= 2;
        }

        let frames = decoded.capacity();
        let buf = sample_buf.get_or_insert_with(|| SampleBuffer::<f32>::new(frames as u64, spec));
        if buf.capacity() < decoded.frames() * ch {
            *buf = SampleBuffer::<f32>::new(decoded.frames() as u64, spec);
        }
        buf.copy_interleaved_ref(decoded);

        let interleaved = buf.samples();
        for frame in interleaved.chunks_exact(ch) {
            raw_left.push(frame[0]);
            if is_stereo {
                raw_right.push(if frame.len() > 1 { frame[1] } else { frame[0] });
            }
        }
    }

    if raw_left.is_empty() {
        return Err("Audio file contained no samples.".into());
    }

    // Resample to 48,000 Hz internal project rate so playback pitch and timing match guitar tracks.
    let (left, right) = if source_rate == INTERNAL_SAMPLE_RATE {
        (raw_left, if is_stereo { Some(raw_right) } else { None })
    } else {
        let est_len = ((raw_left.len() as u64 * INTERNAL_SAMPLE_RATE as u64)
            / source_rate.max(1) as u64) as usize
            + 16;

        let mut resamp_l = LinearResampler::new(source_rate, INTERNAL_SAMPLE_RATE);
        let mut out_l = Vec::with_capacity(est_len);
        for &s in &raw_left {
            resamp_l.push_sample(s, |y| out_l.push(y));
        }

        let out_r = if is_stereo {
            let mut resamp_r = LinearResampler::new(source_rate, INTERNAL_SAMPLE_RATE);
            let mut r_vec = Vec::with_capacity(est_len);
            for &s in &raw_right {
                resamp_r.push_sample(s, |y| r_vec.push(y));
            }
            // Keep L and R lengths identical.
            let min_len = out_l.len().min(r_vec.len());
            out_l.truncate(min_len);
            r_vec.truncate(min_len);
            Some(r_vec)
        } else {
            None
        };

        (out_l, out_r)
    };

    Ok(ImportedAudio {
        name,
        left,
        right,
        source_rate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal valid 16-bit stereo PCM WAV byte buffer for testing import & resampling.
    fn make_test_stereo_wav(sample_rate: u32, frames: usize) -> Vec<u8> {
        let channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let byte_rate = sample_rate * channels as u32 * (bits_per_sample / 8) as u32;
        let block_align = channels * (bits_per_sample / 8);
        let data_size = (frames * block_align as usize) as u32;
        let riff_size = 36 + data_size;

        let mut wav = Vec::with_capacity(44 + data_size as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&byte_rate.to_le_bytes());
        wav.extend_from_slice(&block_align.to_le_bytes());
        wav.extend_from_slice(&bits_per_sample.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_size.to_le_bytes());

        for i in 0..frames {
            let l = ((i as f32 * 0.05).sin() * 16000.0) as i16;
            let r = ((i as f32 * 0.03).cos() * 12000.0) as i16;
            wav.extend_from_slice(&l.to_le_bytes());
            wav.extend_from_slice(&r.to_le_bytes());
        }
        wav
    }

    #[test]
    fn decode_and_resample_44100_stereo_wav() {
        let wav_bytes = make_test_stereo_wav(44_100, 4_410); // 0.1s at 44.1 kHz
        let imported = decode_audio_bytes(wav_bytes, "wav", "Drums.wav")
            .expect("valid stereo WAV should decode");

        assert_eq!(imported.name, "Drums.wav");
        assert_eq!(imported.source_rate, 44_100);
        let right = imported.right.expect("stereo WAV should have right channel");
        assert_eq!(imported.left.len(), right.len());
        // 0.1s resampled to 48 kHz -> ~4,800 frames
        assert!(
            (imported.left.len() as i32 - 4_800).abs() <= 4,
            "got {} frames",
            imported.left.len()
        );
    }
}
