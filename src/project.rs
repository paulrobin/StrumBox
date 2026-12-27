use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

use crate::audio::drums::DrumPattern;
use crate::audio::metronome::Metronome;
use crate::audio::mixer::{MixClip, MixTrack};
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;

/// Number of 48 kHz samples summarized into one waveform peak bin (~10.7 ms per bin).
pub const SAMPLES_PER_PEAK_BIN: usize = 512;

/// Minimum trimmed clip length (0.1 seconds at 48 kHz) so a clip can never be squished to zero.
pub const MIN_CLIP_FRAMES: usize = 4_800;

/// Maximum undo steps kept in memory.
const MAX_UNDO_STEPS: usize = 25;

/// Visual color theme for a single track lane or section marker.
#[derive(Debug, Clone, Copy)]
pub struct TrackColor {
    pub accent: Color32,
    pub soft: Color32,
    pub border: Color32,
    pub text: Color32,
}

pub const TRACK_PALETTE: [TrackColor; 6] = [
    // 0: Coral
    TrackColor {
        accent: Color32::from_rgb(0xFF, 0x6B, 0x6B),
        soft: Color32::from_rgb(0xFF, 0xEA, 0xEA),
        border: Color32::from_rgb(0xFC, 0xA5, 0xA5),
        text: Color32::from_rgb(0xB9, 0x1C, 0x1C),
    },
    // 1: Sky Blue
    TrackColor {
        accent: Color32::from_rgb(0x38, 0xBD, 0xF8),
        soft: Color32::from_rgb(0xE0, 0xF2, 0xFE),
        border: Color32::from_rgb(0x7D, 0xD3, 0xFC),
        text: Color32::from_rgb(0x03, 0x69, 0xA1),
    },
    // 2: Sunny Amber
    TrackColor {
        accent: Color32::from_rgb(0xF5, 0x9E, 0x0B),
        soft: Color32::from_rgb(0xFE, 0xF3, 0xC7),
        border: Color32::from_rgb(0xFC, 0xD3, 0x4D),
        text: Color32::from_rgb(0xB4, 0x53, 0x09),
    },
    // 3: Mint Green (also used for imported backing tracks)
    TrackColor {
        accent: Color32::from_rgb(0x10, 0xB9, 0x81),
        soft: Color32::from_rgb(0xD1, 0xFA, 0xE5),
        border: Color32::from_rgb(0x6E, 0xE7, 0xB7),
        text: Color32::from_rgb(0x04, 0x78, 0x57),
    },
    // 4: Purple
    TrackColor {
        accent: Color32::from_rgb(0x8B, 0x5C, 0xF6),
        soft: Color32::from_rgb(0xED, 0xE9, 0xFE),
        border: Color32::from_rgb(0xC4, 0xB5, 0xFD),
        text: Color32::from_rgb(0x5B, 0x21, 0xB6),
    },
    // 5: Orange
    TrackColor {
        accent: Color32::from_rgb(0xF9, 0x73, 0x16),
        soft: Color32::from_rgb(0xFF, 0xED, 0xD5),
        border: Color32::from_rgb(0xFD, 0xBA, 0x74),
        text: Color32::from_rgb(0xC2, 0x41, 0x0C),
    },
];

pub fn palette_color(index: usize) -> TrackColor {
    TRACK_PALETTE[index % TRACK_PALETTE.len()]
}

/// Built-in friendly song section presets `(label, palette_color_index)`.
pub const SECTION_PRESETS: [(&str, usize); 6] = [
    ("Intro", 1),
    ("Verse", 3),
    ("Chorus", 0),
    ("Bridge", 4),
    ("Solo", 2),
    ("Outro", 5),
];

/// A clickable colored song section marker placed at a 1-indexed bar on the timeline.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SectionMarker {
    pub id: usize,
    /// 1-indexed bar number (e.g., `1` = Bar 1, `5` = Bar 5).
    pub bar: usize,
    pub label: String,
    pub color_index: usize,
}

/// One independent audio clip living on a multi-clip `Track` lane.
///
/// Audio buffers are stored in `Arc<Vec<f32>>` so splitting, repeating, and uploading
/// mix snapshots to the audio thread are zero-copy O(1) operations.
#[derive(Clone)]
pub struct Clip {
    pub id: usize,
    /// Timeline start position (in 48 kHz frames) where the visible (trimmed) clip begins.
    pub start_frame: usize,
    /// Non-destructive left crop index into `samples` (`0..effective_trim_end()`).
    pub trim_start: usize,
    /// Non-destructive right crop exclusive index into `samples` (`None` = full length).
    pub trim_end: Option<usize>,
    /// Musical fade-in length in 48 kHz frames (`0` = no fade-in).
    pub fade_in_frames: usize,
    /// Musical fade-out length in 48 kHz frames (`0` = no fade-out).
    pub fade_out_frames: usize,
    /// Mono / Left channel samples at 48 kHz.
    pub samples: Arc<Vec<f32>>,
    /// Optional Right channel samples for stereo imported backing / drum tracks.
    pub right_samples: Option<Arc<Vec<f32>>>,
    /// Precomputed (min, max) peaks per `SAMPLES_PER_PEAK_BIN` samples for fast 60fps drawing.
    pub peaks: Vec<(f32, f32)>,
    /// Number of samples currently accumulated into the last (partial) peak bin.
    partial_bin_count: usize,
}

impl Clip {
    pub fn new_empty(id: usize, start_frame: usize) -> Self {
        Self {
            id,
            start_frame,
            trim_start: 0,
            trim_end: None,
            fade_in_frames: 0,
            fade_out_frames: 0,
            samples: Arc::new(Vec::new()),
            right_samples: None,
            peaks: Vec::new(),
            partial_bin_count: 0,
        }
    }

    pub fn from_stereo_audio(
        id: usize,
        start_frame: usize,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) -> Self {
        let mut c = Self::new_empty(id, start_frame);
        c.set_stereo_audio(start_frame, left, right);
        c
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn is_stereo(&self) -> bool {
        self.right_samples.is_some()
    }

    #[inline]
    pub fn effective_trim_end(&self) -> usize {
        self.trim_end
            .unwrap_or(self.samples.len())
            .min(self.samples.len())
    }

    #[inline]
    pub fn visible_len(&self) -> usize {
        self.effective_trim_end().saturating_sub(self.trim_start)
    }

    #[inline]
    pub fn is_trimmed(&self) -> bool {
        self.trim_start > 0 || self.effective_trim_end() < self.samples.len()
    }

    #[inline]
    pub fn end_frame(&self) -> usize {
        let len = self.visible_len();
        if len == 0 {
            0
        } else {
            self.start_frame + len
        }
    }

    pub fn duration_seconds(&self) -> f64 {
        self.visible_len() as f64 / INTERNAL_SAMPLE_RATE as f64
    }

    /// Enforce valid non-destructive trim and fade bounds after loading or editing.
    pub fn clamp_bounds(&mut self) {
        let total = self.samples.len();
        if total == 0 {
            self.trim_start = 0;
            self.trim_end = None;
            self.fade_in_frames = 0;
            self.fade_out_frames = 0;
            return;
        }
        let min_len = MIN_CLIP_FRAMES.min(total);
        let mut end = self.trim_end.unwrap_or(total).min(total);
        let mut start = self.trim_start.min(total.saturating_sub(min_len));
        if end < start + min_len {
            end = (start + min_len).min(total);
            if end < start + min_len {
                start = end.saturating_sub(min_len);
            }
        }
        self.trim_start = start;
        self.trim_end = if end >= total { None } else { Some(end) };

        let vis = self.visible_len();
        self.fade_in_frames = self.fade_in_frames.min(vis);
        self.fade_out_frames = self.fade_out_frames.min(vis.saturating_sub(self.fade_in_frames / 2));
    }

    pub fn reset_trim(&mut self) {
        self.start_frame = self.start_frame.saturating_sub(self.trim_start);
        self.trim_start = 0;
        self.trim_end = None;
        self.clamp_bounds();
    }

    pub fn visible_peaks(&self) -> &[(f32, f32)] {
        if self.peaks.is_empty() || self.visible_len() == 0 {
            return &[];
        }
        let b0 = (self.trim_start / SAMPLES_PER_PEAK_BIN).min(self.peaks.len() - 1);
        let b1 = ((self.effective_trim_end() + SAMPLES_PER_PEAK_BIN - 1) / SAMPLES_PER_PEAK_BIN)
            .max(b0 + 1)
            .min(self.peaks.len());
        &self.peaks[b0..b1]
    }

    pub fn recompute_peaks(&mut self) {
        self.peaks.clear();
        let len = self.samples.len();
        if let Some(r_buf) = &self.right_samples {
            let n = len.min(r_buf.len());
            for chunk_idx in (0..n).step_by(SAMPLES_PER_PEAK_BIN) {
                let end = (chunk_idx + SAMPLES_PER_PEAK_BIN).min(n);
                let mut mn = f32::MAX;
                let mut mx = f32::MIN;
                for i in chunk_idx..end {
                    let l = self.samples[i];
                    let r = r_buf[i];
                    mn = mn.min(l).min(r);
                    mx = mx.max(l).max(r);
                }
                self.peaks.push((mn, mx));
            }
            self.partial_bin_count = n % SAMPLES_PER_PEAK_BIN;
        } else {
            for chunk_idx in (0..len).step_by(SAMPLES_PER_PEAK_BIN) {
                let end = (chunk_idx + SAMPLES_PER_PEAK_BIN).min(len);
                let mut mn = f32::MAX;
                let mut mx = f32::MIN;
                for &s in &self.samples[chunk_idx..end] {
                    mn = mn.min(s);
                    mx = mx.max(s);
                }
                self.peaks.push((mn, mx));
            }
            self.partial_bin_count = len % SAMPLES_PER_PEAK_BIN;
        }
    }

    pub fn set_stereo_audio(
        &mut self,
        start_frame: usize,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) {
        self.start_frame = start_frame;
        self.trim_start = 0;
        self.trim_end = None;
        self.fade_in_frames = 0;
        self.fade_out_frames = 0;
        if let Some(r_buf) = right {
            let len = left.len().min(r_buf.len());
            self.samples = Arc::new(left[..len].to_vec());
            self.right_samples = Some(Arc::new(r_buf[..len].to_vec()));
        } else {
            self.samples = Arc::new(left);
            self.right_samples = None;
        }
        self.recompute_peaks();
    }

    /// Append newly recorded 48 kHz mono samples and incrementally update peak bins in O(n).
    pub fn append_samples(&mut self, incoming: &[f32]) {
        if incoming.is_empty() {
            return;
        }
        Arc::make_mut(&mut self.samples).extend_from_slice(incoming);

        for &s in incoming {
            if self.partial_bin_count == 0 {
                self.peaks.push((s, s));
                self.partial_bin_count = 1;
            } else {
                if let Some((min_v, max_v)) = self.peaks.last_mut() {
                    if s < *min_v {
                        *min_v = s;
                    }
                    if s > *max_v {
                        *max_v = s;
                    }
                }
                self.partial_bin_count += 1;
            }
            if self.partial_bin_count >= SAMPLES_PER_PEAK_BIN {
                self.partial_bin_count = 0;
            }
        }
    }

    /// Measure peak absolute sample amplitude across this clip's visible region.
    pub fn visible_peak_amplitude(&self) -> f32 {
        let ts = self.trim_start.min(self.samples.len());
        let te = self.effective_trim_end().min(self.samples.len());
        let mut peak = 0.0f32;
        for &s in &self.samples[ts..te] {
            peak = peak.max(s.abs());
        }
        if let Some(r_buf) = &self.right_samples {
            let r_te = te.min(r_buf.len());
            let r_ts = ts.min(r_te);
            for &s in &r_buf[r_ts..r_te] {
                peak = peak.max(s.abs());
            }
        }
        peak
    }

    /// Scale all samples on this clip by `factor` (used by Auto-Level) and refresh peaks.
    pub fn scale_samples(&mut self, factor: f32) {
        for s in Arc::make_mut(&mut self.samples).iter_mut() {
            *s = (*s * factor).clamp(-1.0, 1.0);
        }
        if let Some(r_arc) = &mut self.right_samples {
            for s in Arc::make_mut(r_arc).iter_mut() {
                *s = (*s * factor).clamp(-1.0, 1.0);
            }
        }
        self.recompute_peaks();
    }

    pub fn to_mix_clip(&self) -> MixClip {
        MixClip {
            start_frame: self.start_frame,
            trim_start: self.trim_start,
            trim_end: self.effective_trim_end(),
            fade_in_frames: self.fade_in_frames,
            fade_out_frames: self.fade_out_frames,
            samples_l: Arc::clone(&self.samples),
            samples_r: self.right_samples.as_ref().map(Arc::clone),
        }
    }
}

/// A single audio track lane holding zero, one, or many independent `Clip`s.
#[derive(Clone)]
pub struct Track {
    pub id: usize,
    pub name: String,
    pub color_index: usize,
    pub color: TrackColor,
    /// True for imported `.mp3`/`.wav` backing tracks (protected from accidental overwrite).
    pub is_backing: bool,
    /// All audio clips placed on this lane.
    pub clips: Vec<Clip>,
    pub volume: f32,
    /// Stereo pan (`-1.0` = Left, `0.0` = Center, `+1.0` = Right).
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
}

impl Track {
    pub fn new(id: usize, name: impl Into<String>, color_index: usize) -> Self {
        Self {
            id,
            name: name.into(),
            color_index: color_index % TRACK_PALETTE.len(),
            color: palette_color(color_index),
            is_backing: false,
            clips: Vec::new(),
            volume: 0.85,
            pan: 0.0,
            muted: false,
            solo: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.clips.iter().all(Clip::is_empty)
    }

    #[cfg(test)]
    pub fn is_stereo(&self) -> bool {
        self.clips.iter().any(Clip::is_stereo)
    }

    pub fn is_trimmed(&self) -> bool {
        self.clips.iter().any(Clip::is_trimmed)
    }

    pub fn end_frame(&self) -> usize {
        self.clips.iter().map(Clip::end_frame).max().unwrap_or(0)
    }

    pub fn total_visible_len(&self) -> usize {
        self.clips.iter().map(Clip::visible_len).sum()
    }

    pub fn duration_seconds(&self) -> f64 {
        self.total_visible_len() as f64 / INTERNAL_SAMPLE_RATE as f64
    }

    pub fn clamp_all_bounds(&mut self) {
        self.clips.retain(|c| !c.samples.is_empty());
        for c in &mut self.clips {
            c.clamp_bounds();
        }
    }

    pub fn reset_all_trims(&mut self) {
        for c in &mut self.clips {
            c.reset_trim();
        }
    }

    pub fn clear(&mut self) {
        self.clips.clear();
    }

    pub fn clip_by_id(&self, clip_id: usize) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == clip_id)
    }

    pub fn clip_by_id_mut(&mut self, clip_id: usize) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|c| c.id == clip_id)
    }

    pub fn to_mix_track(&self) -> MixTrack {
        MixTrack {
            id: self.id,
            clips: self.clips.iter().map(Clip::to_mix_clip).collect(),
            volume: self.volume,
            pan: self.pan,
            muted: self.muted,
            solo: self.solo,
            excluded_for_record: false,
            cur_gain_l: 0.0,
            cur_gain_r: 0.0,
        }
    }
}

/// Reversible action stored on the project's undo stack.
pub enum UndoAction {
    RestoreTrackClips {
        track_id: usize,
        prev_clips: Vec<Clip>,
        description: String,
    },
    RestoreDeletedTrack {
        index: usize,
        track: Track,
        description: String,
    },
    RemoveAddedTrack {
        track_id: usize,
        description: String,
    },
    MoveTrack {
        from: usize,
        to: usize,
        description: String,
    },
    RestoreSections {
        prev_sections: Vec<SectionMarker>,
        description: String,
    },
}

impl UndoAction {
    pub fn description(&self) -> &str {
        match self {
            Self::RestoreTrackClips { description, .. } => description,
            Self::RestoreDeletedTrack { description, .. } => description,
            Self::RemoveAddedTrack { description, .. } => description,
            Self::MoveTrack { description, .. } => description,
            Self::RestoreSections { description, .. } => description,
        }
    }
}

/// Top-level StrumBox multi-track song state.
pub struct Project {
    pub name: String,
    pub bpm: u16,
    pub click_enabled: bool,
    pub count_in_enabled: bool,
    /// Built-in 6-piece drum machine pattern synced live to `bpm`.
    pub drums: DrumPattern,
    /// A-B practice/jam loop section (1-indexed bars: `loop_start_bar .. loop_end_bar`).
    pub loop_enabled: bool,
    pub loop_start_bar: usize,
    pub loop_end_bar: usize,
    /// Clickable colored song section markers (`Intro`, `Verse`, `Chorus`, etc.).
    pub sections: Vec<SectionMarker>,
    /// When true, dragging/trimming clips snaps to musical beat lines (hold Shift to temporarily toggle).
    pub snap_to_beat: bool,
    /// WASAPI overdub sync compensation in milliseconds (nudges new takes earlier).
    pub sync_offset_ms: u32,
    pub tracks: Vec<Track>,
    pub active_track: usize,
    /// Optional currently selected clip `(track_id, clip_id)` for Split / Repeat / Delete.
    pub selected_clip: Option<(usize, usize)>,
    /// Path to the currently open/saved `.sb` song file, if any.
    pub current_file: Option<PathBuf>,
    /// True whenever the song has unsaved changes.
    pub dirty: bool,
    next_id: usize,
    next_clip_id: usize,
    next_section_id: usize,
    color_cursor: usize,
    undo_stack: Vec<UndoAction>,
}

impl Project {
    pub fn new() -> Self {
        let t1 = Track::new(1, "Guitar 1", 0);
        let t2 = Track::new(2, "Guitar 2", 1);
        Self {
            name: "My First Riff".to_string(),
            bpm: 100,
            click_enabled: true,
            count_in_enabled: true,
            drums: DrumPattern::default(),
            loop_enabled: false,
            loop_start_bar: 1,
            loop_end_bar: 5,
            sections: Vec::new(),
            snap_to_beat: false,
            sync_offset_ms: 35,
            tracks: vec![t1, t2],
            active_track: 0,
            selected_clip: None,
            current_file: None,
            dirty: false,
            next_id: 3,
            next_clip_id: 1,
            next_section_id: 1,
            color_cursor: 2,
            undo_stack: Vec::new(),
        }
    }

    /// Reconstruct a loaded `.sb` song cleanly with valid IDs, active track, and color cursor.
    #[allow(clippy::too_many_arguments)]
    pub fn from_loaded(
        name: String,
        bpm: u16,
        click_enabled: bool,
        count_in_enabled: bool,
        sync_offset_ms: u32,
        drums: DrumPattern,
        loop_enabled: bool,
        loop_start_bar: usize,
        loop_end_bar: usize,
        mut sections: Vec<SectionMarker>,
        mut tracks: Vec<Track>,
        active_track: usize,
        file_path: PathBuf,
    ) -> Self {
        if tracks.is_empty() {
            tracks.push(Track::new(1, "Guitar 1", 0));
        }
        let mut max_clip_id = 0usize;
        for t in &mut tracks {
            t.clamp_all_bounds();
            for c in &mut t.clips {
                if c.id == 0 {
                    max_clip_id += 1;
                    c.id = max_clip_id;
                } else {
                    max_clip_id = max_clip_id.max(c.id);
                }
            }
        }
        sections.sort_by_key(|s| s.bar);
        let mut max_sec_id = 0usize;
        for s in &mut sections {
            s.bar = s.bar.max(1);
            if s.id == 0 {
                max_sec_id += 1;
                s.id = max_sec_id;
            } else {
                max_sec_id = max_sec_id.max(s.id);
            }
        }

        let max_id = tracks.iter().map(|t| t.id).max().unwrap_or(0);
        let color_cursor = tracks.len();
        let mut active = active_track.min(tracks.len() - 1);
        if tracks[active].is_backing {
            if let Some(g) = tracks.iter().position(|t| !t.is_backing) {
                active = g;
            }
        }
        let ls = loop_start_bar.max(1);
        let le = loop_end_bar.max(ls + 1);
        Self {
            name,
            bpm: bpm.clamp(60, 180),
            click_enabled,
            count_in_enabled,
            drums,
            loop_enabled,
            loop_start_bar: ls,
            loop_end_bar: le,
            sections,
            snap_to_beat: false,
            sync_offset_ms: sync_offset_ms.min(150),
            tracks,
            active_track: active,
            selected_clip: None,
            current_file: Some(file_path),
            dirty: false,
            next_id: max_id + 1,
            next_clip_id: max_clip_id + 1,
            next_section_id: max_sec_id + 1,
            color_cursor,
            undo_stack: Vec::new(),
        }
    }

    pub fn alloc_clip_id(&mut self) -> usize {
        let id = self.next_clip_id;
        self.next_clip_id += 1;
        id
    }

    pub fn active_track(&self) -> &Track {
        &self.tracks[self.active_track]
    }

    pub fn active_track_mut(&mut self) -> &mut Track {
        &mut self.tracks[self.active_track]
    }

    /// Replace all clips on `track_idx` with a single fresh clip ready to record at `start_frame`.
    /// Returns the new clip's ID.
    pub fn prepare_track_for_recording(&mut self, track_idx: usize, start_frame: usize) -> usize {
        let clip_id = self.alloc_clip_id();
        if let Some(t) = self.tracks.get_mut(track_idx) {
            t.clips.clear();
            t.clips.push(Clip::new_empty(clip_id, start_frame));
            self.selected_clip = Some((t.id, clip_id));
        }
        clip_id
    }

    /// Append live recorded samples onto the active track's recording clip.
    pub fn append_recording_samples(&mut self, incoming: &[f32]) {
        if incoming.is_empty() {
            return;
        }
        let active = self.active_track;
        if self.tracks[active].clips.is_empty() {
            let cid = self.alloc_clip_id();
            self.tracks[active].clips.push(Clip::new_empty(cid, 0));
        }
        if let Some(last) = self.tracks[active].clips.last_mut() {
            last.append_samples(incoming);
        }
    }

    /// Timeline frame at the leading edge of the active recording clip.
    pub fn active_recording_playhead(&self) -> usize {
        self.tracks[self.active_track]
            .clips
            .last()
            .map(|c| c.start_frame + c.samples.len())
            .unwrap_or(0)
    }

    /// Add a new guitar track and select it for recording.
    pub fn add_guitar_track(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let color_index = self.color_cursor % TRACK_PALETTE.len();
        self.color_cursor += 1;

        let guitar_count = self.tracks.iter().filter(|t| !t.is_backing).count();
        let name = format!("Guitar {}", guitar_count + 1);
        self.tracks.push(Track::new(id, name, color_index));
        self.active_track = self.tracks.len() - 1;
        self.dirty = true;
        self.active_track
    }

    /// Add an imported stereo/mono backing track (MP3/WAV) without stealing the guitar target.
    pub fn add_backing_track(
        &mut self,
        name: String,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let clip_id = self.alloc_clip_id();
        let mut track = Track::new(id, name, 3);
        track.is_backing = true;
        track.volume = 0.72;
        track
            .clips
            .push(Clip::from_stereo_audio(clip_id, 0, left, right));
        self.tracks.push(track);
        self.dirty = true;
        self.tracks.len() - 1
    }

    /// Add a bounced drum-machine groove onto its own purple track lane (Undoable).
    pub fn add_drum_audio_track(
        &mut self,
        name: String,
        left: Vec<f32>,
        right: Vec<f32>,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let clip_id = self.alloc_clip_id();
        let mut track = Track::new(id, name.clone(), 4);
        track.is_backing = true;
        track.volume = 0.80;
        track
            .clips
            .push(Clip::from_stereo_audio(clip_id, 0, left, Some(right)));
        self.tracks.push(track);
        self.dirty = true;
        self.push_undo(UndoAction::RemoveAddedTrack {
            track_id: id,
            description: format!("add \"{name}\""),
        });
        self.tracks.len() - 1
    }

    /// Duplicate a track onto a new track right below it (Undoable).
    pub fn duplicate_track(&mut self, index: usize) -> Option<String> {
        let orig = self.tracks.get(index)?.clone();
        let id = self.next_id;
        self.next_id += 1;
        let color_index = self.color_cursor % TRACK_PALETTE.len();
        self.color_cursor += 1;

        let orig_name = orig.name.clone();
        let orig_end = orig.end_frame();
        let min_start = orig
            .clips
            .iter()
            .map(|c| c.start_frame)
            .min()
            .unwrap_or(0);
        let shift = orig_end.saturating_sub(min_start);

        let mut copy = orig;
        copy.id = id;
        copy.name = format!("{orig_name} (Copy)");
        if !copy.is_backing {
            copy.color_index = color_index;
            copy.color = palette_color(color_index);
        }
        for c in &mut copy.clips {
            c.id = self.alloc_clip_id();
            c.start_frame += shift;
        }
        copy.solo = false;

        let insert_at = (index + 1).min(self.tracks.len());
        self.tracks.insert(insert_at, copy);
        if !self.tracks[insert_at].is_backing {
            self.active_track = insert_at;
        }
        self.dirty = true;
        self.push_undo(UndoAction::RemoveAddedTrack {
            track_id: id,
            description: format!("duplicate \"{orig_name}\""),
        });
        Some(format!(
            "Duplicated \"{orig_name}\" onto a new track below!"
        ))
    }

    /// Repeat the selected (or last) clip as a **new independent clip on the SAME track**
    /// placed immediately after the track's rightmost clip (Undoable).
    pub fn repeat_track_clip(&mut self, index: usize) -> Option<String> {
        let track = self.tracks.get(index)?;
        if track.is_empty() {
            return None;
        }
        let track_id = track.id;
        let name = track.name.clone();

        // Pick the selected clip if it belongs to this track, otherwise the rightmost clip
        let source_clip = self
            .selected_clip
            .and_then(|(tid, cid)| {
                if tid == track_id {
                    track.clip_by_id(cid)
                } else {
                    None
                }
            })
            .or_else(|| track.clips.iter().max_by_key(|c| c.end_frame()))?
            .clone();

        let place_at = track.end_frame();
        self.push_track_clips_undo(index, "repeat");

        let new_clip_id = self.alloc_clip_id();
        let mut repeated = source_clip;
        repeated.id = new_clip_id;
        repeated.start_frame = place_at;

        self.tracks[index].clips.push(repeated);
        self.selected_clip = Some((track_id, new_clip_id));
        self.dirty = true;

        let count = self.tracks[index].clips.len();
        Some(format!(
            "Repeated clip on \"{name}\" ({count} clips on this lane)"
        ))
    }

    /// Split a clip on `track_idx` cleanly at `playhead_frame` into two independent clips (Undoable).
    pub fn split_track_at_frame(&mut self, track_idx: usize, playhead_frame: usize) -> Option<String> {
        let track = self.tracks.get(track_idx)?;
        let track_id = track.id;
        let name = track.name.clone();

        // Find a clip strictly covering `playhead_frame` with >= MIN_CLIP_FRAMES on both sides
        let clip_idx = track.clips.iter().position(|c| {
            let s = c.start_frame;
            let e = c.end_frame();
            playhead_frame >= s + MIN_CLIP_FRAMES && playhead_frame + MIN_CLIP_FRAMES <= e
        })?;

        self.push_track_clips_undo(track_idx, "split");

        let right_clip_id = self.alloc_clip_id();
        let orig = self.tracks[track_idx].clips[clip_idx].clone();
        let split_offset = playhead_frame - orig.start_frame;
        let split_sample = orig.trim_start + split_offset;

        let mut left_clip = orig.clone();
        left_clip.trim_end = Some(split_sample);
        left_clip.fade_out_frames = 0;
        left_clip.clamp_bounds();

        let mut right_clip = orig;
        right_clip.id = right_clip_id;
        right_clip.start_frame = playhead_frame;
        right_clip.trim_start = split_sample;
        right_clip.fade_in_frames = 0;
        right_clip.clamp_bounds();

        self.tracks[track_idx].clips[clip_idx] = left_clip;
        self.tracks[track_idx].clips.insert(clip_idx + 1, right_clip);
        self.selected_clip = Some((track_id, right_clip_id));
        self.dirty = true;

        Some(format!("Split \"{name}\" cleanly into 2 clips!"))
    }

    /// Delete one specific clip from a multi-clip track (Undoable).
    pub fn delete_clip(&mut self, track_id: usize, clip_id: usize) -> Option<String> {
        let track_idx = self.tracks.iter().position(|t| t.id == track_id)?;
        let clip_pos = self.tracks[track_idx]
            .clips
            .iter()
            .position(|c| c.id == clip_id)?;
        let name = self.tracks[track_idx].name.clone();

        self.push_track_clips_undo(track_idx, "delete clip");
        self.tracks[track_idx].clips.remove(clip_pos);
        if self.selected_clip == Some((track_id, clip_id)) {
            self.selected_clip = None;
        }
        self.dirty = true;
        Some(format!("Deleted clip from \"{name}\" (Ctrl+Z to undo)"))
    }

    /// One-click Auto-Level: normalizes a quiet track's clips cleanly to -3 dBFS (0.707)
    /// with a +18 dB safety cap so silent noise floors aren't blown up (Undoable).
    pub fn auto_level_track(&mut self, index: usize) -> Option<String> {
        let track = self.tracks.get(index)?;
        if track.is_empty() {
            return None;
        }
        let name = track.name.clone();
        let peak = track
            .clips
            .iter()
            .map(Clip::visible_peak_amplitude)
            .fold(0.0f32, f32::max);

        if peak < 1e-4 {
            return Some(format!("\"{name}\" looks completely silent — nothing to boost!"));
        }

        const TARGET_PEAK: f32 = 0.707; // -3 dBFS sweet spot
        const MAX_BOOST: f32 = 8.0; // +18 dB cap so background hiss stays controlled
        let factor = (TARGET_PEAK / peak).clamp(0.25, MAX_BOOST);

        if (factor - 1.0).abs() < 0.04 {
            return Some(format!("\"{name}\" is already at a great level!"));
        }

        self.push_track_clips_undo(index, "auto-level");
        for clip in &mut self.tracks[index].clips {
            clip.scale_samples(factor);
        }
        self.dirty = true;

        let db = 20.0 * factor.log10();
        let sign = if db >= 0.0 { "+" } else { "" };
        Some(format!("Auto-leveled \"{name}\" ({sign}{db:.1} dB)!"))
    }

    /// Add or replace a song section marker at 1-indexed `bar` (Undoable).
    pub fn add_section_marker(
        &mut self,
        bar: usize,
        label: impl Into<String>,
        color_index: usize,
    ) -> String {
        let bar = bar.max(1);
        let label = label.into();
        let prev = self.sections.clone();
        self.push_undo(UndoAction::RestoreSections {
            prev_sections: prev,
            description: format!("add \"{label}\" marker at Bar {bar}"),
        });

        // Replace existing marker on the same bar if one exists
        self.sections.retain(|s| s.bar != bar);
        let id = self.next_section_id;
        self.next_section_id += 1;
        self.sections.push(SectionMarker {
            id,
            bar,
            label: label.clone(),
            color_index: color_index % TRACK_PALETTE.len(),
        });
        self.sections.sort_by_key(|s| s.bar);
        self.dirty = true;
        format!("Marked Bar {bar} as \"{label}\"")
    }

    /// Remove a song section marker by ID (Undoable).
    pub fn remove_section_marker(&mut self, id: usize) -> Option<String> {
        let pos = self.sections.iter().position(|s| s.id == id)?;
        let label = self.sections[pos].label.clone();
        let prev = self.sections.clone();
        self.push_undo(UndoAction::RestoreSections {
            prev_sections: prev,
            description: format!("remove \"{label}\" marker"),
        });
        self.sections.remove(pos);
        self.dirty = true;
        Some(format!("Removed \"{label}\" marker"))
    }

    /// Convert a 1-indexed bar number to its 48 kHz frame position at current BPM.
    pub fn bar_to_frame(&self, bar: usize) -> usize {
        let frames_per_bar = (Metronome::frames_per_beat(self.bpm) * 4.0).round() as usize;
        bar.saturating_sub(1) * frames_per_bar
    }

    /// Convert a 48 kHz frame position to its nearest 1-indexed bar number.
    pub fn frame_to_bar(&self, frame: usize) -> usize {
        let frames_per_bar = (Metronome::frames_per_beat(self.bpm) * 4.0).round().max(1.0);
        ((frame as f64 / frames_per_bar).floor() as usize) + 1
    }

    /// Convert the 1-indexed bar loop range `(loop_start_bar .. loop_end_bar)` into 48 kHz frames.
    pub fn loop_frame_range(&self) -> (usize, usize) {
        let frames_per_bar = (Metronome::frames_per_beat(self.bpm) * 4.0).round() as usize;
        let start_bar = self.loop_start_bar.max(1);
        let end_bar = self.loop_end_bar.max(start_bar + 1);
        (
            (start_bar - 1) * frames_per_bar,
            (end_bar - 1) * frames_per_bar,
        )
    }

    /// Guarantee that `active_track` points to a guitar track (not a backing track) before recording.
    pub fn ensure_guitar_record_target(&mut self) -> usize {
        if let Some(t) = self.tracks.get(self.active_track) {
            if !t.is_backing {
                return self.active_track;
            }
        }
        if let Some(idx) = self.tracks.iter().position(|t| !t.is_backing) {
            self.active_track = idx;
            idx
        } else {
            self.add_guitar_track()
        }
    }

    /// Delete a track (or clear it if it's the only track left), pushing an undo entry.
    pub fn delete_track(&mut self, index: usize) -> Option<String> {
        if index >= self.tracks.len() {
            return None;
        }
        self.dirty = true;
        if self.tracks.len() <= 1 {
            self.push_track_clips_undo(index, "clear");
            let name = self.tracks[index].name.clone();
            self.tracks[index].clear();
            self.selected_clip = None;
            return Some(format!("Cleared \"{name}\""));
        }

        let removed = self.tracks.remove(index);
        if self.selected_clip.map(|(tid, _)| tid) == Some(removed.id) {
            self.selected_clip = None;
        }
        let name = removed.name.clone();
        self.push_undo(UndoAction::RestoreDeletedTrack {
            index,
            track: removed,
            description: format!("delete \"{name}\""),
        });
        if self.active_track >= self.tracks.len() {
            self.active_track = self.tracks.len() - 1;
        } else if self.active_track > index {
            self.active_track -= 1;
        }
        if self.tracks[self.active_track].is_backing {
            if let Some(g_idx) = self.tracks.iter().position(|t| !t.is_backing) {
                self.active_track = g_idx;
            }
        }
        Some(format!("Removed \"{name}\" (click Undo to bring it back)"))
    }

    /// Move a track from `from` to `to` vertically on the timeline (Undoable).
    pub fn move_track(&mut self, from: usize, to: usize) -> Option<String> {
        let len = self.tracks.len();
        if from >= len || to >= len || from == to {
            return None;
        }
        let active_id = self.tracks[self.active_track].id;
        let track = self.tracks.remove(from);
        let name = track.name.clone();
        self.tracks.insert(to, track);

        if let Some(new_active) = self.tracks.iter().position(|t| t.id == active_id) {
            self.active_track = new_active;
        }

        let dir = if to < from { "up" } else { "down" };
        self.push_undo(UndoAction::MoveTrack {
            from,
            to,
            description: format!("move \"{name}\" {dir}"),
        });
        self.dirty = true;
        Some(format!("Moved \"{name}\" {dir}"))
    }

    /// Snapshot all clips on `track_index` onto the undo stack (cheap O(1) per `Arc` audio buffer).
    pub fn push_track_clips_undo(&mut self, track_index: usize, verb: &str) {
        let Some(t) = self.tracks.get(track_index) else {
            return;
        };
        let desc = format!("{verb} on \"{}\"", t.name);
        self.push_undo(UndoAction::RestoreTrackClips {
            track_id: t.id,
            prev_clips: t.clips.clone(),
            description: desc,
        });
    }

    /// Push a pre-captured clip list snapshot onto the undo stack (used after interactive drags).
    pub fn push_captured_clips_undo(
        &mut self,
        track_id: usize,
        prev_clips: Vec<Clip>,
        description: String,
    ) {
        self.push_undo(UndoAction::RestoreTrackClips {
            track_id,
            prev_clips,
            description,
        });
    }

    fn push_undo(&mut self, action: UndoAction) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(action);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn next_undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(UndoAction::description)
    }

    pub fn undo(&mut self) -> Option<String> {
        let action = self.undo_stack.pop()?;
        self.dirty = true;
        match action {
            UndoAction::RestoreTrackClips {
                track_id,
                prev_clips,
                description,
            } => {
                if let Some((idx, t)) = self
                    .tracks
                    .iter_mut()
                    .enumerate()
                    .find(|(_, t)| t.id == track_id)
                {
                    t.clips = prev_clips;
                    t.clamp_all_bounds();
                    if !t.is_backing {
                        self.active_track = idx;
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::RestoreDeletedTrack {
                index,
                track,
                description,
            } => {
                let insert_at = index.min(self.tracks.len());
                let is_backing = track.is_backing;
                self.tracks.insert(insert_at, track);
                if !is_backing {
                    self.active_track = insert_at;
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::RemoveAddedTrack {
                track_id,
                description,
            } => {
                if self.tracks.len() > 1 {
                    if let Some(pos) = self.tracks.iter().position(|t| t.id == track_id) {
                        self.tracks.remove(pos);
                        if self.active_track >= self.tracks.len() {
                            self.active_track = self.tracks.len() - 1;
                        }
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::MoveTrack {
                from,
                to,
                description,
            } => {
                if to < self.tracks.len() && from < self.tracks.len() {
                    let active_id = self.tracks[self.active_track].id;
                    let track = self.tracks.remove(to);
                    self.tracks.insert(from, track);
                    if let Some(new_active) = self.tracks.iter().position(|t| t.id == active_id) {
                        self.active_track = new_active;
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::RestoreSections {
                prev_sections,
                description,
            } => {
                self.sections = prev_sections;
                Some(format!("Undid {description}"))
            }
        }
    }

    pub fn is_track_audible(&self, index: usize) -> bool {
        let Some(track) = self.tracks.get(index) else {
            return false;
        };
        let any_solo = self.tracks.iter().any(|t| t.solo);
        if any_solo {
            track.solo
        } else {
            !track.muted
        }
    }

    pub fn has_other_audible_audio(&self, exclude_track_id: usize) -> bool {
        let any_other_solo = self
            .tracks
            .iter()
            .any(|t| t.id != exclude_track_id && t.solo);
        self.tracks.iter().any(|t| {
            if t.id == exclude_track_id || t.is_empty() {
                return false;
            }
            if any_other_solo {
                t.solo
            } else {
                !t.muted
            }
        })
    }

    pub fn total_frames(&self) -> usize {
        self.tracks.iter().map(Track::end_frame).max().unwrap_or(0)
    }

    pub fn has_any_audio(&self) -> bool {
        self.tracks.iter().any(|t| !t.is_empty())
    }

    pub fn build_mix_snapshot(&self) -> Vec<MixTrack> {
        self.tracks.iter().map(Track::to_mix_track).collect()
    }

    pub fn safe_file_stem(&self) -> String {
        let cleaned: String = self
            .name
            .chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
                _ => c,
            })
            .collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            "My Song".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_append_and_peak_binning() {
        let mut c = Clip::new_empty(1, 0);
        assert!(c.is_empty());

        let mut chunk = vec![0.1f32; SAMPLES_PER_PEAK_BIN];
        chunk[10] = -0.8;
        chunk[20] = 0.9;
        c.append_samples(&chunk);

        assert_eq!(c.samples.len(), SAMPLES_PER_PEAK_BIN);
        assert_eq!(c.peaks.len(), 1);
        assert!((c.peaks[0].0 - (-0.8)).abs() < 1e-6);
        assert!((c.peaks[0].1 - 0.9).abs() < 1e-6);

        c.append_samples(&vec![0.25f32; 100]);
        assert_eq!(c.peaks.len(), 2);
        assert!((c.peaks[1].1 - 0.25).abs() < 1e-6);
    }

    #[test]
    fn split_creates_two_independent_clips_and_undoes_cleanly() {
        let mut p = Project::new();
        let cid = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(cid, 0, vec![0.4; 48_000], None));

        // Split cleanly in half at 24,000 frames (0.5s)
        assert!(p.split_track_at_frame(0, 24_000).is_some());
        assert_eq!(p.tracks[0].clips.len(), 2);
        assert_eq!(p.tracks[0].clips[0].start_frame, 0);
        assert_eq!(p.tracks[0].clips[0].visible_len(), 24_000);
        assert_eq!(p.tracks[0].clips[1].start_frame, 24_000);
        assert_eq!(p.tracks[0].clips[1].visible_len(), 24_000);

        // Undo restores single original full clip
        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].clips.len(), 1);
        assert_eq!(p.tracks[0].clips[0].visible_len(), 48_000);
    }

    #[test]
    fn repeat_adds_second_independent_clip_on_same_track() {
        let mut p = Project::new();
        let cid = p.alloc_clip_id();
        let mut clip = Clip::from_stereo_audio(cid, 1_000, vec![0.5; 48_000], None);
        clip.trim_start = 12_000;
        clip.trim_end = Some(36_000);
        p.tracks[0].clips.push(clip);

        assert!(p.repeat_track_clip(0).is_some());
        assert_eq!(p.tracks.len(), 2); // same track!
        assert_eq!(p.tracks[0].clips.len(), 2); // now 2 independent clips on track 0!
        assert_eq!(p.tracks[0].clips[1].start_frame, 25_000);
        assert_eq!(p.tracks[0].clips[1].visible_len(), 24_000);

        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].clips.len(), 1);
    }

    #[test]
    fn auto_level_boosts_quiet_track_and_undoes() {
        let mut p = Project::new();
        let cid = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(cid, 0, vec![0.1; 10_000], None));

        assert!(p.auto_level_track(0).is_some());
        let boosted_peak = p.tracks[0].clips[0].visible_peak_amplitude();
        assert!((boosted_peak - 0.707).abs() < 0.01);

        assert!(p.undo().is_some());
        assert!((p.tracks[0].clips[0].visible_peak_amplitude() - 0.1).abs() < 1e-4);
    }

    #[test]
    fn section_markers_sort_replace_and_undo() {
        let mut p = Project::new();
        p.add_section_marker(5, "Chorus", 0);
        p.add_section_marker(1, "Intro", 1);
        assert_eq!(p.sections.len(), 2);
        assert_eq!(p.sections[0].bar, 1);
        assert_eq!(p.sections[1].bar, 5);

        let intro_id = p.sections[0].id;
        assert!(p.remove_section_marker(intro_id).is_some());
        assert_eq!(p.sections.len(), 1);

        assert!(p.undo().is_some());
        assert_eq!(p.sections.len(), 2);
    }

    #[test]
    fn project_move_track_updates_active_track_and_undoes() {
        let mut p = Project::new();
        p.add_guitar_track();
        p.active_track = 0;
        let id1 = p.tracks[0].id;
        let id2 = p.tracks[1].id;
        let id3 = p.tracks[2].id;

        assert!(p.move_track(0, 2).is_some());
        assert_eq!(p.tracks[0].id, id2);
        assert_eq!(p.tracks[1].id, id3);
        assert_eq!(p.tracks[2].id, id1);
        assert_eq!(p.active_track, 2);

        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].id, id1);
        assert_eq!(p.active_track, 0);
    }

    #[test]
    fn project_multitrack_backing_solo_mute_and_undo() {
        let mut p = Project::new();
        assert_eq!(p.tracks.len(), 2);

        let b_idx = p.add_backing_track(
            "Rock Drums.mp3".into(),
            vec![0.4; 600],
            Some(vec![-0.5; 600]),
        );
        assert_eq!(b_idx, 2);
        assert!(p.tracks[b_idx].is_backing);
        assert!(p.tracks[b_idx].is_stereo());
        assert_eq!(p.active_track, 0);

        p.active_track = b_idx;
        assert_eq!(p.ensure_guitar_record_target(), 0);

        p.push_track_clips_undo(0, "recording");
        let cid = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(cid, 100, vec![0.5; 200], None));
        assert!(p.undo().is_some());
        assert!(p.tracks[0].is_empty());
    }
}
