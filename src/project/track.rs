use std::sync::Arc;

use eframe::egui::Color32;

use crate::audio::fx::TrackFxConfig;
use crate::audio::mixer::MixTrack;
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;

use super::clip::Clip;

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
    /// Per-track guitar pedalboard configuration (saved in `.sb`, non-destructive).
    pub fx: TrackFxConfig,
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
            fx: TrackFxConfig::default(),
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

    /// Uncrop all clips on this track and merge duplicate split pieces from the same take
    /// back into one single full-length clip (preserving outer fade-in / fade-out).
    pub fn reset_all_trims(&mut self) {
        self.clips.sort_by_key(|c| (c.trim_start, c.start_frame));
        let mut merged: Vec<Clip> = Vec::with_capacity(self.clips.len());
        for mut clip in self.clips.drain(..) {
            clip.reset_trim();
            if let Some(existing) = merged.iter_mut().find(|m| same_take(m, &clip)) {
                existing.start_frame = existing.start_frame.min(clip.start_frame);
                existing.fade_out_frames = clip.fade_out_frames;
                existing.clamp_bounds();
            } else {
                merged.push(clip);
            }
        }
        self.clips = merged;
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
            fx_config: self.fx,
            fx: None,
            last_block_peak: 0.0,
        }
    }
}

fn same_take(a: &Clip, b: &Clip) -> bool {
    if Arc::ptr_eq(&a.samples, &b.samples) {
        return true;
    }
    if a.samples.len() != b.samples.len()
        || a.right_samples.is_some() != b.right_samples.is_some()
    {
        return false;
    }
    let n = a.samples.len();
    if n == 0 {
        return true;
    }
    if a.samples[0] != b.samples[0]
        || a.samples[n / 2] != b.samples[n / 2]
        || a.samples[n - 1] != b.samples[n - 1]
    {
        return false;
    }
    if a.samples.as_ref() != b.samples.as_ref() {
        return false;
    }
    match (&a.right_samples, &b.right_samples) {
        (Some(ra), Some(rb)) => Arc::ptr_eq(ra, rb) || ra.as_ref() == rb.as_ref(),
        (None, None) => true,
        _ => false,
    }
}

/// Resolve the nearest non-overlapping `start_frame` for a clip of length `clip_len`
/// given existing clip intervals `(start, end)` on the same track.
pub fn resolve_non_overlapping_start(
    desired: usize,
    clip_len: usize,
    others: &[(usize, usize)],
) -> usize {
    if clip_len == 0 || others.is_empty() {
        return desired;
    }
    let mut sorted: Vec<(usize, usize)> = others.iter().copied().filter(|(s, e)| e > s).collect();
    if sorted.is_empty() {
        return desired;
    }
    sorted.sort_by_key(|&(s, _)| s);

    let mut best_start = sorted.last().map(|&(_, e)| e).unwrap_or(0);
    let mut best_dist = usize::MAX;
    let mut cursor = 0usize;

    for &(os, oe) in &sorted {
        if os > cursor && os - cursor >= clip_len {
            let max_s = os - clip_len;
            let cand = desired.clamp(cursor, max_s);
            let dist = cand.abs_diff(desired);
            if dist < best_dist {
                best_dist = dist;
                best_start = cand;
            }
        }
        cursor = cursor.max(oe);
    }

    let tail_cand = desired.max(cursor);
    if tail_cand.abs_diff(desired) < best_dist {
        best_start = tail_cand;
    }

    best_start
}
