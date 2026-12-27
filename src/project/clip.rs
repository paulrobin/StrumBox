use std::sync::Arc;

use crate::audio::mixer::MixClip;
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;

/// Number of 48 kHz samples summarized into one waveform peak bin (~10.7 ms per bin).
pub const SAMPLES_PER_PEAK_BIN: usize = 512;

/// Minimum trimmed clip length (0.1 seconds at 48 kHz) so a clip can never be squished to zero.
pub const MIN_CLIP_FRAMES: usize = 4_800;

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
        self.fade_out_frames = self
            .fade_out_frames
            .min(vis.saturating_sub(self.fade_in_frames / 2));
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
