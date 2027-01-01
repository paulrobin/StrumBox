mod clip;
mod edits;
mod track;
mod undo;

use std::path::PathBuf;

use crate::audio::drums::DrumPattern;
use crate::audio::master::MasterBusConfig;
use crate::audio::metronome::Metronome;
use crate::audio::mixer::MixTrack;

pub use clip::{Clip, MIN_CLIP_FRAMES};
#[cfg(test)]
use clip::SAMPLES_PER_PEAK_BIN;
pub use edits::{SectionMarker, SECTION_PRESETS};
pub use track::{palette_color, resolve_non_overlapping_start, Track, TRACK_PALETTE};
pub use undo::UndoAction;

/// Top-level StrumBox multi-track song state.
pub struct Project {
    pub name: String,
    pub bpm: u16,
    pub click_enabled: bool,
    pub count_in_enabled: bool,
    /// Built-in 6-piece drum machine pattern synced live to `bpm`.
    pub drums: DrumPattern,
    /// Master output bus settings (Master Volume, 1-Click Polish/Glue, Mono check).
    pub master: MasterBusConfig,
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
    pub(super) next_id: usize,
    next_clip_id: usize,
    pub(super) next_section_id: usize,
    pub(super) color_cursor: usize,
    pub(super) undo_stack: Vec<UndoAction>,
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
            master: MasterBusConfig::default(),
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
        master: MasterBusConfig,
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
            master,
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

    /// Append a fresh empty clip onto `track_idx` at `start_frame` without deleting existing clips.
    /// Returns the new clip's ID.
    pub fn prepare_track_for_recording(&mut self, track_idx: usize, start_frame: usize) -> usize {
        let clip_id = self.alloc_clip_id();
        if let Some(t) = self.tracks.get_mut(track_idx) {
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

    #[test]
    fn reset_all_trims_merges_split_pieces_into_one_full_clip() {
        let mut p = Project::new();
        let cid = p.alloc_clip_id();
        let mut orig = Clip::from_stereo_audio(cid, 1_000, vec![0.4; 48_000], None);
        orig.fade_in_frames = 2_000;
        orig.fade_out_frames = 3_000;
        p.tracks[0].clips.push(orig);

        // Split into 3 sections
        assert!(p.split_track_at_frame(0, 17_000).is_some());
        assert!(p.split_track_at_frame(0, 33_000).is_some());
        assert_eq!(p.tracks[0].clips.len(), 3);
        assert!(p.tracks[0].is_trimmed());

        // Clicking Full should rejoin back into 1 single uncropped clip with original fades
        p.push_track_clips_undo(0, "restore full clip");
        p.tracks[0].reset_all_trims();
        assert_eq!(p.tracks[0].clips.len(), 1);
        assert!(!p.tracks[0].is_trimmed());
        assert_eq!(p.tracks[0].clips[0].start_frame, 1_000);
        assert_eq!(p.tracks[0].clips[0].visible_len(), 48_000);
        assert_eq!(p.tracks[0].clips[0].fade_in_frames, 2_000);
        assert_eq!(p.tracks[0].clips[0].fade_out_frames, 3_000);

        // Undo cleanly brings back all 3 split pieces
        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].clips.len(), 3);
    }

    #[test]
    fn move_clip_to_another_track_and_undo_atomically() {
        let mut p = Project::new();
        let c1 = p.alloc_clip_id();
        let c2 = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(c1, 0, vec![0.4; 24_000], None));
        p.tracks[1]
            .clips
            .push(Clip::from_stereo_audio(c2, 24_000, vec![0.6; 24_000], None));

        let t0_id = p.tracks[0].id;
        let t1_id = p.tracks[1].id;
        assert!(p.move_clip_to_track(t1_id, c2, t0_id).is_some());
        assert_eq!(p.tracks[0].clips.len(), 2);
        assert!(p.tracks[1].clips.is_empty());
        assert_eq!(p.selected_clip, Some((t0_id, c2)));

        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].clips.len(), 1);
        assert_eq!(p.tracks[1].clips.len(), 1);
        assert_eq!(p.tracks[1].clips[0].id, c2);
    }

    #[test]
    fn recording_on_track_with_existing_clip_adds_new_clip_without_deleting_old() {
        let mut p = Project::new();
        let c1 = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(c1, 0, vec![0.4; 24_000], None));

        p.push_track_clips_undo(0, "recording");
        let c2 = p.prepare_track_for_recording(0, 24_000);
        p.append_recording_samples(&vec![0.7; 12_000]);

        assert_eq!(p.tracks[0].clips.len(), 2);
        assert_eq!(p.tracks[0].clips[0].id, c1);
        assert_eq!(p.tracks[0].clips[1].id, c2);
        assert_eq!(p.tracks[0].clips[1].start_frame, 24_000);
        assert_eq!(p.tracks[0].clips[1].visible_len(), 12_000);

        // Undo removes only the newly recorded clip and keeps Clip 1 intact
        assert!(p.undo().is_some());
        assert_eq!(p.tracks[0].clips.len(), 1);
        assert_eq!(p.tracks[0].clips[0].id, c1);
    }

    #[test]
    fn resolve_non_overlapping_prevents_clip_overlays() {
        // Clip 1 at [0..48_000]: dragging a 24_000-frame clip to 30_000 stops flush at 48_000
        assert_eq!(
            resolve_non_overlapping_start(30_000, 24_000, &[(0, 48_000)]),
            48_000
        );
        // Already past Clip 1 -> stays exact
        assert_eq!(
            resolve_non_overlapping_start(60_000, 24_000, &[(0, 48_000)]),
            60_000
        );
        // Clip 1 at [20_000..60_000]: 10_000-frame clip dragged near left side snaps flush to 10_000
        assert_eq!(
            resolve_non_overlapping_start(22_000, 10_000, &[(20_000, 60_000)]),
            10_000
        );
        // Moving a clip onto a track with an overlapping clip at 0..24_000 places it at 24_000
        let mut p = Project::new();
        let c1 = p.alloc_clip_id();
        let c2 = p.alloc_clip_id();
        p.tracks[0]
            .clips
            .push(Clip::from_stereo_audio(c1, 0, vec![0.4; 24_000], None));
        p.tracks[1]
            .clips
            .push(Clip::from_stereo_audio(c2, 0, vec![0.6; 24_000], None));
        let t0 = p.tracks[0].id;
        let t1 = p.tracks[1].id;
        assert!(p.move_clip_to_track(t1, c2, t0).is_some());
        assert_eq!(p.tracks[0].clips.len(), 2);
        assert_eq!(p.tracks[0].clips[0].end_frame(), 24_000);
        assert_eq!(p.tracks[0].clips[1].start_frame, 24_000);
    }
}
