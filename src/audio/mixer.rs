use std::sync::Arc;

/// Short edge fade (~3 ms at 48 kHz) applied at clip start/end so cropping mid-note never clicks.
const EDGE_FADE_FRAMES: f64 = 144.0;

/// A lock-free playback snapshot of one track owned by the audio mixer.
/// Guitar tracks are mono (`samples_r: None`) and play centered to L+R;
/// imported stereo backing tracks carry both `samples_l` and `samples_r`.
#[derive(Clone)]
pub struct MixTrack {
    pub id: usize,
    /// Timeline start position (48 kHz frames) of the visible (trimmed) clip's left edge.
    pub start_frame: usize,
    /// Start index into `samples_l` / `samples_r` (non-destructive left crop).
    pub trim_start: usize,
    /// Exclusive end index into `samples_l` / `samples_r` (non-destructive right crop).
    pub trim_end: usize,
    pub samples_l: Arc<Vec<f32>>,
    pub samples_r: Option<Arc<Vec<f32>>>,
    pub volume: f32,
    /// Stereo pan (`-1.0` = Full Left, `0.0` = Center, `+1.0` = Full Right).
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
    /// Temporarily excluded from playback (e.g., the track currently being overwritten).
    pub excluded_for_record: bool,
}

impl MixTrack {
    #[inline]
    pub fn visible_len(&self) -> usize {
        let clamped_end = self.trim_end.min(self.samples_l.len());
        clamped_end.saturating_sub(self.trim_start)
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

    #[inline]
    fn interp(buf: &[f32], src_pos: f64, limit: usize) -> f32 {
        let idx = src_pos as usize;
        if idx >= limit || idx >= buf.len() {
            return 0.0;
        }
        let s0 = buf[idx];
        let s1 = if idx + 1 < limit && idx + 1 < buf.len() {
            buf[idx + 1]
        } else {
            0.0
        };
        let frac = (src_pos - idx as f64) as f32;
        s0 + (s1 - s0) * frac
    }

    /// Sample this track at fractional 48 kHz timeline position `pos`, returning `(left, right)`.
    #[inline]
    pub fn sample_stereo_at(&self, pos: f64) -> (f32, f32) {
        let vis_len = self.visible_len();
        if vis_len == 0 || pos < self.start_frame as f64 {
            return (0.0, 0.0);
        }
        let rel = pos - self.start_frame as f64;
        if rel >= vis_len as f64 {
            return (0.0, 0.0);
        }

        let limit = self.trim_end.min(self.samples_l.len());
        let src_pos = self.trim_start as f64 + rel;

        let mut l = Self::interp(&self.samples_l, src_pos, limit);
        let mut r = match &self.samples_r {
            Some(buf_r) => Self::interp(buf_r, src_pos, limit.min(buf_r.len())),
            None => l,
        };

        // Smooth 3 ms micro-fade at trimmed edges so crops never produce pops/clicks.
        let fade_len = EDGE_FADE_FRAMES.min(vis_len as f64 * 0.5);
        if fade_len > 1.0 {
            let mut env = 1.0f32;
            if self.trim_start > 0 && rel < fade_len {
                env = env.min((rel / fade_len) as f32);
            }
            let dist_to_end = vis_len as f64 - rel;
            if limit < self.samples_l.len() && dist_to_end < fade_len {
                env = env.min((dist_to_end / fade_len) as f32);
            }
            l *= env;
            r *= env;
        }

        (l, r)
    }
}

/// Stereo balance/pan gains (`-1.0` = Left, `0.0` = Center `(1.0, 1.0)`, `+1.0` = Right).
#[inline]
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    if p < 0.0 {
        (1.0, 1.0 + p)
    } else {
        (1.0 - p, 1.0)
    }
}

/// Transparent soft limiter: linear below 0.85, gently saturates toward +/-1.0 above 0.85
/// so summing multiple guitar tracks + backing track + click never harshly clips on PC speakers.
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    const THRESHOLD: f32 = 0.85;
    let ax = x.abs();
    if ax <= THRESHOLD {
        x
    } else {
        let excess = (ax - THRESHOLD) / (1.0 - THRESHOLD);
        let limited = THRESHOLD + (1.0 - THRESHOLD) * excess.tanh();
        x.signum() * limited
    }
}

/// Real-time stereo multi-track mixer held exclusively on the WASAPI output callback thread.
pub struct MultiTrackMixer {
    tracks: Vec<MixTrack>,
    any_solo: bool,
    song_end_frames: usize,
}

impl MultiTrackMixer {
    pub fn new() -> Self {
        Self {
            tracks: Vec::new(),
            any_solo: false,
            song_end_frames: 0,
        }
    }

    pub fn set_tracks(&mut self, tracks: Vec<MixTrack>) {
        self.tracks = tracks;
        self.recompute_meta();
    }

    pub fn update_track_params(
        &mut self,
        id: usize,
        volume: f32,
        pan: f32,
        muted: bool,
        solo: bool,
    ) {
        if let Some(t) = self.tracks.iter_mut().find(|t| t.id == id) {
            t.volume = volume.clamp(0.0, 1.5);
            t.pan = pan.clamp(-1.0, 1.0);
            t.muted = muted;
            t.solo = solo;
        }
        self.recompute_meta();
    }

    pub fn set_recording_exclude(&mut self, excluded_id: Option<usize>) {
        for t in &mut self.tracks {
            t.excluded_for_record = excluded_id == Some(t.id);
        }
        self.recompute_meta();
    }

    pub fn song_end_frames(&self) -> usize {
        self.song_end_frames
    }

    fn recompute_meta(&mut self) {
        self.any_solo = self
            .tracks
            .iter()
            .any(|t| !t.excluded_for_record && t.solo);
        self.song_end_frames = self
            .tracks
            .iter()
            .map(MixTrack::end_frame)
            .max()
            .unwrap_or(0);
    }

    /// Mix all audible tracks at fractional 48 kHz position `pos` into raw (unclipped) stereo `(L, R)`.
    #[inline]
    pub fn mix_raw_stereo_at(&self, pos: f64) -> (f32, f32) {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;
        for t in &self.tracks {
            if t.excluded_for_record {
                continue;
            }
            let audible = if self.any_solo { t.solo } else { !t.muted };
            if !audible {
                continue;
            }
            let (l, r) = t.sample_stereo_at(pos);
            let (gl, gr) = pan_gains(t.pan);
            sum_l += l * t.volume * gl;
            sum_r += r * t.volume * gr;
        }
        (sum_l, sum_r)
    }

    /// Mix all audible tracks with soft clipping applied to both channels.
    #[inline]
    #[allow(dead_code)]
    pub fn mix_at_stereo(&self, pos: f64) -> (f32, f32) {
        let (l, r) = self.mix_raw_stereo_at(pos);
        (soft_clip(l), soft_clip(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_mono(
        id: usize,
        start: usize,
        data: Vec<f32>,
        vol: f32,
        muted: bool,
        solo: bool,
    ) -> MixTrack {
        let len = data.len();
        MixTrack {
            id,
            start_frame: start,
            trim_start: 0,
            trim_end: len,
            samples_l: Arc::new(data),
            samples_r: None,
            volume: vol,
            pan: 0.0,
            muted,
            solo,
            excluded_for_record: false,
        }
    }

    #[test]
    fn mixer_sums_mono_and_stereo_respects_mute_solo_and_exclude() {
        let mut mixer = MultiTrackMixer::new();
        let stereo_backing = MixTrack {
            id: 2,
            start_frame: 2,
            trim_start: 0,
            trim_end: 2,
            samples_l: Arc::new(vec![0.3, 0.3]),
            samples_r: Some(Arc::new(vec![-0.2, -0.2])),
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            excluded_for_record: false,
        };
        mixer.set_tracks(vec![
            mk_mono(1, 0, vec![0.4, 0.4, 0.4, 0.4], 1.0, false, false),
            stereo_backing,
        ]);
        assert_eq!(mixer.song_end_frames(), 4);

        let (l0, r0) = mixer.mix_at_stereo(0.0);
        assert!((l0 - 0.4).abs() < 1e-6);
        assert!((r0 - 0.4).abs() < 1e-6);

        let (l2, r2) = mixer.mix_at_stereo(2.0);
        assert!((l2 - 0.7).abs() < 1e-6);
        assert!((r2 - 0.2).abs() < 1e-6);

        mixer.update_track_params(1, 1.0, 0.0, true, false);
        let (lm, rm) = mixer.mix_at_stereo(2.0);
        assert!((lm - 0.3).abs() < 1e-6);
        assert!((rm - (-0.2)).abs() < 1e-6);

        mixer.update_track_params(1, 1.0, 0.0, false, true);
        let (ls, rs) = mixer.mix_at_stereo(2.0);
        assert!((ls - 0.4).abs() < 1e-6);
        assert!((rs - 0.4).abs() < 1e-6);

        // Full left pan silences right channel on mono track 1
        mixer.update_track_params(1, 1.0, -1.0, false, true);
        let (pl, pr) = mixer.mix_at_stereo(2.0);
        assert!((pl - 0.4).abs() < 1e-6);
        assert!(pr.abs() < 1e-6);

        mixer.set_recording_exclude(Some(1));
        let (le, re) = mixer.mix_at_stereo(2.0);
        assert!((le - 0.3).abs() < 1e-6);
        assert!((re - (-0.2)).abs() < 1e-6);
    }

    #[test]
    fn mixer_respects_trim_start_trim_end_and_edge_fades() {
        // 1000-frame buffer: first 200 are 0.1, middle 600 are 0.6, last 200 are 0.9
        let mut data = vec![0.1f32; 200];
        data.extend(vec![0.6f32; 600]);
        data.extend(vec![0.9f32; 200]);

        // Crop to [200..800] (600 visible frames) and place at start_frame = 50
        let t = MixTrack {
            id: 1,
            start_frame: 50,
            trim_start: 200,
            trim_end: 800,
            samples_l: Arc::new(data),
            samples_r: None,
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            excluded_for_record: false,
        };
        assert_eq!(t.visible_len(), 600);
        assert_eq!(t.end_frame(), 650);

        // Before start_frame -> silent
        assert_eq!(t.sample_stereo_at(49.0), (0.0, 0.0));
        // Right at trimmed left edge -> starts faded at 0.0 (no click!)
        assert_eq!(t.sample_stereo_at(50.0), (0.0, 0.0));
        // Well inside trimmed region -> full 0.6
        let (mid_l, mid_r) = t.sample_stereo_at(350.0);
        assert!((mid_l - 0.6).abs() < 1e-5);
        assert!((mid_r - 0.6).abs() < 1e-5);
        // Past end_frame -> silent
        assert_eq!(t.sample_stereo_at(650.0), (0.0, 0.0));
    }

    #[test]
    fn soft_clip_is_transparent_below_threshold_and_bounded_above() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert_eq!(soft_clip(-0.8), -0.8);
        let loud = soft_clip(3.0);
        assert!(loud > 0.85 && loud <= 1.0);
        let loud_neg = soft_clip(-3.0);
        assert!(loud_neg < -0.85 && loud_neg >= -1.0);
    }
}
