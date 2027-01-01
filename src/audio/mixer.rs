use std::f32::consts::{FRAC_PI_4, PI};
use std::sync::Arc;

use super::fx::{TrackFxConfig, TrackFxProcessor};
use super::resampler::cubic_hermite;

/// Short edge fade (~3 ms at 48 kHz) applied at cropped clip edges so trims never click.
const EDGE_FADE_FRAMES: f64 = 144.0;

/// Default real-time parameter smoothing time constant (~8 ms) for click-free Volume/Pan/Mute/Solo.
const SMOOTH_TIME_SECS: f32 = 0.008;

/// One independent audio clip on a multi-clip track lane.
#[derive(Clone)]
pub struct MixClip {
    /// Timeline start position (48 kHz frames) of the visible (trimmed) clip's left edge.
    pub start_frame: usize,
    /// Start index into `samples_l` / `samples_r` (non-destructive left crop).
    pub trim_start: usize,
    /// Exclusive end index into `samples_l` / `samples_r` (non-destructive right crop).
    pub trim_end: usize,
    /// Smooth musical fade-in length in 48 kHz frames (`0` = no fade-in).
    pub fade_in_frames: usize,
    /// Smooth musical fade-out length in 48 kHz frames (`0` = no fade-out).
    pub fade_out_frames: usize,
    pub samples_l: Arc<Vec<f32>>,
    pub samples_r: Option<Arc<Vec<f32>>>,
}

impl MixClip {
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
    fn sample_clamped(buf: &[f32], idx: isize, min_idx: isize, limit: isize) -> f32 {
        if limit <= min_idx || buf.is_empty() {
            return 0.0;
        }
        let clamped = idx.clamp(min_idx, (limit - 1).min(buf.len() as isize - 1));
        buf[clamped as usize]
    }

    /// 4-point Catmull-Rom cubic Hermite interpolation with zero-overhead integer fast-path
    /// (bit-exact when output hardware runs at 48 kHz!).
    #[inline]
    fn interp(buf: &[f32], src_pos: f64, min_idx: usize, limit: usize) -> f32 {
        let idx = src_pos as usize;
        if idx >= limit || idx >= buf.len() {
            return 0.0;
        }
        let frac = (src_pos - idx as f64) as f32;
        if frac < 1e-6 {
            return buf[idx];
        }
        let i = idx as isize;
        let lo = min_idx as isize;
        let hi = limit.min(buf.len()) as isize;
        let y0 = Self::sample_clamped(buf, i - 1, lo, hi);
        let y1 = buf[idx];
        let y2 = Self::sample_clamped(buf, i + 1, lo, hi);
        let y3 = Self::sample_clamped(buf, i + 2, lo, hi);
        cubic_hermite(y0, y1, y2, y3, frac)
    }

    /// Raised-cosine musical fade envelope (`0.0 -> 1.0` smoothly with zero slope discontinuity).
    #[inline]
    fn fade_curve(t: f32) -> f32 {
        let c = t.clamp(0.0, 1.0);
        0.5 - 0.5 * (PI * c).cos()
    }

    /// Sample this clip at fractional 48 kHz timeline position `pos`, returning `(left, right)`.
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

        let mut l = Self::interp(&self.samples_l, src_pos, self.trim_start, limit);
        let mut r = match &self.samples_r {
            Some(buf_r) => Self::interp(buf_r, src_pos, self.trim_start, limit.min(buf_r.len())),
            None => l,
        };

        let mut env = 1.0f32;
        let dist_to_end = vis_len as f64 - rel;

        // 1. User-controlled musical Fade-In / Fade-Out curves
        let fi = (self.fade_in_frames as f64).min(vis_len as f64);
        if fi > 1.0 && rel < fi {
            env *= Self::fade_curve((rel / fi) as f32);
        }
        let fo = (self.fade_out_frames as f64).min(vis_len as f64);
        if fo > 1.0 && dist_to_end < fo {
            env *= Self::fade_curve((dist_to_end / fo) as f32);
        }

        // 2. Smooth 3 ms micro-fade at trimmed edges so crops/splits never produce pops/clicks.
        let micro_len = EDGE_FADE_FRAMES.min(vis_len as f64 * 0.5);
        if micro_len > 1.0 {
            if self.trim_start > 0 && fi < micro_len && rel < micro_len {
                env = env.min((rel / micro_len) as f32);
            }
            if limit < self.samples_l.len() && fo < micro_len && dist_to_end < micro_len {
                env = env.min((dist_to_end / micro_len) as f32);
            }
        }

        l *= env;
        r *= env;
        (l, r)
    }
}

/// A lock-free playback snapshot of one multi-clip track owned by the audio mixer.
pub struct MixTrack {
    pub id: usize,
    pub clips: Vec<MixClip>,
    pub volume: f32,
    /// Stereo pan (`-1.0` = Full Left, `0.0` = Center, `+1.0` = Full Right).
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
    /// Temporarily excluded from playback (e.g., the track currently being overwritten).
    pub excluded_for_record: bool,
    /// Real-time smoothed channel gains (managed internally by `MultiTrackMixer`).
    pub cur_gain_l: f32,
    pub cur_gain_r: f32,
    /// Per-track guitar pedalboard config.
    pub fx_config: TrackFxConfig,
    /// Pre-allocated per-track FX processor (allocated on UI/export thread, never in WASAPI callback).
    pub fx: Option<Box<TrackFxProcessor>>,
    /// Peak output level captured during the current audio callback block (for Mixing Desk VU meters).
    pub last_block_peak: f32,
}

impl MixTrack {
    #[inline]
    pub fn is_stereo(&self) -> bool {
        self.clips.iter().any(|c| c.samples_r.is_some())
    }

    #[inline]
    pub fn end_frame(&self) -> usize {
        self.clips.iter().map(MixClip::end_frame).max().unwrap_or(0)
    }

    /// Sample and sum all clips active on this track at fractional 48 kHz position `pos`.
    #[inline]
    pub fn sample_stereo_at(&self, pos: f64) -> (f32, f32) {
        let mut l = 0.0f32;
        let mut r = 0.0f32;
        for clip in &self.clips {
            if pos >= clip.start_frame as f64 && pos < clip.end_frame() as f64 {
                let (cl, cr) = clip.sample_stereo_at(pos);
                l += cl;
                r += cr;
            }
        }
        (l, r)
    }

    /// Target `(gain_l, gain_r)` for this track given global solo state.
    #[inline]
    fn target_gains(&self, any_solo: bool) -> (f32, f32) {
        if self.excluded_for_record {
            return (0.0, 0.0);
        }
        let audible = if any_solo { self.solo } else { !self.muted };
        if !audible {
            return (0.0, 0.0);
        }
        let (pl, pr) = pan_gains(self.pan, self.is_stereo());
        (self.volume * pl, self.volume * pr)
    }
}

/// Pan gains for a track:
/// - **Mono tracks** (guitars): **-3 dB constant-power panning** (`cos`/`sin`) so perceived
///   loudness stays steady across Left / Center / Right and multi-track headroom improves by 3 dB.
/// - **Stereo tracks** (backing tracks / stereo drums): stereo balance preserving unity `(1, 1)` at Center.
#[inline]
pub fn pan_gains(pan: f32, is_stereo: bool) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    if is_stereo {
        if p < 0.0 {
            (1.0, 1.0 + p)
        } else {
            (1.0 - p, 1.0)
        }
    } else {
        // Angle sweeps [0, pi/2]: -1 -> (1, 0), 0 -> (0.7071, 0.7071), +1 -> (0, 1)
        let angle = (p + 1.0) * FRAC_PI_4;
        (angle.cos(), angle.sin())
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

/// Real-time stereo multi-track mixer held exclusively on the WASAPI output callback thread
/// (and reused offline for `.WAV` export).
pub struct MultiTrackMixer {
    tracks: Vec<MixTrack>,
    any_solo: bool,
    song_end_frames: usize,
    /// Per-sample 1-pole exponential smoothing coefficient (~8 ms time constant).
    smooth_coeff: f32,
}

impl MultiTrackMixer {
    pub fn new() -> Self {
        Self::with_sample_rate(48_000)
    }

    pub fn with_sample_rate(output_rate: u32) -> Self {
        let sr = output_rate.max(8_000) as f32;
        let coeff = (1.0 - (-1.0 / (SMOOTH_TIME_SECS * sr)).exp()).clamp(0.0005, 1.0);
        Self {
            tracks: Vec::new(),
            any_solo: false,
            song_end_frames: 0,
            smooth_coeff: coeff,
        }
    }

    /// Replace active tracks and return the previous `Vec<MixTrack>` so the audio thread
    /// can hand it back to the UI thread for deallocation (zero `free()` on the audio callback!).
    pub fn set_tracks(&mut self, mut tracks: Vec<MixTrack>) -> Vec<MixTrack> {
        let next_any_solo = tracks
            .iter()
            .any(|t| !t.excluded_for_record && t.solo);

        for t in &mut tracks {
            if let Some(prev) = self.tracks.iter_mut().find(|p| p.id == t.id) {
                t.cur_gain_l = prev.cur_gain_l;
                t.cur_gain_r = prev.cur_gain_r;
                if t.fx.is_none() {
                    if let Some(mut prev_fx) = prev.fx.take() {
                        prev_fx.set_config(t.fx_config);
                        t.fx = Some(prev_fx);
                    }
                }
            } else {
                let (gl, gr) = t.target_gains(next_any_solo);
                t.cur_gain_l = gl;
                t.cur_gain_r = gr;
            }
        }

        let old = std::mem::replace(&mut self.tracks, tracks);
        self.recompute_meta();
        old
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

    /// Live-update a track's pedalboard configuration without allocating on the audio thread.
    /// If `new_processor` is unused because a processor already exists, returns it for UI reclaim.
    pub fn update_track_fx(
        &mut self,
        id: usize,
        fx: TrackFxConfig,
        new_processor: Option<Box<TrackFxProcessor>>,
    ) -> Option<Box<TrackFxProcessor>> {
        if let Some(t) = self.tracks.iter_mut().find(|t| t.id == id) {
            t.fx_config = fx;
            if let Some(existing) = t.fx.as_mut() {
                existing.set_config(fx);
                return new_processor;
            } else if let Some(mut proc) = new_processor {
                proc.set_config(fx);
                t.fx = Some(proc);
                return None;
            }
        }
        new_processor
    }

    /// Clear all delay/reverb/filter tails (called on Seek, Stop, and Overdub start).
    pub fn reset_all_fx(&mut self) {
        for t in &mut self.tracks {
            if let Some(fx) = t.fx.as_mut() {
                fx.reset();
            }
        }
    }

    /// True if any audible track has Reverb or Delay enabled (for `.WAV` export ring-out tail).
    pub fn has_any_fx_tail(&self) -> bool {
        self.tracks.iter().any(|t| {
            let (gl, gr) = t.target_gains(self.any_solo);
            (gl > 0.0 || gr > 0.0) && t.fx_config.has_tail()
        })
    }

    pub fn song_end_frames(&self) -> usize {
        self.song_end_frames
    }

    /// Reset per-track block peak accumulators before rendering a WASAPI output buffer.
    #[inline]
    pub fn reset_block_peaks(&mut self) {
        for t in &mut self.tracks {
            t.last_block_peak = 0.0;
        }
    }

    /// Copy per-track `(track_id, peak)` pairs into a fixed stack buffer (zero allocations).
    #[inline]
    pub fn collect_block_peaks(&self, out: &mut [(usize, f32); 32]) -> usize {
        let n = self.tracks.len().min(out.len());
        for i in 0..n {
            out[i] = (self.tracks[i].id, self.tracks[i].last_block_peak);
        }
        n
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

    /// Real-time mix with ~8 ms per-sample gain smoothing on Volume, Pan, Mute, and Solo
    /// plus per-track non-destructive guitar pedalboard FX.
    #[inline]
    pub fn mix_raw_stereo_realtime(&mut self, pos: f64, bpm: u16) -> (f32, f32) {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;
        let any_solo = self.any_solo;
        let c = self.smooth_coeff;

        for t in &mut self.tracks {
            let (tgt_l, tgt_r) = t.target_gains(any_solo);
            t.cur_gain_l += (tgt_l - t.cur_gain_l) * c;
            t.cur_gain_r += (tgt_r - t.cur_gain_r) * c;
            if t.cur_gain_l < 1e-6 && tgt_l == 0.0 {
                t.cur_gain_l = 0.0;
            }
            if t.cur_gain_r < 1e-6 && tgt_r == 0.0 {
                t.cur_gain_r = 0.0;
            }
            if t.cur_gain_l == 0.0 && t.cur_gain_r == 0.0 {
                continue;
            }
            let (mut l, mut r) = t.sample_stereo_at(pos);
            if let Some(fx) = t.fx.as_mut() {
                if fx.config().is_active() {
                    (l, r) = fx.process_stereo(l, r, bpm);
                }
            }
            let out_l = l * t.cur_gain_l;
            let out_r = r * t.cur_gain_r;
            let peak = out_l.abs().max(out_r.abs());
            if peak > t.last_block_peak {
                t.last_block_peak = peak;
            }
            sum_l += out_l;
            sum_r += out_r;
        }
        (sum_l, sum_r)
    }

    /// Instantaneous (non-smoothed) mix for offline `.WAV` export and exact-gain sampling.
    #[inline]
    pub fn mix_raw_stereo_at(&mut self, pos: f64, bpm: u16) -> (f32, f32) {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;
        let any_solo = self.any_solo;
        for t in &mut self.tracks {
            let (gl, gr) = t.target_gains(any_solo);
            if gl == 0.0 && gr == 0.0 {
                continue;
            }
            let (mut l, mut r) = t.sample_stereo_at(pos);
            if let Some(fx) = t.fx.as_mut() {
                if fx.config().is_active() {
                    (l, r) = fx.process_stereo(l, r, bpm);
                }
            }
            sum_l += l * gl;
            sum_r += r * gr;
        }
        (sum_l, sum_r)
    }

    /// Instantaneous mix with soft clipping applied to both channels.
    #[inline]
    #[allow(dead_code)]
    pub fn mix_at_stereo(&mut self, pos: f64) -> (f32, f32) {
        let (l, r) = self.mix_raw_stereo_at(pos, 120);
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
            clips: vec![MixClip {
                start_frame: start,
                trim_start: 0,
                trim_end: len,
                fade_in_frames: 0,
                fade_out_frames: 0,
                samples_l: Arc::new(data),
                samples_r: None,
            }],
            volume: vol,
            pan: 0.0,
            muted,
            solo,
            excluded_for_record: false,
            cur_gain_l: 0.0,
            cur_gain_r: 0.0,
            fx_config: TrackFxConfig::default(),
            fx: None,
            last_block_peak: 0.0,
        }
    }

    #[test]
    fn constant_power_mono_pan_preserves_total_power() {
        for pan in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
            let (l, r) = pan_gains(pan, false);
            let power = l * l + r * r;
            assert!(
                (power - 1.0).abs() < 1e-5,
                "Mono pan {pan} broke constant power: {power}"
            );
        }
        assert_eq!(pan_gains(0.0, true), (1.0, 1.0));
    }

    #[test]
    fn mixer_sums_mono_and_stereo_respects_mute_solo_and_exclude() {
        let mut mixer = MultiTrackMixer::new();
        let stereo_backing = MixTrack {
            id: 2,
            clips: vec![MixClip {
                start_frame: 2,
                trim_start: 0,
                trim_end: 2,
                fade_in_frames: 0,
                fade_out_frames: 0,
                samples_l: Arc::new(vec![0.3, 0.3]),
                samples_r: Some(Arc::new(vec![-0.2, -0.2])),
            }],
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            excluded_for_record: false,
            cur_gain_l: 0.0,
            cur_gain_r: 0.0,
            fx_config: TrackFxConfig::default(),
            fx: None,
            last_block_peak: 0.0,
        };
        mixer.set_tracks(vec![
            mk_mono(1, 0, vec![0.4, 0.4, 0.4, 0.4], 1.0, false, false),
            stereo_backing,
        ]);
        assert_eq!(mixer.song_end_frames(), 4);

        let center_mono = 0.4 * std::f32::consts::FRAC_1_SQRT_2;
        let (l0, r0) = mixer.mix_at_stereo(0.0);
        assert!((l0 - center_mono).abs() < 1e-5);
        assert!((r0 - center_mono).abs() < 1e-5);

        let (l2, r2) = mixer.mix_at_stereo(2.0);
        assert!((l2 - (center_mono + 0.3)).abs() < 1e-5);
        assert!((r2 - (center_mono - 0.2)).abs() < 1e-5);

        mixer.update_track_params(1, 1.0, 0.0, true, false);
        let (lm, rm) = mixer.mix_at_stereo(2.0);
        assert!((lm - 0.3).abs() < 1e-5);
        assert!((rm - (-0.2)).abs() < 1e-5);

        mixer.update_track_params(1, 1.0, 0.0, false, true);
        let (ls, rs) = mixer.mix_at_stereo(2.0);
        assert!((ls - center_mono).abs() < 1e-5);
        assert!((rs - center_mono).abs() < 1e-5);

        mixer.update_track_params(1, 1.0, -1.0, false, true);
        let (pl, pr) = mixer.mix_at_stereo(2.0);
        assert!((pl - 0.4).abs() < 1e-5);
        assert!(pr.abs() < 1e-5);

        mixer.set_recording_exclude(Some(1));
        let (le, re) = mixer.mix_at_stereo(2.0);
        assert!((le - 0.3).abs() < 1e-5);
        assert!((re - (-0.2)).abs() < 1e-5);
    }

    #[test]
    fn realtime_mixer_smooths_mute_without_abrupt_jump() {
        let mut mixer = MultiTrackMixer::with_sample_rate(48_000);
        mixer.set_tracks(vec![mk_mono(1, 0, vec![1.0; 4_800], 1.0, false, false)]);
        let (initial, _) = mixer.mix_raw_stereo_realtime(10.0, 120);
        assert!((initial - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);

        mixer.update_track_params(1, 1.0, 0.0, true, false);
        let (after_one, _) = mixer.mix_raw_stereo_realtime(11.0, 120);
        assert!(after_one > 0.5 && after_one < initial);

        let mut last = after_one;
        for i in 12..2_900 {
            last = mixer.mix_raw_stereo_realtime(i as f64, 120).0;
        }
        assert!(last < 0.002, "Smoothed mute did not converge: {last}");
    }

    #[test]
    fn clip_fade_in_and_fade_out_envelopes_are_smooth() {
        let clip = MixClip {
            start_frame: 0,
            trim_start: 0,
            trim_end: 1000,
            fade_in_frames: 200,
            fade_out_frames: 200,
            samples_l: Arc::new(vec![1.0; 1000]),
            samples_r: None,
        };
        // Start of fade-in is 0.0, midpoint is ~0.5, flat middle is 1.0, midpoint of fade-out is ~0.5
        assert!(clip.sample_stereo_at(0.0).0 < 1e-4);
        assert!((clip.sample_stereo_at(100.0).0 - 0.5).abs() < 1e-3);
        assert!((clip.sample_stereo_at(500.0).0 - 1.0).abs() < 1e-5);
        assert!((clip.sample_stereo_at(900.0).0 - 0.5).abs() < 1e-3);
        assert!(clip.sample_stereo_at(999.0).0 < 0.01);
    }

    #[test]
    fn mixer_respects_trim_start_trim_end_and_edge_fades() {
        let mut data = vec![0.1f32; 200];
        data.extend(vec![0.6f32; 600]);
        data.extend(vec![0.9f32; 200]);

        let clip = MixClip {
            start_frame: 50,
            trim_start: 200,
            trim_end: 800,
            fade_in_frames: 0,
            fade_out_frames: 0,
            samples_l: Arc::new(data),
            samples_r: None,
        };
        assert_eq!(clip.visible_len(), 600);
        assert_eq!(clip.end_frame(), 650);

        assert_eq!(clip.sample_stereo_at(49.0), (0.0, 0.0));
        assert_eq!(clip.sample_stereo_at(50.0), (0.0, 0.0));
        let (mid_l, mid_r) = clip.sample_stereo_at(350.0);
        assert!((mid_l - 0.6).abs() < 1e-5);
        assert!((mid_r - 0.6).abs() < 1e-5);
        assert_eq!(clip.sample_stereo_at(650.0), (0.0, 0.0));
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
