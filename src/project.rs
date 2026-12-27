use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::Color32;

use crate::audio::drums::DrumPattern;
use crate::audio::metronome::Metronome;
use crate::audio::mixer::MixTrack;
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;

/// Number of 48 kHz samples summarized into one waveform peak bin (~10.7 ms per bin).
pub const SAMPLES_PER_PEAK_BIN: usize = 512;

/// Minimum trimmed clip length (0.1 seconds at 48 kHz) so a clip can never be squished to zero.
pub const MIN_CLIP_FRAMES: usize = 4_800;

/// Maximum undo steps kept in memory.
const MAX_UNDO_STEPS: usize = 20;

/// Visual color theme for a single track lane.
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

/// A single audio track containing 48 kHz mono (guitar) or stereo (imported backing) audio.
#[derive(Clone)]
pub struct Track {
    pub id: usize,
    pub name: String,
    pub color_index: usize,
    pub color: TrackColor,
    /// True for imported `.mp3`/`.wav` backing tracks (protected from accidental overwrite).
    pub is_backing: bool,
    /// Timeline start position (in 48 kHz frames) where the visible (trimmed) clip begins.
    pub start_frame: usize,
    /// Non-destructive left crop index into `samples` (`0..effective_trim_end()`).
    pub trim_start: usize,
    /// Non-destructive right crop exclusive index into `samples` (`None` = full length).
    pub trim_end: Option<usize>,
    /// Mono / Left channel samples at 48 kHz.
    pub samples: Vec<f32>,
    /// Optional Right channel samples for stereo imported backing tracks.
    pub right_samples: Option<Vec<f32>>,
    /// Precomputed (min, max) peaks per `SAMPLES_PER_PEAK_BIN` samples for fast 60fps drawing.
    pub peaks: Vec<(f32, f32)>,
    /// Number of samples currently accumulated into the last (partial) peak bin.
    partial_bin_count: usize,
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
            start_frame: 0,
            trim_start: 0,
            trim_end: None,
            samples: Vec::new(),
            right_samples: None,
            peaks: Vec::new(),
            partial_bin_count: 0,
            volume: 0.85,
            pan: 0.0,
            muted: false,
            solo: false,
        }
    }

    pub fn new_backing(
        id: usize,
        name: impl Into<String>,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) -> Self {
        let mut t = Self::new(id, name, 3);
        t.is_backing = true;
        t.volume = 0.72;
        t.set_stereo_audio(0, left, right);
        t
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn is_stereo(&self) -> bool {
        self.right_samples.is_some()
    }

    /// Exclusive right sample boundary inside `self.samples`.
    #[inline]
    pub fn effective_trim_end(&self) -> usize {
        self.trim_end
            .unwrap_or(self.samples.len())
            .min(self.samples.len())
    }

    /// Visible (cropped) clip length in 48 kHz frames.
    #[inline]
    pub fn visible_len(&self) -> usize {
        self.effective_trim_end().saturating_sub(self.trim_start)
    }

    /// True if either the start or end of this clip has been non-destructively trimmed.
    #[inline]
    pub fn is_trimmed(&self) -> bool {
        self.trim_start > 0 || self.effective_trim_end() < self.samples.len()
    }

    /// Timeline frame where this clip's visible audio finishes.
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

    /// Enforce valid non-destructive trim bounds after loading or editing.
    pub fn clamp_trim_bounds(&mut self) {
        let total = self.samples.len();
        if total == 0 {
            self.trim_start = 0;
            self.trim_end = None;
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
    }

    /// Reset left and right crop offsets so the entire recorded clip is visible again.
    pub fn reset_trim(&mut self) {
        self.start_frame = self.start_frame.saturating_sub(self.trim_start);
        self.trim_start = 0;
        self.trim_end = None;
    }

    /// Slice of precomputed waveform peak bins visible under the current crop offsets.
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

    pub fn clear(&mut self) {
        self.start_frame = 0;
        self.trim_start = 0;
        self.trim_end = None;
        self.samples.clear();
        self.right_samples = None;
        self.peaks.clear();
        self.partial_bin_count = 0;
    }

    /// Replace this track's audio cleanly (mono or stereo) and recompute its waveform peaks.
    pub fn set_stereo_audio(
        &mut self,
        start_frame: usize,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) {
        self.clear();
        self.start_frame = start_frame;

        if let Some(r_buf) = right {
            let len = left.len().min(r_buf.len());
            self.samples = left[..len].to_vec();
            self.right_samples = Some(r_buf[..len].to_vec());
            for chunk_idx in (0..len).step_by(SAMPLES_PER_PEAK_BIN) {
                let end = (chunk_idx + SAMPLES_PER_PEAK_BIN).min(len);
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
            self.partial_bin_count = len % SAMPLES_PER_PEAK_BIN;
        } else {
            self.append_samples(&left);
        }
    }

    /// Append newly recorded 48 kHz mono samples and incrementally update peak bins in O(n).
    pub fn append_samples(&mut self, incoming: &[f32]) {
        if incoming.is_empty() {
            return;
        }
        self.samples.extend_from_slice(incoming);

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

    /// Build a lock-free `MixTrack` snapshot for the WASAPI output mixer.
    pub fn to_mix_track(&self) -> MixTrack {
        MixTrack {
            id: self.id,
            start_frame: self.start_frame,
            trim_start: self.trim_start,
            trim_end: self.effective_trim_end(),
            samples_l: Arc::new(self.samples.clone()),
            samples_r: self.right_samples.as_ref().map(|r| Arc::new(r.clone())),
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
    RestoreTrackAudio {
        track_id: usize,
        prev_start_frame: usize,
        prev_trim_start: usize,
        prev_trim_end: Option<usize>,
        prev_samples: Vec<f32>,
        prev_right_samples: Option<Vec<f32>>,
        description: String,
    },
    RestoreTrackPlacement {
        track_id: usize,
        prev_start_frame: usize,
        prev_trim_start: usize,
        prev_trim_end: Option<usize>,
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
}

impl UndoAction {
    pub fn description(&self) -> &str {
        match self {
            Self::RestoreTrackAudio { description, .. } => description,
            Self::RestoreTrackPlacement { description, .. } => description,
            Self::RestoreDeletedTrack { description, .. } => description,
            Self::RemoveAddedTrack { description, .. } => description,
            Self::MoveTrack { description, .. } => description,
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
    /// When true, dragging/trimming clips snaps to musical beat lines (hold Shift to temporarily toggle).
    pub snap_to_beat: bool,
    /// WASAPI overdub sync compensation in milliseconds (nudges new takes earlier).
    pub sync_offset_ms: u32,
    pub tracks: Vec<Track>,
    pub active_track: usize,
    /// Path to the currently open/saved `.sb` song file, if any.
    pub current_file: Option<PathBuf>,
    /// True whenever the song has unsaved changes.
    pub dirty: bool,
    next_id: usize,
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
            snap_to_beat: false,
            sync_offset_ms: 35,
            tracks: vec![t1, t2],
            active_track: 0,
            current_file: None,
            dirty: false,
            next_id: 3,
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
        mut tracks: Vec<Track>,
        active_track: usize,
        file_path: PathBuf,
    ) -> Self {
        if tracks.is_empty() {
            tracks.push(Track::new(1, "Guitar 1", 0));
        }
        for t in &mut tracks {
            t.clamp_trim_bounds();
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
            snap_to_beat: false,
            sync_offset_ms: sync_offset_ms.min(150),
            tracks,
            active_track: active,
            current_file: Some(file_path),
            dirty: false,
            next_id: max_id + 1,
            color_cursor,
            undo_stack: Vec::new(),
        }
    }

    pub fn active_track(&self) -> &Track {
        &self.tracks[self.active_track]
    }

    pub fn active_track_mut(&mut self) -> &mut Track {
        &mut self.tracks[self.active_track]
    }

    pub fn add_guitar_track(&mut self) -> usize {
        let color_index = self.color_cursor % TRACK_PALETTE.len();
        self.color_cursor += 1;
        let id = self.next_id;
        self.next_id += 1;
        let guitar_count = self.tracks.iter().filter(|t| !t.is_backing).count();
        let name = format!("Guitar {}", guitar_count + 1);
        self.tracks.push(Track::new(id, name, color_index));
        let idx = self.tracks.len() - 1;
        self.active_track = idx;
        self.dirty = true;
        idx
    }

    /// Add an imported MP3/WAV backing track lane without stealing the active guitar recording target.
    pub fn add_backing_track(
        &mut self,
        name: String,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.tracks.push(Track::new_backing(id, name, left, right));
        self.dirty = true;
        self.tracks.len() - 1
    }

    /// Add a bounced drum beat track onto the timeline (purple lane, protected from guitar overwrite).
    pub fn add_drum_audio_track(&mut self, name: String, left: Vec<f32>, right: Vec<f32>) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let mut t = Track::new(id, name, 4); // Purple
        t.is_backing = true;
        t.volume = 0.90;
        t.set_stereo_audio(0, left, Some(right));
        self.tracks.push(t);
        self.dirty = true;
        self.tracks.len() - 1
    }

    /// Duplicate a track (placing the copy right after the original clip so building an 8-bar
    /// song from a 4-bar riff takes one click!). Fully undoable.
    pub fn duplicate_track(&mut self, index: usize) -> Option<String> {
        let orig = self.tracks.get(index)?.clone();
        let id = self.next_id;
        self.next_id += 1;
        let color_index = self.color_cursor % TRACK_PALETTE.len();
        self.color_cursor += 1;

        let orig_name = orig.name.clone();
        let mut copy = orig;
        copy.id = id;
        copy.name = format!("{orig_name} (Copy)");
        if !copy.is_backing {
            copy.color_index = color_index;
            copy.color = palette_color(color_index);
        }
        // Place the duplicate right after the original clip so they chain cleanly!
        if !copy.is_empty() {
            copy.start_frame = copy.end_frame();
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
            "Duplicated \"{orig_name}\" right after it — drag to move anywhere!"
        ))
    }

    /// Repeat the visible (cropped) clip on the **same track** immediately after it (Undoable).
    /// Applies a tiny 1.5 ms splice fade so repeated riffs never click at the seam.
    pub fn repeat_track_clip(&mut self, index: usize) -> Option<String> {
        let track = self.tracks.get(index)?;
        if track.is_empty() {
            return None;
        }
        let name = track.name.clone();
        let orig_start = track.start_frame;
        let ts = track.trim_start.min(track.samples.len());
        let te = track.effective_trim_end().min(track.samples.len());
        if te <= ts {
            return None;
        }

        let slice_l = track.samples[ts..te].to_vec();
        let slice_r = track
            .right_samples
            .as_ref()
            .map(|r| r[ts.min(r.len())..te.min(r.len())].to_vec());

        // Helper to stitch two copies with a 1.5 ms (72-sample) anti-click boundary fade
        let stitch = |src: &[f32]| -> Vec<f32> {
            let len = src.len();
            let fade = 72usize.min(len / 4);
            let mut out = Vec::with_capacity(len * 2);
            out.extend_from_slice(src);
            out.extend_from_slice(src);
            for i in 0..fade {
                let g = i as f32 / fade as f32;
                // Gentle fade-out at end of first copy, fade-in at start of second copy
                out[len - 1 - i] *= g;
                out[len + i] *= g;
            }
            out
        };

        let doubled_l = stitch(&slice_l);
        let doubled_r = slice_r.as_deref().map(stitch);

        self.push_audio_undo(index, "repeat");
        self.tracks[index].set_stereo_audio(orig_start, doubled_l, doubled_r);
        self.dirty = true;

        let new_secs = self.tracks[index].duration_seconds();
        Some(format!(
            "Repeated \"{name}\" on the same track (now {new_secs:.1}s)"
        ))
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

    /// Remove a track at `index` (saving it to Undo). Always keeps at least 1 track lane.
    pub fn delete_track(&mut self, index: usize) -> Option<String> {
        if index >= self.tracks.len() {
            return None;
        }
        self.dirty = true;
        if self.tracks.len() <= 1 {
            self.push_audio_undo(index, "clear");
            let name = self.tracks[index].name.clone();
            self.tracks[index].clear();
            return Some(format!("Cleared \"{name}\""));
        }

        let removed = self.tracks.remove(index);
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
    /// Keeps `active_track` following whichever track was previously armed.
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

    /// Snapshot a track's full audio onto the undo stack before overwriting or clearing it.
    pub fn push_audio_undo(&mut self, track_index: usize, verb: &str) {
        let Some(t) = self.tracks.get(track_index) else {
            return;
        };
        let desc = format!("{verb} on \"{}\"", t.name);
        self.push_undo(UndoAction::RestoreTrackAudio {
            track_id: t.id,
            prev_start_frame: t.start_frame,
            prev_trim_start: t.trim_start,
            prev_trim_end: t.trim_end,
            prev_samples: t.samples.clone(),
            prev_right_samples: t.right_samples.clone(),
            description: desc,
        });
    }

    /// Snapshot a track's lightweight placement/crop offsets onto the undo stack.
    pub fn push_placement_undo(
        &mut self,
        track_id: usize,
        prev_start_frame: usize,
        prev_trim_start: usize,
        prev_trim_end: Option<usize>,
        description: String,
    ) {
        self.push_undo(UndoAction::RestoreTrackPlacement {
            track_id,
            prev_start_frame,
            prev_trim_start,
            prev_trim_end,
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
            UndoAction::RestoreTrackAudio {
                track_id,
                prev_start_frame,
                prev_trim_start,
                prev_trim_end,
                prev_samples,
                prev_right_samples,
                description,
            } => {
                if let Some((idx, t)) = self
                    .tracks
                    .iter_mut()
                    .enumerate()
                    .find(|(_, t)| t.id == track_id)
                {
                    t.set_stereo_audio(prev_start_frame, prev_samples, prev_right_samples);
                    t.trim_start = prev_trim_start;
                    t.trim_end = prev_trim_end;
                    t.clamp_trim_bounds();
                    if !t.is_backing {
                        self.active_track = idx;
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::RestoreTrackPlacement {
                track_id,
                prev_start_frame,
                prev_trim_start,
                prev_trim_end,
                description,
            } => {
                if let Some(t) = self.tracks.iter_mut().find(|t| t.id == track_id) {
                    t.start_frame = prev_start_frame;
                    t.trim_start = prev_trim_start;
                    t.trim_end = prev_trim_end;
                    t.clamp_trim_bounds();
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
                if let Some(pos) = self.tracks.iter().position(|t| t.id == track_id) {
                    if self.tracks.len() > 1 {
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
        }
    }

    /// Whether track `index` is currently audible taking Solo and Mute across all tracks into account.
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

    /// True if any track other than `exclude_track_id` currently has audible audio to play along with.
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

    /// Suggested default filename stem (sanitized for Windows filenames).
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
    fn track_append_and_peak_binning() {
        let mut t = Track::new(1, "Guitar 1", 0);
        assert!(t.is_empty());

        let mut chunk = vec![0.1f32; SAMPLES_PER_PEAK_BIN];
        chunk[10] = -0.8;
        chunk[20] = 0.9;
        t.append_samples(&chunk);

        assert_eq!(t.samples.len(), SAMPLES_PER_PEAK_BIN);
        assert_eq!(t.peaks.len(), 1);
        assert!((t.peaks[0].0 - (-0.8)).abs() < 1e-6);
        assert!((t.peaks[0].1 - 0.9).abs() < 1e-6);

        t.append_samples(&vec![0.25f32; 100]);
        assert_eq!(t.peaks.len(), 2);
        assert!((t.peaks[1].1 - 0.25).abs() < 1e-6);

        t.clear();
        assert!(t.is_empty());
        assert!(t.peaks.is_empty());
    }

    #[test]
    fn track_trim_bounds_and_placement_undo() {
        let mut p = Project::new();
        p.tracks[0].set_stereo_audio(0, vec![0.5; 48_000], None); // 1.0s
        let id = p.tracks[0].id;

        // Crop left by 0.25s and slide to 0.5s, crop right to 0.75s
        p.push_placement_undo(id, 0, 0, None, "crop \"Guitar 1\"".into());
        p.tracks[0].start_frame = 24_000;
        p.tracks[0].trim_start = 12_000;
        p.tracks[0].trim_end = Some(36_000);
        p.tracks[0].clamp_trim_bounds();

        assert!(p.tracks[0].is_trimmed());
        assert_eq!(p.tracks[0].visible_len(), 24_000);
        assert_eq!(p.tracks[0].end_frame(), 48_000);
        assert!(p.tracks[0].visible_peaks().len() < p.tracks[0].peaks.len());

        // Undo restores exact original placement & full audio
        assert!(p.undo().is_some());
        assert!(!p.tracks[0].is_trimmed());
        assert_eq!(p.tracks[0].start_frame, 0);
        assert_eq!(p.tracks[0].visible_len(), 48_000);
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

        p.push_audio_undo(0, "recording");
        p.tracks[0].set_stereo_audio(100, vec![0.5; 200], None);
        assert!(p.undo().is_some());
        assert!(p.tracks[0].is_empty());
    }

    #[test]
    fn project_move_track_updates_active_track_and_undoes() {
        let mut p = Project::new();
        p.add_guitar_track(); // Guitar 3 (index 2)
        p.active_track = 0; // Guitar 1 armed
        let id1 = p.tracks[0].id;
        let id2 = p.tracks[1].id;
        let id3 = p.tracks[2].id;

        // Drag Guitar 1 (0) to bottom (2)
        assert!(p.move_track(0, 2).is_some());
        assert_eq!(p.tracks[0].id, id2);
        assert_eq!(p.tracks[1].id, id3);
        assert_eq!(p.tracks[2].id, id1);
        assert_eq!(p.active_track, 2); // armed Rec track followed Guitar 1!

        // Undo puts Guitar 1 back at 0 and restores active_track = 0
        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].id, id1);
        assert_eq!(p.active_track, 0);
    }

    #[test]
    fn project_repeat_track_clip_doubles_visible_audio_and_undoes() {
        let mut p = Project::new();
        p.tracks[0].set_stereo_audio(1000, vec![0.5; 48_000], None); // 1.0s
        // Crop to middle 0.5s (24,000 samples) before repeating
        p.tracks[0].trim_start = 12_000;
        p.tracks[0].trim_end = Some(36_000);

        assert!(p.repeat_track_clip(0).is_some());
        assert_eq!(p.tracks.len(), 2); // still on the same track!
        assert_eq!(p.tracks[0].start_frame, 1000);
        assert_eq!(p.tracks[0].visible_len(), 48_000); // 24,000 * 2

        // Undo restores original 48,000-sample clip with its exact crop bounds
        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].samples.len(), 48_000);
        assert_eq!(p.tracks[0].trim_start, 12_000);
        assert_eq!(p.tracks[0].trim_end, Some(36_000));
    }
}
