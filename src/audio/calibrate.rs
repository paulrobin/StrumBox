//! 3-Second Auto-Sync Round-Trip Latency Calibration for Windows WASAPI.
//!
//! Plays 3 crisp 2.2 kHz ping clicks through the PC speakers while listening on the active
//! input stream, measures the leading-edge arrival time of each ping, rejects noise outliers
//! via median consensus, and returns the measured round-trip delay in milliseconds.

use std::f32::consts::TAU;

use super::resampler::INTERNAL_SAMPLE_RATE;

/// Ping start offsets (in 48 kHz frames): 0.35s, 1.05s, 1.75s.
pub const CALIB_PING_FRAMES: [usize; 3] = [16_800, 50_400, 84_000];
/// Total calibration capture length in 48 kHz frames (~2.35 seconds).
pub const CALIB_TOTAL_FRAMES: usize = 112_800;

/// Result of a successful Auto-Sync latency measurement.
#[derive(Debug, Clone, Copy)]
pub struct CalibrationResult {
    /// Recommended `sync_offset_ms` value (clamped to `0..=150 ms`).
    pub latency_ms: u32,
    /// Number of test pings cleanly heard (`2` or `3`).
    pub pings_detected: usize,
    /// Maximum spread between agreeing pings in ms (shows measurement confidence).
    pub spread_ms: u32,
}

/// Synthesize one sample of the 3-ping calibration test signal at fractional 48 kHz `frame_pos`.
#[inline]
pub fn calibration_ping_sample(frame_pos: f64) -> f32 {
    if frame_pos < 0.0 || frame_pos >= CALIB_TOTAL_FRAMES as f64 {
        return 0.0;
    }
    const PING_LEN: f64 = 576.0; // 12 ms crisp burst at 48 kHz
    for &start in &CALIB_PING_FRAMES {
        let rel = frame_pos - start as f64;
        if (0.0..PING_LEN).contains(&rel) {
            let t = rel as f32 / INTERNAL_SAMPLE_RATE as f32;
            let attack = (t / 0.0005).min(1.0);
            let decay = (-t * 280.0).exp();
            let tone = (TAU * 2200.0 * t).sin() + 0.35 * (TAU * 3300.0 * t).sin();
            return (tone * attack * decay * 0.65).clamp(-0.9, 0.9);
        }
    }
    0.0
}

/// Analyze a 48 kHz mono calibration recording and measure round-trip latency in ms.
pub fn detect_roundtrip_latency_ms(recorded: &[f32]) -> Result<CalibrationResult, String> {
    if recorded.len() < CALIB_PING_FRAMES[2] + 9_600 {
        return Err(
            "Calibration recording was too short — make sure your guitar input is connected and unmuted."
                .into(),
        );
    }

    // 1. Measure baseline noise floor over 0.05s..0.30s (quiet window before first ping)
    let quiet_start = 2_400usize.min(recorded.len());
    let quiet_end = 14_400usize.min(recorded.len());
    let mut noise_env = 0.0005f32;
    let win = 64usize; // ~1.3 ms smoothing window
    if quiet_end > quiet_start + win {
        let mut sum = 0.0f32;
        for &s in &recorded[quiet_start..quiet_start + win] {
            sum += s.abs();
        }
        noise_env = noise_env.max(sum / win as f32);
        for i in (quiet_start + win)..quiet_end {
            sum += recorded[i].abs() - recorded[i - win].abs();
            noise_env = noise_env.max(sum / win as f32);
        }
    }

    // Search window after each emitted ping: +4 ms .. +200 ms
    let min_delay_frames = 192usize; // 4 ms
    let max_delay_frames = 9_600usize; // 200 ms
    let min_threshold = (noise_env * 3.5).max(0.01);

    let mut delays_ms: Vec<f32> = Vec::with_capacity(3);

    for &ping_start in &CALIB_PING_FRAMES {
        let s0 = (ping_start + min_delay_frames).min(recorded.len());
        let s1 = (ping_start + max_delay_frames).min(recorded.len());
        if s1 <= s0 + win {
            continue;
        }

        // Compute running 1.3 ms rectified envelope to find the strongest ping burst
        let mut sum = 0.0f32;
        for &v in &recorded[s0..s0 + win] {
            sum += v.abs();
        }
        let mut best_env = sum / win as f32;
        let mut best_idx = s0;

        for i in (s0 + win)..s1 {
            sum += recorded[i].abs() - recorded[i - win].abs();
            let env = sum / win as f32;
            if env > best_env {
                best_env = env;
                best_idx = i - win;
            }
        }

        if best_env < min_threshold {
            continue;
        }

        // Scan backward up to 6 ms (288 samples) from envelope peak to pinpoint the sharp onset edge
        let onset_thresh = best_env * 0.35;
        let scan_back_start = best_idx.saturating_sub(288).max(s0);
        let mut onset_idx = best_idx;
        for i in (scan_back_start..=best_idx).rev() {
            if recorded[i].abs() >= onset_thresh {
                onset_idx = i;
            } else if i + 16 < onset_idx {
                break;
            }
        }

        let delay_frames = onset_idx.saturating_sub(ping_start);
        let delay_ms = (delay_frames as f32 * 1000.0) / INTERNAL_SAMPLE_RATE as f32;
        delays_ms.push(delay_ms);
    }

    if delays_ms.len() < 2 {
        return Err(
            "Couldn't clearly hear the test clicks! Turn your speakers up slightly (or hold headphones near your guitar pickup / mic), keep quiet, and try again."
                .into(),
        );
    }

    delays_ms.sort_by(|a, b| a.total_cmp(b));

    // Consensus check: if 3 pings detected, pick the tightest pair/triple to reject any single outlier
    let (chosen_ms, used_count, spread) = if delays_ms.len() == 3 {
        let total_spread = delays_ms[2] - delays_ms[0];
        if total_spread <= 20.0 {
            (delays_ms[1], 3, total_spread)
        } else {
            let d01 = delays_ms[1] - delays_ms[0];
            let d12 = delays_ms[2] - delays_ms[1];
            if d01 <= d12 && d01 <= 20.0 {
                (0.5 * (delays_ms[0] + delays_ms[1]), 2, d01)
            } else if d12 <= 20.0 {
                (0.5 * (delays_ms[1] + delays_ms[2]), 2, d12)
            } else {
                return Err(
                    "Background noise interfered with the clicks (readings varied too much) — try again in a quieter room!"
                        .into(),
                );
            }
        }
    } else {
        let spread = delays_ms[1] - delays_ms[0];
        if spread > 20.0 {
            return Err(
                "Readings didn't match closely enough — hold your mic/pickup steady near the speakers and try again."
                    .into(),
            );
        }
        (0.5 * (delays_ms[0] + delays_ms[1]), 2, spread)
    };

    Ok(CalibrationResult {
        latency_ms: chosen_ms.round().clamp(0.0, 150.0) as u32,
        pings_detected: used_count,
        spread_ms: spread.round() as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_delayed_recording(delay_ms: u32, noise_amp: f32) -> Vec<f32> {
        let delay_frames = ((delay_ms as f64 * INTERNAL_SAMPLE_RATE as f64) / 1000.0).round() as usize;
        let mut buf = vec![0.0f32; CALIB_TOTAL_FRAMES];
        for (i, s) in buf.iter_mut().enumerate() {
            // Subtle deterministic background noise in [-noise_amp, +noise_amp]
            let n = ((((i.wrapping_mul(2_654_435_761) >> 16) & 0xFF) as f32 / 255.0) - 0.5)
                * 2.0
                * noise_amp;
            let ping = if i >= delay_frames {
                calibration_ping_sample((i - delay_frames) as f64) * 0.5
            } else {
                0.0
            };
            *s = (n + ping).clamp(-1.0, 1.0);
        }
        buf
    }

    #[test]
    fn detects_roundtrip_latency_accurately_with_noise() {
        let rec = make_delayed_recording(42, 0.004);
        let res = detect_roundtrip_latency_ms(&rec).expect("should detect 42ms latency");
        assert!(
            (res.latency_ms as i32 - 42).abs() <= 2,
            "Expected ~42 ms, got {} ms",
            res.latency_ms
        );
        assert_eq!(res.pings_detected, 3);
    }

    #[test]
    fn rejects_single_outlier_and_still_measures_cleanly() {
        let mut rec = make_delayed_recording(55, 0.002);
        // Inject a loud clap/bump during ping #2 at an unrelated delay (+140 ms)
        let bump_at = CALIB_PING_FRAMES[1] + 6_720;
        for i in 0..200 {
            rec[bump_at + i] = 0.95;
        }
        let res = detect_roundtrip_latency_ms(&rec).expect("median should reject outlier");
        assert!(
            (res.latency_ms as i32 - 55).abs() <= 2,
            "Expected ~55 ms, got {} ms",
            res.latency_ms
        );
    }

    #[test]
    fn returns_friendly_error_when_recording_is_silent() {
        let rec = vec![0.0002f32; CALIB_TOTAL_FRAMES];
        assert!(detect_roundtrip_latency_ms(&rec).is_err());
    }
}
