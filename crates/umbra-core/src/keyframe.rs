//! Keyframe curves (`SPEC_STAGE_PAGE.md` §11 — Graph Editor).
//!
//! A curve is a sorted list of keys. Between two keys the segment is either
//! held (`Constant`), `Linear`, or a 2D cubic Bezier in (time, value) space
//! whose handles are stored relative to their key, exactly like After Effects'
//! value graph and Resolve Fusion's spline editor. The speed graph is the
//! analytic derivative `dv/dt` of the same data — it is never stored separately.

use crate::ids::CurveId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Interp {
    /// Hold value until the next key.
    Constant,
    Linear,
    #[default]
    Bezier,
}

/// Handle offset relative to its key: `dt` in frames (>= 0 for out, <= 0 for in), `dv` in value units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Handle {
    pub dt: f64,
    pub dv: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Time in timeline frames (fractional allowed for sub-frame keys).
    pub t: f64,
    pub v: f64,
    /// Interpolation of the segment that *starts* at this key.
    pub interp: Interp,
    pub in_handle: Handle,
    pub out_handle: Handle,
    /// Broken tangents (in/out edited independently).
    pub broken: bool,
}

impl Key {
    /// Key with "auto-flat" (ease) handles of one third of a frame span; the
    /// Graph Editor recomputes handles on insert (`auto_tangents`).
    #[must_use]
    pub fn new(t: f64, v: f64) -> Self {
        Self {
            t,
            v,
            interp: Interp::Bezier,
            in_handle: Handle::default(),
            out_handle: Handle::default(),
            broken: false,
        }
    }
}

/// Extrapolation outside the keyed range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Extrapolation {
    #[default]
    Hold,
    Linear,
    Cycle,
    PingPong,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub id: CurveId,
    pub name: String,
    pub keys: Vec<Key>,
    pub pre: Extrapolation,
    pub post: Extrapolation,
    /// Optional expression/driver source (Rhai). When present it is evaluated
    /// *after* the keyed value and receives it as `value` (`SPEC_STAGE_PAGE.md` §11).
    pub expression: Option<String>,
}

impl Curve {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: CurveId::new(),
            name: name.into(),
            keys: Vec::new(),
            pre: Extrapolation::Hold,
            post: Extrapolation::Hold,
            expression: None,
        }
    }

    /// Insert or replace a key at `key.t`, keeping keys sorted.
    pub fn set_key(&mut self, key: Key) {
        match self.keys.binary_search_by(|k| k.t.total_cmp(&key.t)) {
            Ok(i) => self.keys[i] = key,
            Err(i) => self.keys.insert(i, key),
        }
    }

    /// Catmull-Rom-like "auto ease" tangents (flat at extrema), handles at 1/3 span.
    pub fn auto_tangents(&mut self) {
        let n = self.keys.len();
        for i in 0..n {
            let prev = if i > 0 { Some(self.keys[i - 1]) } else { None };
            let next = self.keys.get(i + 1).copied();
            let k = self.keys[i];
            if k.broken {
                continue;
            }
            let slope = match (prev, next) {
                (Some(p), Some(nx)) => {
                    let extremum = (k.v - p.v) * (nx.v - k.v) <= 0.0;
                    if extremum { 0.0 } else { (nx.v - p.v) / (nx.t - p.t) }
                }
                _ => 0.0,
            };
            let in_dt = prev.map_or(0.0, |p| (k.t - p.t) / 3.0);
            let out_dt = next.map_or(0.0, |nx| (nx.t - k.t) / 3.0);
            self.keys[i].in_handle = Handle { dt: -in_dt, dv: -slope * in_dt };
            self.keys[i].out_handle = Handle { dt: out_dt, dv: slope * out_dt };
        }
    }

    /// Evaluate the curve at time `t` (frames).
    #[must_use]
    pub fn eval(&self, t: f64) -> f64 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 0.0;
        };
        if self.keys.len() == 1 {
            return first.v;
        }
        let span = last.t - first.t;
        if t < first.t {
            return match self.pre {
                Extrapolation::Hold => first.v,
                Extrapolation::Linear => first.v + (t - first.t) * self.slope_at_index(0),
                Extrapolation::Cycle => self.eval(first.t + (t - first.t).rem_euclid(span)),
                Extrapolation::PingPong => self.eval(ping_pong(t, first.t, span)),
            };
        }
        if t > last.t {
            return match self.post {
                Extrapolation::Hold => last.v,
                Extrapolation::Linear => {
                    last.v + (t - last.t) * self.slope_at_index(self.keys.len() - 1)
                }
                Extrapolation::Cycle => self.eval(first.t + (t - first.t).rem_euclid(span)),
                Extrapolation::PingPong => self.eval(ping_pong(t, first.t, span)),
            };
        }
        let i = self.keys.partition_point(|k| k.t <= t).saturating_sub(1).min(self.keys.len() - 2);
        eval_segment(&self.keys[i], &self.keys[i + 1], t)
    }

    /// Speed graph value: `dv/dt` (value units per frame), central difference.
    #[must_use]
    pub fn speed(&self, t: f64) -> f64 {
        const H: f64 = 1.0e-3;
        (self.eval(t + H) - self.eval(t - H)) / (2.0 * H)
    }

    /// Serialize this curve to pretty RON (used by Graph Editor scripting & tests).
    pub fn to_ron_pretty(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())
    }

    fn slope_at_index(&self, i: usize) -> f64 {
        let k = self.keys[i];
        if i == 0 {
            if k.out_handle.dt.abs() > f64::EPSILON {
                k.out_handle.dv / k.out_handle.dt
            } else {
                0.0
            }
        } else if k.in_handle.dt.abs() > f64::EPSILON {
            k.in_handle.dv / k.in_handle.dt
        } else {
            0.0
        }
    }
}

fn ping_pong(t: f64, start: f64, span: f64) -> f64 {
    let m = (t - start).rem_euclid(2.0 * span);
    if m <= span { start + m } else { start + 2.0 * span - m }
}

/// Evaluate one segment. Bezier: P0=(t0,v0), P1=P0+out, P2=P3+in, P3=(t1,v1).
/// Solve x(u)=t by Newton with bisection fallback (x is monotone because handle
/// dt are clamped to the segment span), then return y(u).
fn eval_segment(a: &Key, b: &Key, t: f64) -> f64 {
    match a.interp {
        Interp::Constant => a.v,
        Interp::Linear => {
            let span = b.t - a.t;
            if span <= 0.0 { b.v } else { a.v + (b.v - a.v) * ((t - a.t) / span) }
        }
        Interp::Bezier => {
            let span = (b.t - a.t).max(f64::EPSILON);
            let x0 = a.t;
            let x1 = a.t + a.out_handle.dt.clamp(0.0, span);
            let x2 = b.t + b.in_handle.dt.clamp(-span, 0.0);
            let x3 = b.t;
            let y0 = a.v;
            let y1 = a.v + a.out_handle.dv;
            let y2 = b.v + b.in_handle.dv;
            let y3 = b.v;
            let u = solve_bezier_x(x0, x1, x2, x3, t);
            cubic(y0, y1, y2, y3, u)
        }
    }
}

fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, u: f64) -> f64 {
    let iu = 1.0 - u;
    iu * iu * iu * p0 + 3.0 * iu * iu * u * p1 + 3.0 * iu * u * u * p2 + u * u * u * p3
}

fn cubic_d(p0: f64, p1: f64, p2: f64, p3: f64, u: f64) -> f64 {
    let iu = 1.0 - u;
    3.0 * iu * iu * (p1 - p0) + 6.0 * iu * u * (p2 - p1) + 3.0 * u * u * (p3 - p2)
}

fn solve_bezier_x(x0: f64, x1: f64, x2: f64, x3: f64, x: f64) -> f64 {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    let mut u = if (x3 - x0).abs() > f64::EPSILON { (x - x0) / (x3 - x0) } else { 0.0 };
    for _ in 0..32 {
        let fx = cubic(x0, x1, x2, x3, u) - x;
        if fx.abs() < 1.0e-10 {
            return u;
        }
        if fx > 0.0 {
            hi = u
        } else {
            lo = u
        }
        let d = cubic_d(x0, x1, x2, x3, u);
        let next = if d.abs() > 1.0e-12 { u - fx / d } else { f64::NAN };
        u = if next.is_finite() && next > lo && next < hi { next } else { 0.5 * (lo + hi) };
    }
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(keys: &[(f64, f64, Interp)]) -> Curve {
        let mut c = Curve::new("c");
        for &(t, v, i) in keys {
            let mut k = Key::new(t, v);
            k.interp = i;
            c.set_key(k);
        }
        c
    }

    #[test]
    fn linear_and_constant() {
        let c = curve(&[
            (0.0, 0.0, Interp::Linear),
            (10.0, 100.0, Interp::Constant),
            (20.0, 0.0, Interp::Linear),
        ]);
        assert!((c.eval(5.0) - 50.0).abs() < 1e-9);
        assert!((c.eval(15.0) - 100.0).abs() < 1e-9);
        assert!((c.eval(-5.0) - 0.0).abs() < 1e-9);
        assert!((c.eval(25.0) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn bezier_with_linear_handles_equals_linear() {
        let mut c = curve(&[(0.0, 0.0, Interp::Bezier), (30.0, 90.0, Interp::Bezier)]);
        c.keys[0].out_handle = Handle { dt: 10.0, dv: 30.0 };
        c.keys[1].in_handle = Handle { dt: -10.0, dv: -30.0 };
        for i in 0..=30 {
            let t = f64::from(i);
            assert!((c.eval(t) - 3.0 * t).abs() < 1e-6, "t={t}");
        }
        assert!((c.speed(15.0) - 3.0).abs() < 1e-3);
    }

    #[test]
    fn auto_tangents_are_flat_at_extrema_and_hit_keys() {
        let mut c = curve(&[
            (0.0, 0.0, Interp::Bezier),
            (10.0, 1.0, Interp::Bezier),
            (20.0, 0.0, Interp::Bezier),
        ]);
        c.auto_tangents();
        assert!(c.keys[1].out_handle.dv.abs() < 1e-12);
        assert!((c.eval(10.0) - 1.0).abs() < 1e-9);
        assert!(c.eval(5.0) > 0.0 && c.eval(5.0) < 1.0);
    }

    #[test]
    fn cycle_extrapolation() {
        let mut c = curve(&[(0.0, 0.0, Interp::Linear), (10.0, 10.0, Interp::Linear)]);
        c.post = Extrapolation::Cycle;
        assert!((c.eval(15.0) - 5.0).abs() < 1e-9);
    }
}
