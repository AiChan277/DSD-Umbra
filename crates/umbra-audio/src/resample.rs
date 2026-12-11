//! High-quality asynchronous audio resampling (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.4).
//!
//! Uses `rubato::Async::<f32>::new_sinc` with a `256`-tap windowed sinc filter
//! (`BlackmanHarris2` window, automatic anti-aliasing cutoff, cubic sub-sample
//! interpolation) so all timelines play at a uniform project sample rate
//! (`48_000 Hz` default) without re-encoding or aliasing.

use std::fmt;

use rubato::audioadapter_buffers::direct::SequentialSlice;
use rubato::{Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters, WindowFunction};

/// Fixed input chunk size used for streaming sinc resampling.
pub const DEFAULT_RESAMPLER_CHUNK_FRAMES: usize = 1024;

/// Number of sinc filter taps mandated by `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.4.
pub const SINC_TAP_COUNT: usize = 256;

/// Errors raised while constructing or running [`SincResampler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResampleAudioError {
    /// Sample rate must be strictly positive.
    InvalidSampleRate {
        /// Source sample rate in Hz.
        source_rate: u32,
        /// Target project sample rate in Hz.
        target_rate: u32,
    },
    /// Channel count must be at least 1.
    InvalidChannels(usize),
    /// Resampler chunk size must be at least 1.
    InvalidChunkSize(usize),
    /// Caller buffer did not match expected planar channel/frame layout.
    BufferLayout {
        /// Expected sample count.
        expected_samples: usize,
        /// Actual sample count supplied.
        actual_samples: usize,
    },
    /// Underlying `rubato` construction or processing failure.
    Backend(String),
}

impl fmt::Display for ResampleAudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSampleRate { source_rate, target_rate } => {
                write!(f, "invalid sample rate conversion: {source_rate} Hz -> {target_rate} Hz")
            }
            Self::InvalidChannels(ch) => write!(f, "invalid channel count: {ch}"),
            Self::InvalidChunkSize(n) => write!(f, "invalid resampler chunk size: {n}"),
            Self::BufferLayout { expected_samples, actual_samples } => write!(
                f,
                "planar audio buffer layout mismatch: expected at least {expected_samples} samples, got {actual_samples}"
            ),
            Self::Backend(msg) => write!(f, "rubato error: {msg}"),
        }
    }
}

impl std::error::Error for ResampleAudioError {}

struct SincState {
    inner: Async<f32>,
    /// Pre-allocated planar input chunk (`channels * chunk_size`).
    staging_in: Vec<f32>,
    /// Number of valid frames currently staged in each channel of `staging_in`.
    staging_frames: usize,
    /// Pre-allocated planar output chunk (`channels * max_out_frames`).
    chunk_out: Vec<f32>,
    /// Packed planar scratch (`channels * max_out_frames`) used after startup delay trimming.
    packed_out: Vec<f32>,
    max_out_frames: usize,
    /// Remaining startup delay frames (`output_delay()`) to drop after `new`/`reset`.
    frames_to_trim: usize,
    /// Exact startup delay reported by `rubato`.
    output_delay_frames: usize,
    /// Total native frames fed into the resampler since `new`/`reset`.
    total_in_frames: u64,
    /// Total trimmed output frames emitted since `new`/`reset`.
    total_out_frames: u64,
}

enum ResamplerInner {
    Passthrough,
    Sinc(Box<SincState>),
}

/// Planar `f32` asynchronous resampler (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.4).
///
/// Streaming calls (`push_planar`, `flush`) reuse pre-allocated internal chunk
/// buffers and perform zero heap allocations once constructed.
pub struct SincResampler {
    source_rate: u32,
    target_rate: u32,
    channels: usize,
    chunk_size: usize,
    mode: ResamplerInner,
}

impl fmt::Debug for SincResampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SincResampler")
            .field("source_rate", &self.source_rate)
            .field("target_rate", &self.target_rate)
            .field("channels", &self.channels)
            .field("chunk_size", &self.chunk_size)
            .field("passthrough", &self.is_passthrough())
            .finish()
    }
}

impl SincResampler {
    /// Construct a planar `f32` resampler from `source_rate` to `target_rate`.
    pub fn new(
        source_rate: u32,
        target_rate: u32,
        channels: usize,
    ) -> Result<Self, ResampleAudioError> {
        Self::with_chunk_size(source_rate, target_rate, channels, DEFAULT_RESAMPLER_CHUNK_FRAMES)
    }

    /// Construct a resampler with an explicit fixed input `chunk_size`.
    pub fn with_chunk_size(
        source_rate: u32,
        target_rate: u32,
        channels: usize,
        chunk_size: usize,
    ) -> Result<Self, ResampleAudioError> {
        if source_rate == 0 || target_rate == 0 {
            return Err(ResampleAudioError::InvalidSampleRate { source_rate, target_rate });
        }
        if channels == 0 {
            return Err(ResampleAudioError::InvalidChannels(channels));
        }
        if chunk_size == 0 {
            return Err(ResampleAudioError::InvalidChunkSize(chunk_size));
        }

        if source_rate == target_rate {
            return Ok(Self {
                source_rate,
                target_rate,
                channels,
                chunk_size,
                mode: ResamplerInner::Passthrough,
            });
        }

        let ratio = f64::from(target_rate) / f64::from(source_rate);
        let params =
            SincInterpolationParameters::new(SINC_TAP_COUNT, WindowFunction::BlackmanHarris2);
        let inner =
            Async::<f32>::new_sinc(ratio, 1.0, &params, chunk_size, channels, FixedAsync::Input)
                .map_err(|err| ResampleAudioError::Backend(err.to_string()))?;

        let max_out_frames = inner.output_frames_max().max(1);
        let output_delay_frames = inner.output_delay();

        Ok(Self {
            source_rate,
            target_rate,
            channels,
            chunk_size,
            mode: ResamplerInner::Sinc(Box::new(SincState {
                inner,
                staging_in: vec![0.0; channels * chunk_size],
                staging_frames: 0,
                chunk_out: vec![0.0; channels * max_out_frames],
                packed_out: vec![0.0; channels * max_out_frames],
                max_out_frames,
                frames_to_trim: output_delay_frames,
                output_delay_frames,
                total_in_frames: 0,
                total_out_frames: 0,
            })),
        })
    }

    /// Source stream sample rate in Hz.
    #[must_use]
    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }

    /// Destination project sample rate in Hz.
    #[must_use]
    pub fn target_rate(&self) -> u32 {
        self.target_rate
    }

    /// Number of audio channels.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Fixed input chunk size in frames.
    #[must_use]
    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    /// `true` when source and target sample rates are identical.
    #[must_use]
    pub fn is_passthrough(&self) -> bool {
        matches!(self.mode, ResamplerInner::Passthrough)
    }

    /// Startup filter delay in output frames trimmed on initial prime or after [`Self::reset`].
    #[must_use]
    pub fn output_delay_frames(&self) -> usize {
        match &self.mode {
            ResamplerInner::Passthrough => 0,
            ResamplerInner::Sinc(state) => state.output_delay_frames,
        }
    }

    /// Reset internal filter history and queued frames after a seek or stream restart.
    pub fn reset(&mut self) {
        if let ResamplerInner::Sinc(state) = &mut self.mode {
            state.inner.reset();
            state.staging_in.fill(0.0);
            state.staging_frames = 0;
            state.frames_to_trim = state.output_delay_frames;
            state.total_in_frames = 0;
            state.total_out_frames = 0;
        }
    }

    /// Stream planar input (`channels * in_frames`) through the resampler without allocating.
    ///
    /// For every resampled block produced, invokes `on_output(planar_slice, out_frames)` where
    /// `planar_slice` has tight channel stride `out_frames` (`ch * out_frames + frame`).
    pub fn push_planar<F>(
        &mut self,
        in_planar: &[f32],
        in_frames: usize,
        mut on_output: F,
    ) -> Result<(), ResampleAudioError>
    where
        F: FnMut(&[f32], usize),
    {
        let needed = self.channels.saturating_mul(in_frames);
        if in_planar.len() < needed {
            return Err(ResampleAudioError::BufferLayout {
                expected_samples: needed,
                actual_samples: in_planar.len(),
            });
        }
        if in_frames == 0 {
            return Ok(());
        }

        let channels = self.channels;
        let chunk_size = self.chunk_size;
        match &mut self.mode {
            ResamplerInner::Passthrough => {
                on_output(&in_planar[..needed], in_frames);
                Ok(())
            }
            ResamplerInner::Sinc(state) => {
                state.total_in_frames += in_frames as u64;
                let mut src_offset = 0usize;
                while src_offset < in_frames {
                    let take = (chunk_size - state.staging_frames).min(in_frames - src_offset);
                    for c in 0..channels {
                        let dst_start = c * chunk_size + state.staging_frames;
                        let src_start = c * in_frames + src_offset;
                        state.staging_in[dst_start..dst_start + take]
                            .copy_from_slice(&in_planar[src_start..src_start + take]);
                    }
                    state.staging_frames += take;
                    src_offset += take;

                    if state.staging_frames == chunk_size {
                        Self::process_chunk_and_emit(
                            &mut state.inner,
                            channels,
                            chunk_size,
                            state.max_out_frames,
                            &state.staging_in,
                            &mut state.chunk_out,
                            &mut state.packed_out,
                            &mut state.frames_to_trim,
                            &mut state.total_out_frames,
                            None,
                            None,
                            &mut on_output,
                        )?;
                        state.staging_frames = 0;
                    }
                }
                Ok(())
            }
        }
    }

    /// Flush any staged partial input and zero-pad the resampler tail at end-of-stream.
    pub fn flush<F>(&mut self, mut on_output: F) -> Result<(), ResampleAudioError>
    where
        F: FnMut(&[f32], usize),
    {
        let channels = self.channels;
        let chunk_size = self.chunk_size;
        let ratio_num = u128::from(self.target_rate);
        let ratio_den = u128::from(self.source_rate);

        match &mut self.mode {
            ResamplerInner::Passthrough => Ok(()),
            ResamplerInner::Sinc(state) => {
                if state.total_in_frames == 0 {
                    return Ok(());
                }
                let expected_total =
                    (u128::from(state.total_in_frames) * ratio_num).div_ceil(ratio_den) as u64;

                if state.staging_frames > 0 {
                    let partial = state.staging_frames;
                    let idx = Indexing {
                        input_offset: 0,
                        output_offset: 0,
                        active_channels_mask: None,
                        partial_len: Some(partial),
                    };
                    let max_emit = expected_total.saturating_sub(state.total_out_frames) as usize;
                    Self::process_chunk_and_emit(
                        &mut state.inner,
                        channels,
                        chunk_size,
                        state.max_out_frames,
                        &state.staging_in,
                        &mut state.chunk_out,
                        &mut state.packed_out,
                        &mut state.frames_to_trim,
                        &mut state.total_out_frames,
                        Some(&idx),
                        Some(max_emit),
                        &mut on_output,
                    )?;
                    state.staging_frames = 0;
                }

                let zero_idx = Indexing {
                    input_offset: 0,
                    output_offset: 0,
                    active_channels_mask: None,
                    partial_len: Some(0),
                };
                while state.total_out_frames < expected_total {
                    let max_emit = expected_total.saturating_sub(state.total_out_frames) as usize;
                    Self::process_chunk_and_emit(
                        &mut state.inner,
                        channels,
                        chunk_size,
                        state.max_out_frames,
                        &state.staging_in,
                        &mut state.chunk_out,
                        &mut state.packed_out,
                        &mut state.frames_to_trim,
                        &mut state.total_out_frames,
                        Some(&zero_idx),
                        Some(max_emit),
                        &mut on_output,
                    )?;
                }
                Ok(())
            }
        }
    }

    /// Convenience helper for resampling a complete planar buffer into a newly allocated
    /// planar vector `(out_planar, out_frames)`.
    pub fn resample_all_planar(
        &mut self,
        in_planar: &[f32],
        in_frames: usize,
    ) -> Result<(Vec<f32>, usize), ResampleAudioError> {
        let needed = self.channels.saturating_mul(in_frames);
        if in_planar.len() < needed {
            return Err(ResampleAudioError::BufferLayout {
                expected_samples: needed,
                actual_samples: in_planar.len(),
            });
        }
        if in_frames == 0 {
            return Ok((Vec::new(), 0));
        }

        if self.is_passthrough() {
            return Ok((in_planar[..needed].to_vec(), in_frames));
        }

        self.reset();
        let channels = self.channels;
        let expected_out = ((in_frames as f64) * f64::from(self.target_rate)
            / f64::from(self.source_rate))
        .ceil() as usize
            + 16;
        let mut channel_bufs = vec![Vec::with_capacity(expected_out); channels];

        self.push_planar(in_planar, in_frames, |block, frames| {
            for c in 0..channels {
                channel_bufs[c].extend_from_slice(&block[c * frames..(c + 1) * frames]);
            }
        })?;
        self.flush(|block, frames| {
            for c in 0..channels {
                channel_bufs[c].extend_from_slice(&block[c * frames..(c + 1) * frames]);
            }
        })?;

        let out_frames = channel_bufs.first().map_or(0, Vec::len);
        let mut packed = Vec::with_capacity(channels * out_frames);
        for ch in channel_bufs {
            packed.extend_from_slice(&ch);
        }
        Ok((packed, out_frames))
    }

    #[allow(clippy::too_many_arguments)]
    fn process_chunk_and_emit<F>(
        inner: &mut Async<f32>,
        channels: usize,
        chunk_size: usize,
        max_out_frames: usize,
        staging_in: &[f32],
        chunk_out: &mut [f32],
        packed_out: &mut [f32],
        frames_to_trim: &mut usize,
        total_out_frames: &mut u64,
        indexing: Option<&Indexing>,
        max_emit: Option<usize>,
        on_output: &mut F,
    ) -> Result<(), ResampleAudioError>
    where
        F: FnMut(&[f32], usize),
    {
        let in_adapter = SequentialSlice::new(staging_in, channels, chunk_size)
            .map_err(|err| ResampleAudioError::Backend(err.to_string()))?;
        let mut out_adapter = SequentialSlice::new_mut(chunk_out, channels, max_out_frames)
            .map_err(|err| ResampleAudioError::Backend(err.to_string()))?;

        let (_used_in, produced) = inner
            .process_into_buffer(&in_adapter, &mut out_adapter, indexing)
            .map_err(|err| ResampleAudioError::Backend(err.to_string()))?;

        let trim = (*frames_to_trim).min(produced);
        *frames_to_trim -= trim;
        let available = produced - trim;
        let emit = match max_emit {
            Some(cap) => available.min(cap),
            None => available,
        };
        if emit > 0 {
            for c in 0..channels {
                let src_base = c * max_out_frames + trim;
                let dst_base = c * emit;
                packed_out[dst_base..dst_base + emit]
                    .copy_from_slice(&chunk_out[src_base..src_base + emit]);
            }
            *total_out_frames += emit as u64;
            on_output(&packed_out[..channels * emit], emit);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Generate a pure planar sine wave at `freq_hz`.
    fn generate_planar_sine(
        sample_rate: u32,
        freq_hz: f64,
        channels: usize,
        frames: usize,
    ) -> Vec<f32> {
        let mut out = vec![0.0f32; channels * frames];
        for n in 0..frames {
            let v = (2.0 * PI * freq_hz * (n as f64) / f64::from(sample_rate)).sin() as f32;
            for c in 0..channels {
                out[c * frames + n] = v;
            }
        }
        out
    }

    /// Estimate the dominant frequency in Hz around `center_hz` by maximizing the
    /// Hann-windowed DTFT magnitude squared over iterative parabolic / golden refinement.
    fn measure_peak_frequency_hz(samples: &[f32], sample_rate: u32, center_hz: f64) -> f64 {
        let n = samples.len();
        let inv_n_minus_1 = 1.0 / (n.saturating_sub(1).max(1) as f64);
        let windowed: Vec<f64> = samples
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let w = 0.5 * (1.0 - (2.0 * PI * (i as f64) * inv_n_minus_1).cos());
                f64::from(s) * w
            })
            .collect();

        let power_at = |freq: f64| -> f64 {
            let step = 2.0 * PI * freq / f64::from(sample_rate);
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, &w) in windowed.iter().enumerate() {
                let ang = step * (i as f64);
                re += w * ang.cos();
                im -= w * ang.sin();
            }
            re * re + im * im
        };

        // Ternary search over [center_hz - 2.0, center_hz + 2.0] down to < 1e-6 Hz.
        let mut lo = center_hz - 2.0;
        let mut hi = center_hz + 2.0;
        for _ in 0..60 {
            let m1 = lo + (hi - lo) / 3.0;
            let m2 = hi - (hi - lo) / 3.0;
            if power_at(m1) < power_at(m2) {
                lo = m1;
            } else {
                hi = m2;
            }
        }
        0.5 * (lo + hi)
    }

    /// Measure total harmonic distortion + noise (THD+N) in dB relative to the coherent
    /// fundamental sinusoid at `freq_hz` over an interior steady-state window.
    fn measure_thd_n_db(samples: &[f32], sample_rate: u32, freq_hz: f64) -> f64 {
        let n = samples.len();
        let step = 2.0 * PI * freq_hz / f64::from(sample_rate);

        // Least-squares fit `a * cos(w*n) + b * sin(w*n)` via exact orthonormal projection.
        let mut c2 = 0.0f64;
        let mut s2 = 0.0f64;
        let mut cs = 0.0f64;
        let mut xc = 0.0f64;
        let mut xs = 0.0f64;
        for (i, &s) in samples.iter().enumerate() {
            let ang = step * (i as f64);
            let c = ang.cos();
            let sn = ang.sin();
            let x = f64::from(s);
            c2 += c * c;
            s2 += sn * sn;
            cs += c * sn;
            xc += x * c;
            xs += x * sn;
        }
        let det = c2 * s2 - cs * cs;
        let a = (xc * s2 - xs * cs) / det;
        let b = (xs * c2 - xc * cs) / det;

        let mut fund_pow = 0.0f64;
        let mut err_pow = 0.0f64;
        for (i, &s) in samples.iter().enumerate() {
            let ang = step * (i as f64);
            let est = a * ang.cos() + b * ang.sin();
            let err = f64::from(s) - est;
            fund_pow += est * est;
            err_pow += err * err;
        }
        let rms_fund = (fund_pow / (n as f64)).sqrt();
        let rms_err = (err_pow / (n as f64)).sqrt().max(1.0e-12);
        20.0 * (rms_err / rms_fund).log10()
    }

    #[test]
    fn sine_44k1_resampled_to_48k_meets_thd_and_frequency_spec() -> Result<(), ResampleAudioError> {
        let in_frames = 44_100 * 2; // 2.0 s @ 44.1 kHz
        let input = generate_planar_sine(44_100, 1000.0, 2, in_frames);
        let mut resampler = SincResampler::new(44_100, 48_000, 2)?;
        let (output, out_frames) = resampler.resample_all_planar(&input, in_frames)?;
        assert_eq!(out_frames, 48_000 * 2);

        // Trim 4096 boundary frames at each end so edge filter truncation is excluded while keeping
        // 1.5 s+ of continuous steady-state tone.
        let guard = 4096;
        let steady_end = out_frames - guard;
        for ch in 0..2 {
            let ch_slice = &output[ch * out_frames + guard..ch * out_frames + steady_end];
            let peak_hz = measure_peak_frequency_hz(ch_slice, 48_000, 1000.0);
            let thd_n_db = measure_thd_n_db(ch_slice, 48_000, 1000.0);
            println!("44.1->48k ch{ch}: peak_hz={peak_hz:.6}, thd_n={thd_n_db:.2} dB");
            assert!(
                (peak_hz - 1000.0).abs() < 0.01,
                "ch {ch} peak frequency {peak_hz:.6} Hz drifted beyond 0.01 Hz"
            );
            assert!(thd_n_db < -100.0, "ch {ch} THD+N {thd_n_db:.2} dB did not meet < -100 dB");
        }
        Ok(())
    }

    #[test]
    fn streaming_push_and_flush_matches_full_clip_resample() -> Result<(), ResampleAudioError> {
        let in_frames = 44_100 + 333;
        let input = generate_planar_sine(44_100, 1000.0, 2, in_frames);

        let mut r_full = SincResampler::new(44_100, 48_000, 2)?;
        let (full_out, full_frames) = r_full.resample_all_planar(&input, in_frames)?;

        let mut r_stream = SincResampler::new(44_100, 48_000, 2)?;
        let mut streamed_ch = [Vec::new(), Vec::new()];

        // Push irregular block sizes (e.g., 777 frames) to verify staging continuity across chunks.
        let mut off = 0usize;
        let block = 777;
        let mut tmp_block = vec![0.0f32; 2 * block];
        while off < in_frames {
            let n = block.min(in_frames - off);
            for c in 0..2 {
                tmp_block[c * n..(c + 1) * n]
                    .copy_from_slice(&input[c * in_frames + off..c * in_frames + off + n]);
            }
            r_stream.push_planar(&tmp_block[..2 * n], n, |out, out_frames| {
                for c in 0..2 {
                    streamed_ch[c].extend_from_slice(&out[c * out_frames..(c + 1) * out_frames]);
                }
            })?;
            off += n;
        }
        r_stream.flush(|out, out_frames| {
            for c in 0..2 {
                streamed_ch[c].extend_from_slice(&out[c * out_frames..(c + 1) * out_frames]);
            }
        })?;

        assert_eq!(streamed_ch[0].len(), full_frames);
        for c in 0..2 {
            let ref_slice = &full_out[c * full_frames..(c + 1) * full_frames];
            let max_diff = streamed_ch[c]
                .iter()
                .zip(ref_slice.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(max_diff < 1e-6, "stream vs batch mismatch on ch {c}: {max_diff}");
        }
        Ok(())
    }

    #[test]
    fn passthrough_preserves_exact_samples() -> Result<(), ResampleAudioError> {
        let input = generate_planar_sine(48_000, 1000.0, 2, 2048);
        let mut resampler = SincResampler::new(48_000, 48_000, 2)?;
        assert!(resampler.is_passthrough());
        let (out, out_frames) = resampler.resample_all_planar(&input, 2048)?;
        assert_eq!(out_frames, 2048);
        assert_eq!(out, input);
        Ok(())
    }
}
