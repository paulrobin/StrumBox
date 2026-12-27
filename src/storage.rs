use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::audio::drums::{render_pattern_to_stereo, DrumPattern};
use crate::audio::metronome::Metronome;
use crate::audio::mixer::{soft_clip, MixTrack, MultiTrackMixer};
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::{Project, Track};

const PROJECT_JSON_ENTRY: &str = "project.json";
const FORMAT_VERSION: u32 = 1;

fn default_loop_start() -> usize {
    1
}

fn default_loop_end() -> usize {
    5
}

#[derive(Debug, Serialize, Deserialize)]
struct ProjectManifest {
    version: u32,
    name: String,
    bpm: u16,
    click_enabled: bool,
    count_in_enabled: bool,
    sync_offset_ms: u32,
    #[serde(default)]
    drums: DrumPattern,
    #[serde(default)]
    loop_enabled: bool,
    #[serde(default = "default_loop_start")]
    loop_start_bar: usize,
    #[serde(default = "default_loop_end")]
    loop_end_bar: usize,
    active_track: usize,
    tracks: Vec<TrackManifest>,
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackManifest {
    id: usize,
    name: String,
    color_index: usize,
    is_backing: bool,
    start_frame: usize,
    #[serde(default)]
    trim_start: usize,
    #[serde(default)]
    trim_end: Option<usize>,
    volume: f32,
    #[serde(default)]
    pan: f32,
    muted: bool,
    solo: bool,
    /// Path inside the `.sb` ZIP archive (e.g. `"tracks/track_1.wav"`), or `None` if empty.
    audio_file: Option<String>,
}

/// Snapshot owned by a background save worker so saving never blocks the 60 fps UI.
pub struct SaveSnapshot {
    pub name: String,
    pub bpm: u16,
    pub click_enabled: bool,
    pub count_in_enabled: bool,
    pub sync_offset_ms: u32,
    pub drums: DrumPattern,
    pub loop_enabled: bool,
    pub loop_start_bar: usize,
    pub loop_end_bar: usize,
    pub active_track: usize,
    pub tracks: Vec<Track>,
}

impl SaveSnapshot {
    pub fn from_project(project: &Project) -> Self {
        Self {
            name: project.name.clone(),
            bpm: project.bpm,
            click_enabled: project.click_enabled,
            count_in_enabled: project.count_in_enabled,
            sync_offset_ms: project.sync_offset_ms,
            drums: project.drums.clone(),
            loop_enabled: project.loop_enabled,
            loop_start_bar: project.loop_start_bar,
            loop_end_bar: project.loop_end_bar,
            active_track: project.active_track,
            tracks: project.tracks.clone(),
        }
    }
}

/// Result summary returned after exporting a mixed stereo `.wav` song.
pub struct ExportSummary {
    pub path: PathBuf,
    pub duration_secs: f64,
    pub audible_tracks: usize,
}

/// Default Windows folder for saving StrumBox `.sb` songs (`Documents\StrumBox`).
pub fn default_songs_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dir = PathBuf::from(profile).join("Documents").join("StrumBox");
        let _ = fs::create_dir_all(&dir);
        return dir;
    }
    PathBuf::from(".")
}

/// Save a StrumBox project snapshot to a self-contained `.sb` file (uncompressed ZIP containing
/// `project.json` + lossless 32-bit float 48 kHz `.wav` audio per track).
/// Writes atomically via a `.tmp` sibling file so an existing song is never corrupted mid-save.
pub fn save_snapshot_sb(snapshot: &SaveSnapshot, path: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create folder for song: {e}"))?;
        }
    }

    let tmp_path = path.with_extension("sb.tmp");
    let file =
        File::create(&tmp_path).map_err(|e| format!("Could not create song file: {e}"))?;
    let mut zip = ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let mut track_manifests = Vec::with_capacity(snapshot.tracks.len());

    for track in &snapshot.tracks {
        let audio_file = if track.is_empty() {
            None
        } else {
            let entry_name = format!("tracks/track_{}.wav", track.id);
            let wav_bytes = encode_track_wav_f32(&track.samples, track.right_samples.as_deref())?;
            zip.start_file(&entry_name, stored)
                .map_err(|e| format!("Could not add track to .sb archive: {e}"))?;
            zip.write_all(&wav_bytes)
                .map_err(|e| format!("Could not write track audio: {e}"))?;
            Some(entry_name)
        };

        track_manifests.push(TrackManifest {
            id: track.id,
            name: track.name.clone(),
            color_index: track.color_index,
            is_backing: track.is_backing,
            start_frame: track.start_frame,
            trim_start: track.trim_start,
            trim_end: track.trim_end,
            volume: track.volume,
            pan: track.pan,
            muted: track.muted,
            solo: track.solo,
            audio_file,
        });
    }

    let song_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| snapshot.name.clone());

    let manifest = ProjectManifest {
        version: FORMAT_VERSION,
        name: song_name,
        bpm: snapshot.bpm,
        click_enabled: snapshot.click_enabled,
        count_in_enabled: snapshot.count_in_enabled,
        sync_offset_ms: snapshot.sync_offset_ms,
        drums: snapshot.drums.clone(),
        loop_enabled: snapshot.loop_enabled,
        loop_start_bar: snapshot.loop_start_bar,
        loop_end_bar: snapshot.loop_end_bar,
        active_track: snapshot.active_track,
        tracks: track_manifests,
    };

    let json = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Could not serialize song metadata: {e}"))?;

    zip.start_file(PROJECT_JSON_ENTRY, stored)
        .map_err(|e| format!("Could not add project.json to .sb archive: {e}"))?;
    zip.write_all(&json)
        .map_err(|e| format!("Could not write project.json: {e}"))?;
    zip.finish()
        .map_err(|e| format!("Could not finish .sb archive: {e}"))?;

    // Atomic replace on Windows (remove target if it exists, then rename tmp -> path).
    if path.exists() {
        fs::remove_file(path)
            .map_err(|e| format!("Could not replace existing song file: {e}"))?;
    }
    fs::rename(&tmp_path, path)
        .map_err(|e| format!("Could not finalize saved song file: {e}"))?;

    Ok(path.to_path_buf())
}

/// Load a self-contained `.sb` song file back into a ready-to-play `Project`.
pub fn load_project_sb(path: &Path) -> Result<Project, String> {
    let file = File::open(path).map_err(|e| format!("Could not open .sb file: {e}"))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("This file does not look like a valid StrumBox (.sb) song: {e}"))?;

    let manifest: ProjectManifest = {
        let mut entry = archive
            .by_name(PROJECT_JSON_ENTRY)
            .map_err(|_| "Missing project.json inside .sb song file.".to_string())?;
        let mut json_str = String::new();
        entry
            .read_to_string(&mut json_str)
            .map_err(|e| format!("Could not read project.json: {e}"))?;
        serde_json::from_str(&json_str)
            .map_err(|e| format!("Could not parse project.json: {e}"))?
    };

    let mut tracks = Vec::with_capacity(manifest.tracks.len());
    for tm in manifest.tracks {
        let mut track = Track::new(tm.id, tm.name, tm.color_index);
        track.is_backing = tm.is_backing;
        track.volume = tm.volume.clamp(0.0, 1.5);
        track.pan = tm.pan.clamp(-1.0, 1.0);
        track.muted = tm.muted;
        track.solo = tm.solo;

        if let Some(audio_entry) = tm.audio_file {
            let mut wav_bytes = Vec::new();
            let mut entry = archive
                .by_name(&audio_entry)
                .map_err(|_| format!("Missing track audio '{audio_entry}' inside .sb file."))?;
            entry
                .read_to_end(&mut wav_bytes)
                .map_err(|e| format!("Could not read '{audio_entry}': {e}"))?;
            let (left, right) = decode_track_wav(&wav_bytes)?;
            track.set_stereo_audio(tm.start_frame, left, right);
        } else {
            track.start_frame = tm.start_frame;
        }
        track.trim_start = tm.trim_start;
        track.trim_end = tm.trim_end;

        tracks.push(track);
    }

    Ok(Project::from_loaded(
        manifest.name,
        manifest.bpm,
        manifest.click_enabled,
        manifest.count_in_enabled,
        manifest.sync_offset_ms,
        manifest.drums,
        manifest.loop_enabled,
        manifest.loop_start_bar,
        manifest.loop_end_bar,
        tracks,
        manifest.active_track,
        path.to_path_buf(),
    ))
}

/// Offline stereo mixdown of all audible tracks (plus live Drum Machine if enabled, excluding
/// metronome clicks) written to a standard 16-bit 48 kHz stereo `.wav` file with peak protection.
pub fn export_mix_wav(
    tracks: Vec<MixTrack>,
    live_drums: Option<(DrumPattern, u16)>,
    path: &Path,
) -> Result<ExportSummary, String> {
    let any_solo = tracks.iter().any(|t| t.solo);
    let mut audible_tracks = tracks
        .iter()
        .filter(|t| t.visible_len() > 0 && if any_solo { t.solo } else { !t.muted })
        .count();

    let mut mixer = MultiTrackMixer::new();
    mixer.set_tracks(tracks);

    let drums_active = live_drums
        .as_ref()
        .map(|(p, _)| p.enabled)
        .unwrap_or(false);
    if drums_active {
        audible_tracks += 1;
    }

    let mut total_frames = mixer.song_end_frames();
    if total_frames == 0 && drums_active {
        if let Some((_, bpm)) = &live_drums {
            // If exporting a pure drum groove with no guitar tracks yet, render 8 bars cleanly.
            total_frames = (Metronome::frames_per_beat(*bpm) * 4.0 * 8.0).round() as usize;
        }
    }

    if total_frames == 0 || audible_tracks == 0 {
        return Err(
            "Nothing audible to export — unmute a track, turn on Drums, or record some guitar first!"
                .into(),
        );
    }

    let rendered_drums = match live_drums {
        Some((pat, bpm)) if pat.enabled => Some(render_pattern_to_stereo(&pat, bpm, total_frames)),
        _ => None,
    };

    // Pass 1: Mix into stereo f32 buffers and measure true peak for clean headroom.
    let mut mix_l = Vec::with_capacity(total_frames);
    let mut mix_r = Vec::with_capacity(total_frames);
    let mut max_peak = 0.0f32;

    for frame in 0..total_frames {
        let (mut l, mut r) = mixer.mix_raw_stereo_at(frame as f64);
        if let Some((dl, dr)) = &rendered_drums {
            l += dl[frame];
            r += dr[frame];
        }
        max_peak = max_peak.max(l.abs()).max(r.abs());
        mix_l.push(l);
        mix_r.push(r);
    }

    // Target -1.0 dBTP headroom ceiling (~0.89125) so inter-sample peaks never clip on
    // phones, Bluetooth speakers, or streaming/MP3 encoders.
    const EXPORT_CEILING: f32 = 0.89125;
    let gain = if max_peak > EXPORT_CEILING {
        EXPORT_CEILING / max_peak
    } else {
        1.0
    };

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create export folder: {e}"))?;
        }
    }

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: INTERNAL_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| format!("Could not create .wav export file: {e}"))?;

    // Fast deterministic xorshift64 PRNG for 1-LSB triangular (TPDF) dithering before i16 quantization
    let mut rng_state: u64 = 0x5752_554D_424F_5831;
    let mut next_tpdf = || -> f32 {
        let mut next_u = || -> f32 {
            rng_state ^= rng_state << 13;
            rng_state ^= rng_state >> 7;
            rng_state ^= rng_state << 17;
            // Uniform in [0.0, 1.0)
            ((rng_state >> 40) as f32) * (1.0 / 16_777_216.0)
        };
        // Triangular distribution in (-1.0, +1.0) LSB
        next_u() - next_u()
    };

    for i in 0..total_frames {
        let l = soft_clip(mix_l[i] * gain);
        let r = soft_clip(mix_r[i] * gain);
        let q_l = (l.clamp(-1.0, 1.0) * 32767.0 + next_tpdf())
            .round()
            .clamp(-32768.0, 32767.0) as i16;
        let q_r = (r.clamp(-1.0, 1.0) * 32767.0 + next_tpdf())
            .round()
            .clamp(-32768.0, 32767.0) as i16;
        writer
            .write_sample(q_l)
            .map_err(|e| format!("Error writing exported WAV: {e}"))?;
        writer
            .write_sample(q_r)
            .map_err(|e| format!("Error writing exported WAV: {e}"))?;
    }
    writer
        .finalize()
        .map_err(|e| format!("Error finalizing exported WAV: {e}"))?;

    Ok(ExportSummary {
        path: path.to_path_buf(),
        duration_secs: total_frames as f64 / INTERNAL_SAMPLE_RATE as f64,
        audible_tracks,
    })
}

fn encode_track_wav_f32(left: &[f32], right: Option<&[f32]>) -> Result<Vec<u8>, String> {
    let channels = if right.is_some() { 2 } else { 1 };
    let spec = hound::WavSpec {
        channels,
        sample_rate: INTERNAL_SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };

    let mut cursor = Cursor::new(Vec::<u8>::with_capacity(44 + left.len() * channels as usize * 4));
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| format!("Could not encode track WAV: {e}"))?;
        if let Some(r_buf) = right {
            let len = left.len().min(r_buf.len());
            for i in 0..len {
                writer
                    .write_sample(left[i])
                    .map_err(|e| format!("WAV encode error: {e}"))?;
                writer
                    .write_sample(r_buf[i])
                    .map_err(|e| format!("WAV encode error: {e}"))?;
            }
        } else {
            for &s in left {
                writer
                    .write_sample(s)
                    .map_err(|e| format!("WAV encode error: {e}"))?;
            }
        }
        writer
            .finalize()
            .map_err(|e| format!("WAV finalize error: {e}"))?;
    }
    Ok(cursor.into_inner())
}

fn decode_track_wav(wav_bytes: &[u8]) -> Result<(Vec<f32>, Option<Vec<f32>>), String> {
    let mut reader = hound::WavReader::new(Cursor::new(wav_bytes))
        .map_err(|e| format!("Could not decode track WAV: {e}"))?;
    let spec = reader.spec();
    let ch = (spec.channels as usize).max(1);

    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Corrupt float WAV data: {e}"))?,
        hound::SampleFormat::Int => {
            let scale = (1i64 << (spec.bits_per_sample.saturating_sub(1).min(31))) as f32;
            reader
                .samples::<i32>()
                .map(|r| r.map(|v| v as f32 / scale))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("Corrupt PCM WAV data: {e}"))?
        }
    };

    if ch == 1 {
        Ok((interleaved, None))
    } else {
        let frames = interleaved.len() / ch;
        let mut l = Vec::with_capacity(frames);
        let mut r = Vec::with_capacity(frames);
        for frame in interleaved.chunks_exact(ch) {
            l.push(frame[0]);
            r.push(frame[1]);
        }
        Ok((l, Some(r)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(filename: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("strumbox_tests");
        let _ = fs::create_dir_all(&dir);
        dir.join(filename)
    }

    #[test]
    fn save_and_load_sb_roundtrip_preserves_tracks_and_settings() {
        let mut p = Project::new();
        p.name = "Bedroom Rock".into();
        p.bpm = 128;
        p.click_enabled = false;
        p.count_in_enabled = true;
        p.sync_offset_ms = 48;
        p.drums.enabled = true;
        p.drums.kit = crate::audio::drums::DrumKit::Electronic808;
        p.drums.set_bars(2);
        p.drums.volume = 0.66;

        // Track 0: mono guitar starting at frame 500 with non-destructive crop offsets
        p.tracks[0].name = "Rhythm Crunch".into();
        p.tracks[0].volume = 0.92;
        p.tracks[0].pan = -0.5;
        p.tracks[0].set_stereo_audio(500, vec![0.1; 10_000], None);
        p.tracks[0].trim_start = 1_000;
        p.tracks[0].trim_end = Some(8_000);
        p.loop_enabled = true;
        p.loop_start_bar = 2;
        p.loop_end_bar = 6;

        // Track 1: empty muted track
        p.tracks[1].muted = true;

        // Track 2: stereo backing track
        let b_idx = p.add_backing_track(
            "Drums.mp3".into(),
            vec![0.3, 0.4, 0.5],
            Some(vec![-0.3, -0.4, -0.5]),
        );
        p.tracks[b_idx].volume = 0.65;

        let sb_path = temp_path("roundtrip_test.sb");
        let snap = SaveSnapshot::from_project(&p);
        save_snapshot_sb(&snap, &sb_path).expect("save .sb should succeed");

        let loaded = load_project_sb(&sb_path).expect("load .sb should succeed");
        let _ = fs::remove_file(&sb_path);

        assert_eq!(loaded.bpm, 128);
        assert!(!loaded.click_enabled);
        assert!(loaded.count_in_enabled);
        assert_eq!(loaded.sync_offset_ms, 48);
        assert!(loaded.drums.enabled);
        assert_eq!(loaded.drums.kit, crate::audio::drums::DrumKit::Electronic808);
        assert_eq!(loaded.drums.bars, 2);
        assert!((loaded.drums.volume - 0.66).abs() < 1e-5);
        assert_eq!(loaded.tracks.len(), 3);

        assert_eq!(loaded.tracks[0].name, "Rhythm Crunch");
        assert_eq!(loaded.tracks[0].start_frame, 500);
        assert_eq!(loaded.tracks[0].trim_start, 1_000);
        assert_eq!(loaded.tracks[0].trim_end, Some(8_000));
        assert_eq!(loaded.tracks[0].visible_len(), 7_000);
        assert!((loaded.tracks[0].volume - 0.92).abs() < 1e-5);
        assert!((loaded.tracks[0].pan - (-0.5)).abs() < 1e-5);
        assert!(loaded.loop_enabled);
        assert_eq!(loaded.loop_start_bar, 2);
        assert_eq!(loaded.loop_end_bar, 6);
        assert_eq!(loaded.tracks[0].samples.len(), 10_000);
        assert!(!loaded.tracks[0].is_stereo());

        assert!(loaded.tracks[1].is_empty());
        assert!(loaded.tracks[1].muted);

        assert!(loaded.tracks[2].is_backing);
        assert!(loaded.tracks[2].is_stereo());
        assert_eq!(loaded.tracks[2].samples, vec![0.3, 0.4, 0.5]);
        assert_eq!(
            loaded.tracks[2].right_samples.as_deref(),
            Some(&[-0.3, -0.4, -0.5][..])
        );
    }

    #[test]
    fn export_mix_wav_writes_valid_stereo_16bit_wav() {
        let mut p = Project::new();
        p.tracks[0].volume = 1.0;
        p.tracks[0].set_stereo_audio(0, vec![0.5; 4_800], None);
        // Muted track should NOT affect the exported mix
        p.tracks[1].muted = true;
        p.tracks[1].set_stereo_audio(0, vec![-0.5; 4_800], None);

        let wav_path = temp_path("export_test.wav");
        let summary = export_mix_wav(p.build_mix_snapshot(), None, &wav_path)
            .expect("export WAV should succeed");

        assert_eq!(summary.audible_tracks, 1);
        assert!((summary.duration_secs - 0.1).abs() < 0.002);

        let mut reader = hound::WavReader::open(&wav_path).expect("exported WAV should be readable");
        let spec = reader.spec();
        assert_eq!(spec.channels, 2);
        assert_eq!(spec.sample_rate, INTERNAL_SAMPLE_RATE);
        assert_eq!(spec.bits_per_sample, 16);
        let samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(samples.len(), 4_800 * 2);
        // Mono 0.5 centered with -3 dB constant-power pan (cos(pi/4)) + 1-LSB TPDF dither -> ~11585
        let expected = (0.5 * std::f32::consts::FRAC_1_SQRT_2 * 32767.0).round() as i16;
        assert!((samples[0] - expected).abs() <= 2);
        assert!((samples[1] - expected).abs() <= 2);

        let _ = fs::remove_file(&wav_path);
    }
}
