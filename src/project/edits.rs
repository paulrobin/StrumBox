use serde::{Deserialize, Serialize};

use super::clip::{Clip, MIN_CLIP_FRAMES};
use super::track::{palette_color, resolve_non_overlapping_start, TRACK_PALETTE};
use super::undo::UndoAction;
use super::Project;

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

impl Project {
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
    pub fn split_track_at_frame(
        &mut self,
        track_idx: usize,
        playhead_frame: usize,
    ) -> Option<String> {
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
            return Some(format!(
                "\"{name}\" looks completely silent — nothing to boost!"
            ));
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

    /// Move a single clip from `src_track_id` onto `dst_track_id` (Undoable).
    pub fn move_clip_to_track(
        &mut self,
        src_track_id: usize,
        clip_id: usize,
        dst_track_id: usize,
    ) -> Option<String> {
        if src_track_id == dst_track_id {
            return None;
        }
        let src_idx = self.tracks.iter().position(|t| t.id == src_track_id)?;
        let src_prev = self.tracks[src_idx].clips.clone();
        let start_frame = self.tracks[src_idx].clip_by_id(clip_id)?.start_frame;
        self.finish_move_clip_to_track(src_track_id, clip_id, src_prev, dst_track_id, start_frame)
    }

    /// Commit moving `clip_id` from `src_track_id` to `dst_track_id` at `new_start_frame`,
    /// recording `src_orig_clips` on the undo stack so one `Ctrl+Z` restores both tracks atomically.
    pub fn finish_move_clip_to_track(
        &mut self,
        src_track_id: usize,
        clip_id: usize,
        src_orig_clips: Vec<Clip>,
        dst_track_id: usize,
        new_start_frame: usize,
    ) -> Option<String> {
        if src_track_id == dst_track_id {
            return None;
        }
        let src_idx = self.tracks.iter().position(|t| t.id == src_track_id)?;
        let dst_idx = self.tracks.iter().position(|t| t.id == dst_track_id)?;
        let clip_pos = self.tracks[src_idx]
            .clips
            .iter()
            .position(|c| c.id == clip_id)?;

        let dst_prev_clips = self.tracks[dst_idx].clips.clone();
        let dst_name = self.tracks[dst_idx].name.clone();
        let dst_ranges: Vec<(usize, usize)> = self.tracks[dst_idx]
            .clips
            .iter()
            .filter(|c| !c.is_empty())
            .map(|c| (c.start_frame, c.end_frame()))
            .collect();

        let mut moved = self.tracks[src_idx].clips.remove(clip_pos);
        let clip_len = moved.visible_len();
        moved.start_frame = resolve_non_overlapping_start(new_start_frame, clip_len, &dst_ranges);
        moved.clamp_bounds();

        self.tracks[dst_idx].clips.push(moved);
        self.tracks[dst_idx].clips.sort_by_key(|c| c.start_frame);
        self.selected_clip = Some((dst_track_id, clip_id));
        self.dirty = true;

        self.push_undo(UndoAction::MoveClipBetweenTracks {
            src_track_id,
            src_prev_clips: src_orig_clips,
            dst_track_id,
            dst_prev_clips,
            description: format!("move clip to \"{dst_name}\""),
        });

        Some(format!("Moved clip to \"{dst_name}\" (Ctrl+Z to undo)"))
    }
}
