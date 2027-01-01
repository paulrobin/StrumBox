use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::audio::drums::{render_pattern_to_stereo, DrumPattern};
use crate::audio::fx::{TrackFxConfig, TrackFxProcessor};
use crate::audio::master::{MasterBusConfig, MasterBusProcessor};
use crate::audio::metronome::Metronome;
use crate::audio::mixer::{soft_clip, MixTrack, MultiTrackMixer};
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::{Clip, Project, SectionMarker, Track};

const PROJECT_JSON_ENTRY: &str = "project.json";
const FORMAT_VERSION: u32 = 2;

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
    master: MasterBusConfig,
    #[serde(default)]
    loop_enabled: bool,
    #[serde(default = "default_loop_start")]
    loop_start_bar: usize,
    #[serde(default = "default_loop_end")]
    loop_end_bar: usize,
    #[serde(default)]
    sections: Vec<SectionMarker>,
    active_track: usize,
    tracks: Vec<TrackManifest>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ClipManifest {
    #[serde(default)]
    id: usize,
    start_frame: usize,
    #[serde(default)]
    trim_start: usize,
    #[serde(default)]
    trim_end: Option<usize>,
    #[serde(default)]
    fade_in_frames: usize,
    #[serde(default)]
    fade_out_frames: usize,
    audio_file: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackManifest {
    id: usize,
    name: String,
    color_index: usize,
    is_backing: bool,
    /// Legacy v1 single-clip fields (kept for 100% backwards compatibility with older `.sb` files).
    #[serde(default)]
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
    #[serde(default)]
    fx: TrackFxConfig,
    #[serde(default)]
    audio_file: Option<String>,
    /// v2 multi-clip list (each clip references a lossless 32-bit float WAV inside the `.sb` ZIP).
    #[serde(default)]
    clips: Vec<ClipManifest>,
}

/// Snapshot owned by a background save worker so saving never blocks the 60 fps UI.
pub struct SaveSnapshot {
    pub name: String,
    pub bpm: u16,
    pub click_enabled: bool,
    pub count_in_enabled: bool,
    pub sync_offset_ms: u32,
    pub drums: DrumPattern,
    pub master: MasterBusConfig,
    pub loop_enabled: bool,
    pub loop_start_bar: usize,
    pub loop_end_bar: usize,
    pub sections: Vec<SectionMarker>,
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
            master: project.master,
            loop_enabled: project.loop_enabled,
            loop_start_bar: project.loop_start_bar,
            loop_end_bar: project.loop_end_bar,
            sections: project.sections.clone(),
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
/// `project.json` + deduplicated lossless 32-bit float 48 kHz `.wav` audio).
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

    // Deduplicate shared Arc audio buffers (e.g. from Split or Repeat) so `.sb` files stay small!
    let mut written_buffers: HashMap<(usize, usize), String> = HashMap::new();
    let mut next_audio_idx = 1usize;
    let mut track_manifests = Vec::with_capacity(snapshot.tracks.len());

    for track in &snapshot.tracks {
        let mut clip_manifests = Vec::with_capacity(track.clips.len());

        for clip in &track.clips {
            if clip.is_empty() {
                continue;
            }
            let l_ptr = Arc::as_ptr(&clip.samples) as usize;
            let r_ptr = clip
                .right_samples
                .as_ref()
                .map(|r| Arc::as_ptr(r) as usize)
                .unwrap_or(0);
            let key = (l_ptr, r_ptr);

            let entry_name = if let Some(existing) = written_buffers.get(&key) {
                existing.clone()
            } else {
                let name = format!("tracks/audio_{next_audio_idx}.wav");
                next_audio_idx += 1;
                let wav_bytes = encode_track_wav_f32(
                    &clip.samples,
                    clip.right_samples.as_deref().map(Vec::as_slice),
                )?;
                zip.start_file(&name, stored)
                    .map_err(|e| format!("Could not add audio to .sb archive: {e}"))?;
                zip.write_all(&wav_bytes)
                    .map_err(|e| format!("Could not write audio data: {e}"))?;
                written_buffers.insert(key, name.clone());
                name
            };

            clip_manifests.push(ClipManifest {
                id: clip.id,
                start_frame: clip.start_frame,
                trim_start: clip.trim_start,
                trim_end: clip.trim_end,
                fade_in_frames: clip.fade_in_frames,
                fade_out_frames: clip.fade_out_frames,
                audio_file: entry_name,
            });
        }

        track_manifests.push(TrackManifest {
            id: track.id,
            name: track.name.clone(),
            color_index: track.color_index,
            is_backing: track.is_backing,
            start_frame: 0,
            trim_start: 0,
            trim_end: None,
            volume: track.volume,
            pan: track.pan,
            muted: track.muted,
            solo: track.solo,
            fx: track.fx,
            audio_file: None,
            clips: clip_manifests,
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
        master: snapshot.master,
        loop_enabled: snapshot.loop_enabled,
        loop_start_bar: snapshot.loop_start_bar,
        loop_end_bar: snapshot.loop_end_bar,
        sections: snapshot.sections.clone(),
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

    if path.exists() {
        fs::remove_file(path)
            .map_err(|e| format!("Could not replace existing song file: {e}"))?;
    }
    fs::rename(&tmp_path, path)
        .map_err(|e| format!("Could not finalize saved song file: {e}"))?;

    Ok(path.to_path_buf())
}

/// Load a self-contained `.sb` song file (both v1 single-clip and v2 multi-clip) back into a `Project`.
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

    // Cache decoded WAVs by archive path so split/repeated clips share one Arc in memory!
    type DecodedAudio = (Arc<Vec<f32>>, Option<Arc<Vec<f32>>>);
    let mut audio_cache: HashMap<String, DecodedAudio> = HashMap::new();

    let mut load_wav = |entry_name: &str| -> Result<DecodedAudio, String> {
        if let Some(cached) = audio_cache.get(entry_name) {
            return Ok((
                Arc::clone(&cached.0),
                cached.1.as_ref().map(Arc::clone),
            ));
        }
        let mut wav_bytes = Vec::new();
        let mut entry = archive
            .by_name(entry_name)
            .map_err(|_| format!("Missing track audio '{entry_name}' inside .sb file."))?;
        entry
            .read_to_end(&mut wav_bytes)
            .map_err(|e| format!("Could not read '{entry_name}': {e}"))?;
        let (left, right) = decode_track_wav(&wav_bytes)?;
        let pair = (Arc::new(left), right.map(Arc::new));
        audio_cache.insert(
            entry_name.to_string(),
            (Arc::clone(&pair.0), pair.1.as_ref().map(Arc::clone)),
        );
        Ok(pair)
    };

    let mut tracks = Vec::with_capacity(manifest.tracks.len());
    for tm in manifest.tracks {
        let mut track = Track::new(tm.id, tm.name, tm.color_index);
        track.is_backing = tm.is_backing;
        track.volume = tm.volume.clamp(0.0, 1.5);
        track.pan = tm.pan.clamp(-1.0, 1.0);
        track.muted = tm.muted;
        track.solo = tm.solo;
        track.fx = tm.fx;

        if !tm.clips.is_empty() {
            // v2 multi-clip track
            for cm in tm.clips {
                let (left, right) = load_wav(&cm.audio_file)?;
                let mut clip = Clip::new_empty(cm.id, cm.start_frame);
                clip.samples = left;
                clip.right_samples = right;
                clip.trim_start = cm.trim_start;
                clip.trim_end = cm.trim_end;
                clip.fade_in_frames = cm.fade_in_frames;
                clip.fade_out_frames = cm.fade_out_frames;
                clip.recompute_peaks();
                clip.clamp_bounds();
                track.clips.push(clip);
            }
        } else if let Some(audio_entry) = tm.audio_file {
            // v1 backwards-compatible single-clip track
            let (left, right) = load_wav(&audio_entry)?;
            let mut clip = Clip::new_empty(0, tm.start_frame);
            clip.samples = left;
            clip.right_samples = right;
            clip.trim_start = tm.trim_start;
            clip.trim_end = tm.trim_end;
            clip.recompute_peaks();
            clip.clamp_bounds();
            track.clips.push(clip);
        }

        tracks.push(track);
    }

    Ok(Project::from_loaded(
        manifest.name,
        manifest.bpm,
        manifest.click_enabled,
        manifest.count_in_enabled,
        manifest.sync_offset_ms,
        manifest.drums,
        manifest.master,
        manifest.loop_enabled,
        manifest.loop_start_bar,
        manifest.loop_end_bar,
        manifest.sections,
        tracks,
        manifest.active_track,
        path.to_path_buf(),
    ))
}

/// Mix all audible tracks (plus optional live drum machine groove) and export a clean
/// 16-bit 48 kHz stereo `.WAV` song file with -1.0 dBTP headroom and TPDF dither.
pub fn export_mix_wav(
    mut tracks: Vec<MixTrack>,
    bpm: u16,
    live_drums: Option<(DrumPattern, u16)>,
    master: MasterBusConfig,
    path: &Path,
) -> Result<ExportSummary, String> {
    let any_solo = tracks.iter().any(|t| t.solo);
    let mut audible_tracks = tracks
        .iter()
        .filter(|t| {
            let has_audio = t.clips.iter().any(|c| c.visible_len() > 0);
            has_audio && if any_solo { t.solo } else { !t.muted }
        })
        .count();

    for t in &mut tracks {
        if t.fx_config.is_active() {
            t.fx = Some(Box::new(TrackFxProcessor::new(
                INTERNAL_SAMPLE_RATE,
                t.fx_config,
            )));
        }
    }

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
        if let Some((_, d_bpm)) = &live_drums {
            total_frames = (Metronome::frames_per_beat(*d_bpm) * 4.0 * 8.0).round() as usize;
        }
    }

    if total_frames == 0 || audible_tracks == 0 {
        return Err(
            "Nothing audible to export — unmute a track, turn on Drums, or record some guitar first!"
                .into(),
        );
    }

    // Allow reverb / delay tails to ring out cleanly past the final clip edge (up to 2 s)
    let tail_frames = if mixer.has_any_fx_tail() {
        INTERNAL_SAMPLE_RATE as usize * 2
    } else {
        0
    };
    let render_frames = total_frames + tail_frames;

    let rendered_drums = match live_drums {
        Some((pat, d_bpm)) if pat.enabled => Some(render_pattern_to_stereo(&pat, d_bpm, total_frames)),
        _ => None,
    };

    let mut mix_l = Vec::with_capacity(render_frames);
    let mut mix_r = Vec::with_capacity(render_frames);
    let mut master_proc = MasterBusProcessor::new(INTERNAL_SAMPLE_RATE, master);
    let mut max_peak = 0.0f32;

    for frame in 0..render_frames {
        let (mut l, mut r) = mixer.mix_raw_stereo_at(frame as f64, bpm);
        if frame < total_frames {
            if let Some((dl, dr)) = &rendered_drums {
                l += dl[frame];
                r += dr[frame];
            }
        }
        (l, r) = master_proc.process_stereo(l, r);
        max_peak = max_peak.max(l.abs()).max(r.abs());
        mix_l.push(l);
        mix_r.push(r);
    }

    // Trim trailing silent tail frames below -72 dBFS while preserving full song length
    let mut final_frames = render_frames;
    while final_frames > total_frames
        && mix_l[final_frames - 1].abs().max(mix_r[final_frames - 1].abs()) < 2.5e-4
    {
        final_frames -= 1;
    }
    let total_frames = final_frames;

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

    let mut rng_state: u64 = 0x5752_554D_424F_5831;
    let mut next_tpdf = || -> f32 {
        let mut next_u = || -> f32 {
            rng_state ^= rng_state << 13;
            rng_state ^= rng_state >> 7;
            rng_state ^= rng_state << 17;
            ((rng_state >> 40) as f32) * (1.0 / 16_777_216.0)
        };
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

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| format!("Could not encode track WAV: {e}"))?;
        if let Some(r_buf) = right {
            let len = left.len().min(r_buf.len());
            for i in 0..len {
                writer
                    .write_sample(left[i])
                    .map_err(|e| format!("WAV write error: {e}"))?;
                writer
                    .write_sample(r_buf[i])
                    .map_err(|e| format!("WAV write error: {e}"))?;
            }
        } else {
            for &s in left {
                writer
                    .write_sample(s)
                    .map_err(|e| format!("WAV write error: {e}"))?;
            }
        }
        writer
            .finalize()
            .map_err(|e| format!("WAV finalize error: {e}"))?;
    }
    Ok(cursor.into_inner())
}

fn decode_track_wav(bytes: &[u8]) -> Result<(Vec<f32>, Option<Vec<f32>>), String> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|e| format!("Could not decode track WAV: {e}"))?;
    let spec = reader.spec();
    let ch = spec.channels.max(1) as usize;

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
    fn save_and_load_sb_roundtrip_preserves_multiclips_fades_and_sections() {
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
        p.master.polish = crate::audio::master::MasterPolishMode::Metal;
        p.master.volume = 0.94;
        p.master.mono = true;
        p.add_section_marker(1, "Intro", 1);
        p.add_section_marker(5, "Chorus", 0);

        // Track 0: mono guitar split/repeated into 2 clips with trims & fade-in/fade-out
        p.tracks[0].name = "Rhythm Crunch".into();
        p.tracks[0].volume = 0.92;
        p.tracks[0].pan = -0.5;
        p.tracks[0].fx = crate::audio::fx::FxPreset::ThrashMetal.to_config();
        let cid = p.alloc_clip_id();
        let mut clip = Clip::from_stereo_audio(cid, 500, vec![0.1; 20_000], None);
        clip.trim_start = 1_000;
        clip.trim_end = Some(15_000);
        clip.fade_in_frames = 2_400;
        clip.fade_out_frames = 1_200;
        p.tracks[0].clips.push(clip);
        assert!(p.repeat_track_clip(0).is_some()); // 2nd clip sharing Arc!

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

        let sb_path = temp_path("roundtrip_v2_test.sb");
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
        assert_eq!(
            loaded.master.polish,
            crate::audio::master::MasterPolishMode::Metal
        );
        assert!((loaded.master.volume - 0.94).abs() < 1e-5);
        assert!(loaded.master.mono);
        assert_eq!(loaded.sections.len(), 2);
        assert_eq!(loaded.sections[0].label, "Intro");
        assert_eq!(loaded.sections[1].label, "Chorus");
        assert_eq!(loaded.tracks.len(), 3);

        assert_eq!(loaded.tracks[0].name, "Rhythm Crunch");
        assert_eq!(loaded.tracks[0].clips.len(), 2);
        assert_eq!(loaded.tracks[0].clips[0].start_frame, 500);
        assert_eq!(loaded.tracks[0].clips[0].trim_start, 1_000);
        assert_eq!(loaded.tracks[0].clips[0].trim_end, Some(15_000));
        assert_eq!(loaded.tracks[0].clips[0].fade_in_frames, 2_400);
        assert_eq!(loaded.tracks[0].clips[0].fade_out_frames, 1_200);
        assert_eq!(loaded.tracks[0].clips[0].visible_len(), 14_000);
        assert_eq!(loaded.tracks[0].clips[1].start_frame, 14_500);
        assert!((loaded.tracks[0].volume - 0.92).abs() < 1e-5);
        assert!((loaded.tracks[0].pan - (-0.5)).abs() < 1e-5);
        assert_eq!(
            loaded.tracks[0].fx,
            crate::audio::fx::FxPreset::ThrashMetal.to_config()
        );
        assert!(loaded.loop_enabled);
        assert_eq!(loaded.loop_start_bar, 2);
        assert_eq!(loaded.loop_end_bar, 6);

        assert!(loaded.tracks[1].is_empty());
        assert!(loaded.tracks[1].muted);

        assert!(loaded.tracks[2].is_backing);
        assert!(loaded.tracks[2].is_stereo());
        assert_eq!(*loaded.tracks[2].clips[0].samples, vec![0.3, 0.4, 0.5]);
        assert_eq!(
            loaded.tracks[2].clips[0].right_samples.as_deref().map(Vec::as_slice),
            Some(&[-0.3, -0.4, -0.5][..])
        );
    }

    #[test]
    fn export_mix_wav_writes_valid_stereo_16bit_wav() {
        let mut p = Project::new();
        p.tracks[0].volume = 1.0;
        let c0 = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(c0, 0, vec![0.5; 4_800], None));
        p.tracks[1].muted = true;
        let c1 = p.alloc_clip_id();
        p.tracks[1]
            .clips
            .push(Clip::from_stereo_audio(c1, 0, vec![-0.5; 4_800], None));

        let wav_path = temp_path("export_test.wav");
        let summary = export_mix_wav(p.build_mix_snapshot(), p.bpm, None, p.master, &wav_path)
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
        let expected = (0.5 * std::f32::consts::FRAC_1_SQRT_2 * 32767.0).round() as i16;
        assert!((samples[0] - expected).abs() <= 2);
        assert!((samples[1] - expected).abs() <= 2);

        let _ = fs::remove_file(&wav_path);
    }
}
