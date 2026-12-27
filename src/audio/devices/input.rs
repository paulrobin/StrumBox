use std::sync::{atomic::Ordering, Arc};

use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::Producer;

use crate::audio::resampler::{
    extract_input_sample, DcBlocker, InputChannelMode, StreamingResampler, INTERNAL_SAMPLE_RATE,
};

use super::InputShared;

/// Build and start a WASAPI input stream that feeds the live meter, recording ring buffer,
/// and (when open) the guitar pitch tuner ring buffer.
pub fn start_input_stream(
    device: &cpal::Device,
    shared: Arc<InputShared>,
    mut sample_tx: Producer<f32>,
    mut tuner_tx: Producer<f32>,
    mut live_tx: Producer<f32>,
) -> Result<(cpal::Stream, u32, u16), String> {
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Could not read input audio format: {e}"))?;

    let channels = supported.channels();
    let sample_rate = supported.sample_rate().0;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let mut dc_blocker = DcBlocker::new(sample_rate);
    let mut resampler = StreamingResampler::new(sample_rate, INTERNAL_SAMPLE_RATE);
    let mut frame_scratch = [0.0f32; 16];
    let ch_usize = (channels as usize).max(1);

    let err_fn = |err| {
        eprintln!("WASAPI input stream error: {err}");
    };

    let process_frame = |frame: &[f32],
                         shared: &InputShared,
                         dc_blocker: &mut DcBlocker,
                         resampler: &mut StreamingResampler,
                         sample_tx: &mut Producer<f32>,
                         tuner_tx: &mut Producer<f32>,
                         live_tx: &mut Producer<f32>| {
        let mode = InputChannelMode::from_u8(shared.channel_mode.load(Ordering::Relaxed));
        let raw_mono = if shared.input_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            extract_input_sample(frame, mode)
        };
        // Strip sub-20 Hz DC bias & desk rumble before metering, tuner, live FX, and recording
        let mono = dc_blocker.process(raw_mono);
        shared.update_peak(mono.abs());

        let recording = shared.is_recording.load(Ordering::Acquire);
        let tuning = shared.tuner_enabled.load(Ordering::Relaxed);
        let live_mon = shared.live_monitor_enabled.load(Ordering::Relaxed);
        resampler.push_sample(mono, |s| {
            if recording {
                let _ = sample_tx.push(s);
            }
            if tuning {
                let _ = tuner_tx.push(s);
            }
            if live_mon {
                let _ = live_tx.push(s);
            }
        });
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| {
                for frame in data.chunks_exact(ch_usize) {
                    process_frame(
                        frame,
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                        &mut live_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let copy_len = ch_usize.min(frame_scratch.len());
                for frame in data.chunks_exact(ch_usize) {
                    for (dst, &src) in frame_scratch[..copy_len].iter_mut().zip(frame.iter()) {
                        *dst = f32::from(src) / 32768.0;
                    }
                    process_frame(
                        &frame_scratch[..copy_len],
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                        &mut live_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let copy_len = ch_usize.min(frame_scratch.len());
                for frame in data.chunks_exact(ch_usize) {
                    for (dst, &src) in frame_scratch[..copy_len].iter_mut().zip(frame.iter()) {
                        *dst = (f32::from(src) - 32768.0) / 32768.0;
                    }
                    process_frame(
                        &frame_scratch[..copy_len],
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                        &mut live_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I32 => device.build_input_stream(
            &config,
            move |data: &[i32], _| {
                let copy_len = ch_usize.min(frame_scratch.len());
                for frame in data.chunks_exact(ch_usize) {
                    for (dst, &src) in frame_scratch[..copy_len].iter_mut().zip(frame.iter()) {
                        *dst = (src as f64 / 2_147_483_648.0) as f32;
                    }
                    process_frame(
                        &frame_scratch[..copy_len],
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                        &mut live_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        other => {
            return Err(format!("Unsupported input sample format: {other:?}"));
        }
    }
    .map_err(|e| format!("Could not open guitar input stream: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Could not start guitar input stream: {e}"))?;

    Ok((stream, sample_rate, channels))
}
