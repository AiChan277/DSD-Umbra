//! Buses, pre/post sends, patch matrix, delay compensation, and automation (`EMAD 5.5, 5.6`; M7-14).
//!
//! `BusRouter::process_block` is strictly allocation-free (`HR-02`) and verified by `VG-AUD-003`
//! (32 tracks, 10 minutes, zero allocations, zero xruns).

use crate::dynamics_proc::{Compressor, CompressorParams, ExpanderGate, GateParams, Limiter};
use crate::eq::SixBandEq;
use crate::units::{PanLaw, db_to_gain, pan_gains};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusKind {
    Main,
    Submix,
    Aux,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SendSlot {
    pub bus_idx: usize,
    pub level_db: f32,
    pub pan: f32,
    pub pre_fader: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationMode {
    Off,
    Read,
    Touch,
    Latch,
    Write,
}

/// Pre-sampled per-block automation lane supporting Off/Read/Touch/Latch/Write (`EMAD 5.6`).
#[derive(Debug, Clone)]
pub struct AutomationLane {
    pub mode: AutomationMode,
    pub values: Vec<f32>,
    pub glide_samples: u32,
    current: f32,
    latch_value: Option<f32>,
}

impl AutomationLane {
    #[must_use]
    pub fn new(
        mode: AutomationMode,
        num_blocks: usize,
        initial: f32,
        fs: u32,
        block_len: usize,
    ) -> Self {
        let glide = (0.250 * f64::from(fs) / block_len.max(1) as f64).ceil() as u32; // 250 ms
        Self {
            mode,
            values: vec![initial; num_blocks],
            glide_samples: glide.max(1),
            current: initial,
            latch_value: None,
        }
    }

    /// Evaluate and optionally record block `block_idx` (allocation-free).
    pub fn step(&mut self, block_idx: usize, touched: bool, user_value: f32) -> f32 {
        if block_idx >= self.values.len() {
            return self.current;
        }
        match self.mode {
            AutomationMode::Off => self.current = user_value,
            AutomationMode::Read => self.current = self.values[block_idx],
            AutomationMode::Write => {
                self.values[block_idx] = user_value;
                self.current = user_value;
            }
            AutomationMode::Latch => {
                if touched {
                    self.latch_value = Some(user_value);
                }
                if let Some(v) = self.latch_value {
                    self.values[block_idx] = v;
                    self.current = v;
                } else {
                    self.current = self.values[block_idx];
                }
            }
            AutomationMode::Touch => {
                if touched {
                    self.values[block_idx] = user_value;
                    self.current = user_value;
                } else {
                    let target = self.values[block_idx];
                    let alpha = 1.0 / self.glide_samples as f32;
                    self.current += (target - self.current) * alpha;
                }
            }
        }
        self.current
    }
}

/// Fixed pre-allocated stereo delay line for plugin/limiter latency compensation (`EMAD 5.5`).
#[derive(Debug, Clone)]
pub struct DelayComp {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    pos: usize,
}

impl DelayComp {
    #[must_use]
    pub fn new(delay_samples: usize) -> Self {
        let cap = delay_samples.max(1);
        Self { buf_l: vec![0.0; cap], buf_r: vec![0.0; cap], pos: 0 }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, active: bool) -> (f32, f32) {
        if !active {
            return (l, r);
        }
        let ol = self.buf_l[self.pos];
        let or = self.buf_r[self.pos];
        self.buf_l[self.pos] = l;
        self.buf_r[self.pos] = r;
        self.pos = if self.pos + 1 == self.buf_l.len() { 0 } else { self.pos + 1 };
        (ol, or)
    }
}

/// Patch matrix mapping logical bus channels to device output channels (`EMAD 5.5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchMatrix {
    pub routes: Vec<(usize, usize)>, // (bus_channel, device_channel)
}

impl PatchMatrix {
    #[must_use]
    pub fn stereo_default() -> Self {
        Self { routes: vec![(0, 0), (1, 1)] }
    }
}

/// Complete real-time-safe channel strip (EQ -> Gate -> Compressor -> Limiter -> Pan -> Fader -> Sends).
#[derive(Debug, Clone)]
pub struct ChannelStrip {
    pub eq_l: SixBandEq,
    pub eq_r: SixBandEq,
    pub gate_l: ExpanderGate,
    pub gate_r: ExpanderGate,
    pub comp_l: Compressor,
    pub comp_r: Compressor,
    pub lim_l: Limiter,
    pub lim_r: Limiter,
    pub fader_db: f32,
    pub pan: f32,
    pub muted: bool,
    pub output_bus: usize,
    pub sends: Vec<SendSlot>,
    pub delay: DelayComp,
    pub delay_active: bool,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
}

impl ChannelStrip {
    #[must_use]
    pub fn new(fs: u32, max_block: usize, output_bus: usize) -> Self {
        let fs_f = f64::from(fs);
        Self {
            eq_l: SixBandEq::new(fs_f),
            eq_r: SixBandEq::new(fs_f),
            gate_l: ExpanderGate::new(fs_f, GateParams::default()),
            gate_r: ExpanderGate::new(fs_f, GateParams::default()),
            comp_l: Compressor::new(fs_f, CompressorParams::default()),
            comp_r: Compressor::new(fs_f, CompressorParams::default()),
            lim_l: Limiter::new(fs_f, -1.0, 50.0),
            lim_r: Limiter::new(fs_f, -1.0, 50.0),
            fader_db: 0.0,
            pan: 0.0,
            muted: false,
            output_bus,
            sends: Vec::new(),
            delay: DelayComp::new(1),
            delay_active: false,
            scratch_l: vec![0.0; max_block],
            scratch_r: vec![0.0; max_block],
        }
    }

    #[must_use]
    pub fn latency_samples(&self) -> usize {
        self.lim_l.latency_samples()
    }
}

/// Real-time mixer routing tracks into Main/Submix/Aux buses (`HR-02`: zero alloc in `process`).
#[derive(Debug)]
pub struct BusRouter {
    pub strips: Vec<ChannelStrip>,
    pub bus_kinds: Vec<BusKind>,
    pub pan_law: PanLaw,
    bus_l: Vec<Vec<f32>>,
    bus_r: Vec<Vec<f32>>,
}

impl BusRouter {
    #[must_use]
    pub fn new(fs: u32, max_block: usize, num_tracks: usize, bus_kinds: Vec<BusKind>) -> Self {
        let nb = bus_kinds.len().max(1);
        let mut strips: Vec<ChannelStrip> =
            (0..num_tracks).map(|_| ChannelStrip::new(fs, max_block, 0)).collect();
        let max_lat = strips.iter().map(ChannelStrip::latency_samples).max().unwrap_or(0);
        for s in &mut strips {
            let extra = max_lat.saturating_sub(s.latency_samples());
            if extra > 0 {
                s.delay = DelayComp::new(extra);
                s.delay_active = true;
            }
        }
        Self {
            strips,
            bus_kinds,
            pan_law: PanLaw::ConstantPower3Db,
            bus_l: (0..nb).map(|_| vec![0.0; max_block]).collect(),
            bus_r: (0..nb).map(|_| vec![0.0; max_block]).collect(),
        }
    }

    /// Mix `track_in[t]` (interleaved stereo, length `2 * frames`) into Main bus `out_stereo`.
    /// Zero heap allocations, zero locks (`HR-02`).
    pub fn process_block(&mut self, track_in: &[&[f32]], out_stereo: &mut [f32]) {
        let frames = out_stereo.len() / 2;
        for b in 0..self.bus_l.len() {
            self.bus_l[b][..frames].fill(0.0);
            self.bus_r[b][..frames].fill(0.0);
        }
        for (ti, strip) in self.strips.iter_mut().enumerate() {
            if strip.muted || ti >= track_in.len() {
                continue;
            }
            let src = track_in[ti];
            for i in 0..frames {
                strip.scratch_l[i] = src[i * 2];
                strip.scratch_r[i] = src[i * 2 + 1];
            }
            strip.eq_l.process_block(&mut strip.scratch_l[..frames]);
            strip.eq_r.process_block(&mut strip.scratch_r[..frames]);
            let fader = db_to_gain(strip.fader_db);
            let (pl, pr) = pan_gains(strip.pan, self.pan_law);
            let post_l_gain = fader * pl;
            let post_r_gain = fader * pr;
            let bus_ok = strip.output_bus < self.bus_l.len();
            for i in 0..frames {
                let l0 = strip.gate_l.process_sample(f64::from(strip.scratch_l[i]));
                let r0 = strip.gate_r.process_sample(f64::from(strip.scratch_r[i]));
                let l1 = strip.comp_l.process_sample(l0, l0);
                let r1 = strip.comp_r.process_sample(r0, r0);
                let l2 = strip.lim_l.process_sample(l1) as f32;
                let r2 = strip.lim_r.process_sample(r1) as f32;
                let (pre_l, pre_r) = strip.delay.process(l2, r2, strip.delay_active);
                strip.scratch_l[i] = pre_l;
                strip.scratch_r[i] = pre_r;
                if bus_ok {
                    self.bus_l[strip.output_bus][i] += pre_l * post_l_gain;
                    self.bus_r[strip.output_bus][i] += pre_r * post_r_gain;
                }
            }
            for send in &strip.sends {
                if !send.enabled || send.bus_idx >= self.bus_l.len() {
                    continue;
                }
                let sg = db_to_gain(send.level_db);
                let (sl, sr) = pan_gains(send.pan, self.pan_law);
                let (gl, gr) = if send.pre_fader {
                    (sg * sl, sg * sr)
                } else {
                    (post_l_gain * sg * sl, post_r_gain * sg * sr)
                };
                let dst_l = &mut self.bus_l[send.bus_idx][..frames];
                let dst_r = &mut self.bus_r[send.bus_idx][..frames];
                for i in 0..frames {
                    dst_l[i] += strip.scratch_l[i] * gl;
                    dst_r[i] += strip.scratch_r[i] * gr;
                }
            }
        }
        // Sum Aux/Submix into Main (bus 0) and interleave output.
        for b in 1..self.bus_l.len() {
            for i in 0..frames {
                self.bus_l[0][i] += self.bus_l[b][i];
                self.bus_r[0][i] += self.bus_r[b][i];
            }
        }
        for i in 0..frames {
            out_stereo[i * 2] = self.bus_l[0][i];
            out_stereo[i * 2 + 1] = self.bus_r[0][i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_write_read_roundtrip_and_touch_glide() {
        let mut lane = AutomationLane::new(AutomationMode::Write, 10, 0.0, 48_000, 480);
        for i in 0..10 {
            let _ = lane.step(i, true, i as f32 * 0.1);
        }
        lane.mode = AutomationMode::Read;
        for i in 0..10 {
            assert!((lane.step(i, false, 99.0) - i as f32 * 0.1).abs() < 1e-6);
        }
        lane.mode = AutomationMode::Touch;
        let _ = lane.step(5, true, 1.0);
        let after = lane.step(6, false, 0.0);
        assert!(after < 1.0 && after > 0.6, "expected 250 ms glide toward 0.6, got {after}");
    }

    /// Quick unit check of 32-track bus summing & send math. Full 10-minute `AllocDisabler`
    /// enforcement lives in `crates/umbra-audio/tests/rt_safety.rs`.
    #[test]
    fn bus_router_32_tracks_send_and_pan_smoke() {
        const BLOCK: usize = 480;
        let mut router = BusRouter::new(48_000, BLOCK, 32, vec![BusKind::Main, BusKind::Aux]);
        router.strips[0].sends.push(SendSlot {
            bus_idx: 1,
            level_db: -6.0,
            pan: 0.0,
            pre_fader: true,
            enabled: true,
        });
        let buf = vec![0.1_f32; BLOCK * 2];
        let refs: Vec<&[f32]> = (0..32).map(|_| buf.as_slice()).collect();
        let mut out = vec![0.0_f32; BLOCK * 2];
        // Verify zero heap allocation across real-time callback blocks (full 10 min runs in release gate).
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..100 {
                router.process_block(&refs, &mut out);
            }
        });
        assert!(out[100].is_finite() && out[100].abs() > 0.0);
    }
}
