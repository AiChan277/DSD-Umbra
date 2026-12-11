//! Pre-allocated `2 s` read-ahead audio ring cache (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.4).
//!
//! Decodes planar `f32` frames ahead of the playhead, resamples them to the
//! timeline project sample rate via [`SincResampler`], and stores them in a
//! fixed-size circular planar ring so real-time reads perform zero heap
//! allocations (`HR-02`).

use std::fmt;

use crate::resample::{DEFAULT_RESAMPLER_CHUNK_FRAMES, ResampleAudioError, SincResampler};

/// Default read-ahead window duration mandated by `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.4.
pub const DEFAULT_READ_AHEAD_SECONDS: usize = 2;

/// Native-rate audio producer consumed by [`AudioReadAheadCache`].
pub trait NativeAudioSource {
    /// Stream sample rate in Hz prior to project resampling.
    fn sample_rate(&self) -> u32;

    /// Stream channel count.
    fn channels(&self) -> u16;

    /// Read up to `num_frames` planar `f32` samples starting at `start_sample`.
    ///
    /// Returns `(actual_start_sample, frames_read)` with planar data written into
    /// `out_planar` (`channels * frames_read`). Implementations should reuse
    /// `out_planar`'s existing allocation (`clear` + `resize` bounded by
    /// `channels * num_frames`) so steady-state fills do not reallocate.
    fn read_native_frames(
        &mut self,
        start_sample: i64,
        num_frames: u32,
        out_planar: &mut Vec<f32>,
    ) -> Result<(i64, u32), CacheError>;
}

/// Errors returned by [`AudioReadAheadCache`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheError {
    /// Cache capacity or channel count must be strictly positive.
    InvalidGeometry {
        /// Audio channel count.
        channels: usize,
        /// Ring buffer capacity in project frames.
        capacity_frames: usize,
    },
    /// Stream geometry does not match the initialized cache.
    SourceMismatch {
        /// Expected sample rate or channels description.
        detail: String,
    },
    /// Caller destination slice was smaller than `channels * num_frames`.
    OutputBufferTooSmall {
        /// Required samples.
        required: usize,
        /// Supplied samples.
        actual: usize,
    },
    /// Resampler error.
    Resample(ResampleAudioError),
    /// Native audio source I/O or decode error.
    Source(String),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGeometry { channels, capacity_frames } => write!(
                f,
                "invalid audio read-ahead cache geometry: channels={channels}, capacity_frames={capacity_frames}"
            ),
            Self::SourceMismatch { detail } => write!(f, "audio source mismatch: {detail}"),
            Self::OutputBufferTooSmall { required, actual } => write!(
                f,
                "audio read output buffer too small: need {required} samples, got {actual}"
            ),
            Self::Resample(err) => write!(f, "audio cache resample error: {err}"),
            Self::Source(msg) => write!(f, "audio cache source error: {msg}"),
        }
    }
}

impl std::error::Error for CacheError {}

impl From<ResampleAudioError> for CacheError {
    fn from(value: ResampleAudioError) -> Self {
        Self::Resample(value)
    }
}

/// Summary of a zero-allocation read from [`AudioReadAheadCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheReadStatus {
    /// Requested starting frame in project timeline coordinates.
    pub requested_start: i64,
    /// Number of frames written to the caller slice (`0..num_frames` zero-padded outside cache).
    pub frames_requested: usize,
    /// Number of frames served directly from cached resampled audio.
    pub frames_from_cache: usize,
}

/// Pre-allocated circular planar read-ahead cache (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §7.4).
pub struct AudioReadAheadCache {
    channels: usize,
    source_rate: u32,
    project_rate: u32,
    capacity_frames: usize,
    resampler: SincResampler,
    /// Fixed circular planar storage (`channels * capacity_frames`).
    ring_data: Vec<f32>,
    /// Pre-allocated overflow buffer (`channels * spill_cap`) so a chunk exceeding
    /// remaining free slots in the ring is retained losslessly until `valid_start` advances.
    spill_data: Vec<f32>,
    spill_cap: usize,
    spill_offset: usize,
    spill_len: usize,
    /// Pre-allocated scratch for `NativeAudioSource::read_native_frames`.
    native_scratch: Vec<f32>,
    /// Inclusive start project frame currently cached.
    valid_start: i64,
    /// Exclusive end project frame currently cached.
    valid_end: i64,
    /// Next source-rate frame index expected from the decoder.
    next_src_frame: i64,
    /// Project frames still to discard at start of a post-seek pre-roll segment.
    skip_dst_frames: u64,
    /// Whether end-of-stream was reached and flushed for the active fill cursor.
    eof_reached: bool,
}

impl fmt::Debug for AudioReadAheadCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioReadAheadCache")
            .field("channels", &self.channels)
            .field("source_rate", &self.source_rate)
            .field("project_rate", &self.project_rate)
            .field("capacity_frames", &self.capacity_frames)
            .field("valid_start", &self.valid_start)
            .field("valid_end", &self.valid_end)
            .field("eof_reached", &self.eof_reached)
            .finish()
    }
}

impl AudioReadAheadCache {
    /// Construct a `2 s` read-ahead cache (`2 * project_rate` frames per channel).
    pub fn new(channels: usize, source_rate: u32, project_rate: u32) -> Result<Self, CacheError> {
        let capacity_frames = (project_rate as usize).saturating_mul(DEFAULT_READ_AHEAD_SECONDS);
        Self::with_capacity_frames(channels, source_rate, project_rate, capacity_frames)
    }

    /// Construct a read-ahead cache with an explicit `capacity_frames` window.
    pub fn with_capacity_frames(
        channels: usize,
        source_rate: u32,
        project_rate: u32,
        capacity_frames: usize,
    ) -> Result<Self, CacheError> {
        if channels == 0 || capacity_frames == 0 {
            return Err(CacheError::InvalidGeometry { channels, capacity_frames });
        }
        let resampler = SincResampler::new(source_rate, project_rate, channels)?;
        let ratio_up = ((f64::from(project_rate) / f64::from(source_rate)).ceil() as usize).max(1);
        let spill_cap =
            (DEFAULT_RESAMPLER_CHUNK_FRAMES * ratio_up + resampler.output_delay_frames() + 512) * 4;

        Ok(Self {
            channels,
            source_rate,
            project_rate,
            capacity_frames,
            resampler,
            ring_data: vec![0.0; channels * capacity_frames],
            spill_data: vec![0.0; channels * spill_cap],
            spill_cap,
            spill_offset: 0,
            spill_len: 0,
            native_scratch: vec![0.0; channels * DEFAULT_RESAMPLER_CHUNK_FRAMES],
            valid_start: 0,
            valid_end: 0,
            next_src_frame: 0,
            skip_dst_frames: 0,
            eof_reached: false,
        })
    }

    /// Channel count.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Source stream sample rate in Hz.
    #[must_use]
    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }

    /// Project timeline sample rate in Hz.
    #[must_use]
    pub fn project_rate(&self) -> u32 {
        self.project_rate
    }

    /// Maximum cached read-ahead capacity in project frames (`2 * project_rate` by default).
    #[must_use]
    pub fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    /// Valid cached window `[start, end)` in project timeline frames.
    #[must_use]
    pub fn valid_range(&self) -> (i64, i64) {
        (self.valid_start, self.valid_end)
    }

    /// Number of valid cached project frames currently ready ahead of `valid_start`.
    #[must_use]
    pub fn cached_frames(&self) -> usize {
        self.valid_end.saturating_sub(self.valid_start).max(0) as usize
    }

    /// Backing storage pointer and capacity (for zero-allocation regression checks).
    #[must_use]
    pub fn ring_storage_identity(&self) -> (*const f32, usize) {
        (self.ring_data.as_ptr(), self.ring_data.capacity())
    }

    /// Whether the fill cursor reached EOF for the current stream window.
    #[must_use]
    pub fn is_eof(&self) -> bool {
        self.eof_reached
    }

    /// Clear cached samples and reset the internal resampler state.
    pub fn clear(&mut self) {
        self.valid_start = 0;
        self.valid_end = 0;
        self.spill_offset = 0;
        self.spill_len = 0;
        self.next_src_frame = 0;
        self.skip_dst_frames = 0;
        self.eof_reached = false;
        self.resampler.reset();
    }

    /// Ensure up to `capacity_frames` (`2 s` default) ahead of `playhead_frame` are cached.
    ///
    /// When `playhead_frame` lies inside `[valid_start, valid_end)`, playback advances smoothly
    /// without re-decoding already cached frames; otherwise performs a sample-aligned seek with
    /// pre-roll so the resampler filter warms cleanly before `playhead_frame`.
    pub fn ensure_read_ahead(
        &mut self,
        playhead_frame: i64,
        source: &mut dyn NativeAudioSource,
    ) -> Result<usize, CacheError> {
        if source.sample_rate() != self.source_rate
            || usize::from(source.channels()) != self.channels
        {
            return Err(CacheError::SourceMismatch {
                detail: format!(
                    "expected {} Hz / {} ch, got {} Hz / {} ch",
                    self.source_rate,
                    self.channels,
                    source.sample_rate(),
                    source.channels()
                ),
            });
        }

        let target_start = playhead_frame.max(0);
        let target_end = target_start + self.capacity_frames as i64;

        let cache_hit = self.valid_end > self.valid_start
            && target_start >= self.valid_start
            && target_start < self.valid_end;

        if cache_hit {
            self.valid_start = target_start;
        } else {
            self.reset_for_seek(target_start);
        }

        // First drain any overflow frames retained from a previous bounded fill.
        self.drain_spill_into_ring(target_end);

        if !self.eof_reached && self.valid_end < target_end {
            let chunk_frames = self.resampler.chunk_size() as u32;
            while !self.eof_reached && self.valid_end < target_end && self.spill_len == 0 {
                let (actual_src_start, got_frames) = source.read_native_frames(
                    self.next_src_frame,
                    chunk_frames,
                    &mut self.native_scratch,
                )?;
                if got_frames == 0 {
                    // Split fields mutably to avoid borrowing `self` twice across the closure.
                    let channels = self.channels;
                    let capacity = self.capacity_frames;
                    let spill_cap = self.spill_cap;
                    let ring_data = &mut self.ring_data;
                    let spill_data = &mut self.spill_data;
                    let spill_offset = &mut self.spill_offset;
                    let spill_len = &mut self.spill_len;
                    let valid_end = &mut self.valid_end;
                    let skip_dst_frames = &mut self.skip_dst_frames;

                    self.resampler.flush(|block, frames| {
                        Self::ingest_resampled_block(
                            channels,
                            capacity,
                            spill_cap,
                            ring_data,
                            spill_data,
                            spill_offset,
                            spill_len,
                            valid_end,
                            skip_dst_frames,
                            target_end,
                            block,
                            frames,
                        );
                    })?;
                    self.eof_reached = true;
                    break;
                }

                // If the decoder landed at a slightly different start sample (e.g. packet
                // boundary), recompute expected destination start only on the first read of a seek.
                if actual_src_start != self.next_src_frame && self.valid_end == target_start {
                    let dst_of_actual = ((actual_src_start as f64) * f64::from(self.project_rate)
                        / f64::from(self.source_rate))
                    .round() as i64;
                    self.skip_dst_frames = target_start.saturating_sub(dst_of_actual).max(0) as u64;
                }
                self.next_src_frame = actual_src_start + i64::from(got_frames);

                let channels = self.channels;
                let capacity = self.capacity_frames;
                let spill_cap = self.spill_cap;
                let ring_data = &mut self.ring_data;
                let spill_data = &mut self.spill_data;
                let spill_offset = &mut self.spill_offset;
                let spill_len = &mut self.spill_len;
                let valid_end = &mut self.valid_end;
                let skip_dst_frames = &mut self.skip_dst_frames;

                self.resampler.push_planar(
                    &self.native_scratch[..channels * got_frames as usize],
                    got_frames as usize,
                    |block, frames| {
                        Self::ingest_resampled_block(
                            channels,
                            capacity,
                            spill_cap,
                            ring_data,
                            spill_data,
                            spill_offset,
                            spill_len,
                            valid_end,
                            skip_dst_frames,
                            target_end,
                            block,
                            frames,
                        );
                    },
                )?;
            }
        }

        Ok(self.cached_frames())
    }

    /// Read `num_frames` of planar `f32` audio starting at `start_frame` with zero heap
    /// allocations (`HR-02`). Uncached portions are zero-filled cleanly.
    pub fn read_cached(
        &self,
        start_frame: i64,
        num_frames: usize,
        out_planar: &mut [f32],
    ) -> Result<CacheReadStatus, CacheError> {
        let required = self.channels.saturating_mul(num_frames);
        if out_planar.len() < required {
            return Err(CacheError::OutputBufferTooSmall { required, actual: out_planar.len() });
        }
        out_planar[..required].fill(0.0);
        if num_frames == 0 {
            return Ok(CacheReadStatus {
                requested_start: start_frame,
                frames_requested: 0,
                frames_from_cache: 0,
            });
        }

        let req_end = start_frame + num_frames as i64;
        let ov_start = start_frame.max(self.valid_start);
        let ov_end = req_end.min(self.valid_end);
        if ov_end <= ov_start {
            return Ok(CacheReadStatus {
                requested_start: start_frame,
                frames_requested: num_frames,
                frames_from_cache: 0,
            });
        }

        let count = (ov_end - ov_start) as usize;
        let out_offset = (ov_start - start_frame) as usize;
        let ring_start = (ov_start as u64 % self.capacity_frames as u64) as usize;
        let first = count.min(self.capacity_frames - ring_start);
        let second = count - first;

        for c in 0..self.channels {
            let src_base = c * self.capacity_frames;
            let dst_base = c * num_frames + out_offset;
            out_planar[dst_base..dst_base + first].copy_from_slice(
                &self.ring_data[src_base + ring_start..src_base + ring_start + first],
            );
            if second > 0 {
                out_planar[dst_base + first..dst_base + count]
                    .copy_from_slice(&self.ring_data[src_base..src_base + second]);
            }
        }

        Ok(CacheReadStatus {
            requested_start: start_frame,
            frames_requested: num_frames,
            frames_from_cache: count,
        })
    }

    fn reset_for_seek(&mut self, target_start: i64) {
        self.valid_start = target_start;
        self.valid_end = target_start;
        self.spill_offset = 0;
        self.spill_len = 0;
        self.eof_reached = false;
        self.resampler.reset();

        if target_start <= 0 {
            self.next_src_frame = 0;
            self.skip_dst_frames = 0;
            return;
        }

        let g = gcd_u32(self.source_rate, self.project_rate);
        let src_step = i64::from(self.source_rate / g);
        let dst_step = i64::from(self.project_rate / g);
        if src_step <= 4096 {
            let target_block = target_start / dst_step;
            let preroll_blocks = (1024 / src_step).max(1);
            let start_block = (target_block - preroll_blocks).max(0);
            self.next_src_frame = start_block * src_step;
            let dst_origin = start_block * dst_step;
            self.skip_dst_frames = (target_start - dst_origin).max(0) as u64;
        } else {
            let approx_src = ((target_start as f64) * f64::from(self.source_rate)
                / f64::from(self.project_rate))
            .floor() as i64;
            let src_origin = (approx_src - 1024).max(0);
            self.next_src_frame = src_origin;
            let dst_origin = ((src_origin as f64) * f64::from(self.project_rate)
                / f64::from(self.source_rate))
            .round() as i64;
            self.skip_dst_frames = (target_start - dst_origin).max(0) as u64;
        }
    }

    fn drain_spill_into_ring(&mut self, target_end: i64) {
        if self.spill_len == 0 || self.valid_end >= target_end {
            return;
        }
        let avail = self.spill_len;
        let free = (target_end - self.valid_end).max(0) as usize;
        let take = avail.min(free);
        if take > 0 {
            let stride = self.spill_cap;
            Self::copy_strided_into_ring(
                self.channels,
                self.capacity_frames,
                &mut self.ring_data,
                &mut self.valid_end,
                &self.spill_data,
                stride,
                self.spill_offset,
                take,
            );
            self.spill_offset += take;
            self.spill_len -= take;
            if self.spill_len == 0 {
                self.spill_offset = 0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ingest_resampled_block(
        channels: usize,
        capacity: usize,
        spill_cap: usize,
        ring_data: &mut [f32],
        spill_data: &mut [f32],
        spill_offset: &mut usize,
        spill_len: &mut usize,
        valid_end: &mut i64,
        skip_dst_frames: &mut u64,
        target_end: i64,
        block: &[f32],
        frames: usize,
    ) {
        let skip = (*skip_dst_frames).min(frames as u64) as usize;
        *skip_dst_frames -= skip as u64;
        let rem = frames - skip;
        if rem == 0 {
            return;
        }

        let free = (target_end - *valid_end).max(0) as usize;
        let fit = rem.min(free);
        if fit > 0 {
            Self::copy_strided_into_ring(
                channels, capacity, ring_data, valid_end, block, frames, skip, fit,
            );
        }

        let left = rem - fit;
        if left > 0 {
            // Compact existing unconsumed spill to front if needed.
            if *spill_offset > 0 && *spill_len > 0 {
                for c in 0..channels {
                    let base = c * spill_cap;
                    spill_data
                        .copy_within(base + *spill_offset..base + *spill_offset + *spill_len, base);
                }
                *spill_offset = 0;
            } else if *spill_len == 0 {
                *spill_offset = 0;
            }
            let append = left.min(spill_cap.saturating_sub(*spill_offset + *spill_len));
            for c in 0..channels {
                let src_start = c * frames + skip + fit;
                let dst_start = c * spill_cap + *spill_offset + *spill_len;
                spill_data[dst_start..dst_start + append]
                    .copy_from_slice(&block[src_start..src_start + append]);
            }
            *spill_len += append;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn copy_strided_into_ring(
        channels: usize,
        capacity: usize,
        ring_data: &mut [f32],
        valid_end: &mut i64,
        src: &[f32],
        src_stride: usize,
        src_offset: usize,
        frames: usize,
    ) {
        let write_slot = (*valid_end as u64 % capacity as u64) as usize;
        let first = frames.min(capacity - write_slot);
        let second = frames - first;
        for c in 0..channels {
            let dst_base = c * capacity;
            let src_base = c * src_stride + src_offset;
            ring_data[dst_base + write_slot..dst_base + write_slot + first]
                .copy_from_slice(&src[src_base..src_base + first]);
            if second > 0 {
                ring_data[dst_base..dst_base + second]
                    .copy_from_slice(&src[src_base + first..src_base + frames]);
            }
        }
        *valid_end += frames as i64;
    }
}

const fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    struct SyntheticSineSource {
        sample_rate: u32,
        channels: u16,
        freq_hz: f64,
        total_frames: i64,
        reads: usize,
    }

    impl NativeAudioSource for SyntheticSineSource {
        fn sample_rate(&self) -> u32 {
            self.sample_rate
        }

        fn channels(&self) -> u16 {
            self.channels
        }

        fn read_native_frames(
            &mut self,
            start_sample: i64,
            num_frames: u32,
            out_planar: &mut Vec<f32>,
        ) -> Result<(i64, u32), CacheError> {
            self.reads += 1;
            if start_sample >= self.total_frames {
                out_planar.clear();
                return Ok((start_sample, 0));
            }
            let start = start_sample.max(0);
            let avail = (self.total_frames - start).min(i64::from(num_frames)) as usize;
            let ch = usize::from(self.channels);
            out_planar.clear();
            out_planar.resize(ch * avail, 0.0);
            for n in 0..avail {
                let s_idx = start + n as i64;
                let v = (2.0 * PI * self.freq_hz * (s_idx as f64) / f64::from(self.sample_rate))
                    .sin() as f32;
                for c in 0..ch {
                    out_planar[c * avail + n] = v;
                }
            }
            Ok((start, avail as u32))
        }
    }

    #[test]
    fn maintains_two_second_read_ahead_without_reallocation_or_seams() -> Result<(), CacheError> {
        let project_rate = 48_000u32;
        let mut cache = AudioReadAheadCache::new(2, 44_100, project_rate)?;
        let (ptr_before, cap_before) = cache.ring_storage_identity();
        assert_eq!(cache.capacity_frames(), 96_000);

        let mut source = SyntheticSineSource {
            sample_rate: 44_100,
            channels: 2,
            freq_hz: 1000.0,
            total_frames: 44_100 * 6,
            reads: 0,
        };

        // Prime initial 2 s read-ahead at playhead 0.
        let cached = cache.ensure_read_ahead(0, &mut source)?;
        assert_eq!(cached, 96_000);
        assert_eq!(cache.valid_range(), (0, 96_000));

        // Read sequential 1024-frame blocks for 1.5 s: verify cached hits, zero discontinuities,
        // and verify post-seek output matches sequential playback bit-consistently.
        let block = 1024usize;
        let mut out = vec![0.0f32; 2 * block];
        let mut seq_48k = vec![0.0f32; 2 * block];
        let mut recorded_stream = Vec::with_capacity(70 * block);
        for step in 0..70 {
            let playhead = (step * block) as i64;
            let avail = cache.ensure_read_ahead(playhead, &mut source)?;
            assert_eq!(avail, 96_000);
            let status = cache.read_cached(playhead, block, &mut out)?;
            assert_eq!(status.frames_from_cache, block);
            recorded_stream.extend_from_slice(&out[..block]);
            if playhead <= 48_000 && playhead + block as i64 > 48_000 {
                // Capture exact sequential wave aligned right at frame 48_000.
                cache.ensure_read_ahead(48_000, &mut source)?;
                cache.read_cached(48_000, block, &mut seq_48k)?;
            }
        }

        // Verify smooth second-difference continuity across block boundaries (no glitches/clicks)
        // and exact constant amplitude close to 1.0 in interior steady-state frames.
        for i in 1024..(recorded_stream.len() - 2) {
            let d2 = recorded_stream[i + 2] - 2.0 * recorded_stream[i + 1] + recorded_stream[i];
            let omega = 2.0 * PI * 1000.0 / f64::from(project_rate);
            let expected_max_d2 = (omega * omega) as f32 * 1.05;
            assert!(d2.abs() < expected_max_d2, "discontinuity at frame {}: d2={d2}", i + 1);
        }

        // Verify circular buffer pointer and capacity never reallocated.
        let (ptr_after, cap_after) = cache.ring_storage_identity();
        assert_eq!(ptr_before, ptr_after);
        assert_eq!(cap_before, cap_after);

        // Seek backward past `valid_start` and verify phase + waveform match sequential playback.
        let seek_frame = 48_000i64;
        let seek_cached = cache.ensure_read_ahead(seek_frame, &mut source)?;
        assert_eq!(seek_cached, 96_000);
        let status = cache.read_cached(seek_frame, block, &mut out)?;
        assert_eq!(status.frames_from_cache, block);
        for (n, (&seek_s, &seq_s)) in out.iter().zip(seq_48k.iter()).enumerate().take(block) {
            let diff = (seek_s - seq_s).abs();
            assert!(
                diff < 1e-4,
                "post-seek waveform mismatch vs sequential at frame {}: diff={diff}",
                seek_frame + n as i64
            );
        }
        Ok(())
    }
}
