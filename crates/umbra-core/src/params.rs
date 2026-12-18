//! Inspector parameters of a clip (EMAD 4.5, 4.7, M3-13): the numeric fields of the Transform,
//! Cropping, Composite, Retime, Audio and Effects sections, their defaults and ranges, keyframes
//! (one [`Curve`] per parameter on the clip, keys in frames from the clip start, linear
//! segments) and the undoable [`ClipEdit`].

use std::borrow::Cow;

use crate::command::Command;
use crate::error::{CoreError, CoreResult};
use crate::ids::{ClipId, TimelineId};
use crate::keyframe::{Curve, Interp, Key};
use crate::project::Project;
use crate::time::Rational;
use crate::timeline::{Clip, ParamValue, Speed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Transform,
    Cropping,
    Composite,
    Retime,
    Audio,
    Effects,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub section: Section,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    /// Drag speed per pixel (Ctrl-drag uses a tenth).
    pub step: f64,
    pub keyframeable: bool,
}

const fn p(
    id: &'static str,
    label: &'static str,
    section: Section,
    default: f64,
    min: f64,
    max: f64,
    step: f64,
) -> ParamSpec {
    ParamSpec { id, label, section, default, min, max, step, keyframeable: true }
}

/// The fixed clip parameters, in Inspector order. Effect parameters are `fx.<index>.<name>`.
pub const CLIP_PARAMS: &[ParamSpec] = &[
    p("zoom_x", "Zoom X", Section::Transform, 1.0, 0.0, 100.0, 0.01),
    p("zoom_y", "Zoom Y", Section::Transform, 1.0, 0.0, 100.0, 0.01),
    p("position_x", "Position X", Section::Transform, 0.0, -100_000.0, 100_000.0, 1.0),
    p("position_y", "Position Y", Section::Transform, 0.0, -100_000.0, 100_000.0, 1.0),
    p("rotation", "Rotation Angle", Section::Transform, 0.0, -36_000.0, 36_000.0, 0.1),
    p("anchor_x", "Anchor Point X", Section::Transform, 0.0, -100_000.0, 100_000.0, 1.0),
    p("anchor_y", "Anchor Point Y", Section::Transform, 0.0, -100_000.0, 100_000.0, 1.0),
    p("crop_left", "Crop Left", Section::Cropping, 0.0, 0.0, 100_000.0, 1.0),
    p("crop_right", "Crop Right", Section::Cropping, 0.0, 0.0, 100_000.0, 1.0),
    p("crop_top", "Crop Top", Section::Cropping, 0.0, 0.0, 100_000.0, 1.0),
    p("crop_bottom", "Crop Bottom", Section::Cropping, 0.0, 0.0, 100_000.0, 1.0),
    p("crop_softness", "Softness", Section::Cropping, 0.0, 0.0, 1000.0, 0.1),
    p("opacity", "Opacity", Section::Composite, 100.0, 0.0, 100.0, 0.5),
    // Speed ramps are retime curves (M3-15), so the constant speed is not keyframed.
    ParamSpec {
        keyframeable: false,
        ..p("speed", "Speed", Section::Retime, 100.0, -10_000.0, 10_000.0, 1.0)
    },
    p("volume", "Volume", Section::Audio, 0.0, -100.0, 30.0, 0.1),
];

/// Spec of a fixed parameter.
#[must_use]
pub fn spec(id: &str) -> Option<&'static ParamSpec> {
    CLIP_PARAMS.iter().find(|s| s.id == id)
}

fn fx_param(id: &str) -> Option<(usize, &str)> {
    let rest = id.strip_prefix("fx.")?;
    let (i, name) = rest.split_once('.')?;
    Some((i.parse().ok()?, name))
}

/// Static (unanimated) value of a parameter.
#[must_use]
pub fn get(c: &Clip, id: &str) -> Option<f64> {
    let t = &c.transform;
    Some(match id {
        "zoom_x" => f64::from(t.scale[0]),
        "zoom_y" => f64::from(t.scale[1]),
        "position_x" => f64::from(t.position[0]),
        "position_y" => f64::from(t.position[1]),
        "rotation" => f64::from(t.rotation_deg),
        "anchor_x" => f64::from(t.anchor[0]),
        "anchor_y" => f64::from(t.anchor[1]),
        "crop_left" => f64::from(t.crop_ltrb[0]),
        "crop_top" => f64::from(t.crop_ltrb[1]),
        "crop_right" => f64::from(t.crop_ltrb[2]),
        "crop_bottom" => f64::from(t.crop_ltrb[3]),
        "crop_softness" => f64::from(t.crop_softness),
        "opacity" => f64::from(c.opacity) * 100.0,
        "speed" => match c.speed {
            Speed::Constant(r) if r.den != 0 => r.num as f64 / r.den as f64 * 100.0,
            _ => return None,
        },
        "volume" => f64::from(c.gain_db),
        _ => {
            let (i, name) = fx_param(id)?;
            match c.effects.get(i)?.params.iter().find(|(n, _)| n == name)?.1 {
                ParamValue::Float(v) => f64::from(v),
                _ => return None,
            }
        }
    })
}

/// Set the static value of a parameter (clamped to its range). `false` if `id` is unknown.
pub fn set(c: &mut Clip, id: &str, v: f64) -> bool {
    let v = spec(id).map_or(v, |s| v.clamp(s.min, s.max));
    let f = v as f32;
    let t = &mut c.transform;
    match id {
        "zoom_x" => t.scale[0] = f,
        "zoom_y" => t.scale[1] = f,
        "position_x" => t.position[0] = f,
        "position_y" => t.position[1] = f,
        "rotation" => t.rotation_deg = f,
        "anchor_x" => t.anchor[0] = f,
        "anchor_y" => t.anchor[1] = f,
        "crop_left" => t.crop_ltrb[0] = f,
        "crop_top" => t.crop_ltrb[1] = f,
        "crop_right" => t.crop_ltrb[2] = f,
        "crop_bottom" => t.crop_ltrb[3] = f,
        "crop_softness" => t.crop_softness = f,
        "opacity" => c.opacity = (f / 100.0).clamp(0.0, 1.0),
        "speed" => return crate::retime::change_speed(c, speed_ratio(v)).is_ok(),
        "volume" => c.gain_db = f,
        _ => {
            let Some((i, name)) = fx_param(id) else { return false };
            let Some(slot) =
                c.effects.get_mut(i).and_then(|e| e.params.iter_mut().find(|(n, _)| n == name))
            else {
                return false;
            };
            if !matches!(slot.1, ParamValue::Float(_)) {
                return false;
            }
            slot.1 = ParamValue::Float(f);
        }
    }
    true
}

/// A speed in percent as a rational in hundredths of a percent (100 % = 1/1).
#[must_use]
pub fn speed_ratio(percent: f64) -> Rational {
    let num = (percent * 100.0).round() as i64;
    let g = gcd(num.abs(), 10_000).max(1);
    Rational { num: num / g, den: 10_000 / g }
}

const fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn curve<'a>(c: &'a Clip, id: &str) -> Option<&'a Curve> {
    c.keyframes.iter().find(|k| k.name == id && !k.keys.is_empty())
}

/// Value of a parameter at clip frame `t` (frames from the clip start): the keyframe curve when
/// the parameter is animated, else the static value.
#[must_use]
pub fn value_at(c: &Clip, id: &str, t: f64) -> Option<f64> {
    match curve(c, id) {
        Some(k) => Some(k.eval(t)),
        None => get(c, id),
    }
}

/// Whether the parameter has a key at clip frame `t`.
#[must_use]
pub fn has_key(c: &Clip, id: &str, t: f64) -> bool {
    curve(c, id).is_some_and(|k| k.keys.iter().any(|key| (key.t - t).abs() < 1e-9))
}

#[must_use]
pub fn is_animated(c: &Clip, id: &str) -> bool {
    curve(c, id).is_some()
}

/// The Inspector edit of `id` to `v` at clip frame `t`: an animated parameter gets (or moves) the
/// key at `t`, a static one changes its value.
pub fn edit(c: &mut Clip, id: &str, v: f64, t: f64) -> CoreResult<()> {
    let v = spec(id).map_or(v, |s| v.clamp(s.min, s.max));
    if let Some(k) = c.keyframes.iter_mut().find(|k| k.name == id && !k.keys.is_empty()) {
        k.set_key(Key { interp: Interp::Linear, ..Key::new(t, v) });
        return Ok(());
    }
    if set(c, id, v) { Ok(()) } else { Err(CoreError::NotFound(format!("parameter {id}"))) }
}

/// The keyframe diamond: add a key with the current value at `t`, or remove the key there. When
/// the last key goes, the parameter keeps that value as its static value.
pub fn toggle_key(c: &mut Clip, id: &str, t: f64) -> CoreResult<()> {
    if spec(id).is_some_and(|s| !s.keyframeable) {
        return Err(CoreError::EditRejected(format!("{id} is not keyframeable")));
    }
    let v = value_at(c, id, t).ok_or_else(|| CoreError::NotFound(format!("parameter {id}")))?;
    let i = match c.keyframes.iter().position(|k| k.name == id) {
        Some(i) => i,
        None => {
            c.keyframes.push(Curve::new(id));
            c.keyframes.len() - 1
        }
    };
    let k = &mut c.keyframes[i];
    if let Some(j) = k.keys.iter().position(|key| (key.t - t).abs() < 1e-9) {
        k.keys.remove(j);
        if k.keys.is_empty() {
            c.keyframes.remove(i);
            set(c, id, v);
        }
    } else {
        k.set_key(Key { interp: Interp::Linear, ..Key::new(t, v) });
    }
    Ok(())
}

/// `c` with every animated parameter evaluated at timeline frame `frame` (renderers, mixer).
#[must_use]
pub fn animated(c: &Clip, frame: i64) -> Cow<'_, Clip> {
    if c.keyframes.is_empty() {
        return Cow::Borrowed(c);
    }
    let t = (frame - c.range.start) as f64;
    let mut out = c.clone();
    for k in c.keyframes.iter().filter(|k| !k.keys.is_empty()) {
        set(&mut out, &k.name, k.eval(t));
    }
    Cow::Owned(out)
}

/// One Inspector change of one clip, undoable (M3-11 gestures make a drag one step).
#[derive(Debug)]
pub struct ClipEdit {
    label: String,
    timeline: TimelineId,
    before: Clip,
    after: Clip,
}

impl ClipEdit {
    /// Record `edit` applied to clip `clip` of timeline `timeline` in `project`.
    pub fn new(
        label: impl Into<String>,
        project: &Project,
        timeline: TimelineId,
        clip: ClipId,
        edit: impl FnOnce(&mut Clip) -> CoreResult<()>,
    ) -> CoreResult<Self> {
        let before = find(project, timeline, clip)?.clone();
        let mut after = before.clone();
        edit(&mut after)?;
        Ok(Self { label: label.into(), timeline, before, after })
    }
}

fn find(project: &Project, tl: TimelineId, clip: ClipId) -> CoreResult<&Clip> {
    project
        .timeline(tl)
        .and_then(|t| {
            t.video_tracks
                .iter()
                .chain(&t.audio_tracks)
                .flat_map(|t| &t.clips)
                .find(|c| c.id == clip)
        })
        .ok_or_else(|| CoreError::NotFound(format!("clip {clip:?}")))
}

fn put(project: &mut Project, tl: TimelineId, c: &Clip) -> CoreResult<()> {
    let slot = project
        .timelines
        .iter_mut()
        .find(|t| t.id == tl)
        .and_then(|t| {
            t.video_tracks
                .iter_mut()
                .chain(t.audio_tracks.iter_mut())
                .flat_map(|t| t.clips.iter_mut())
                .find(|x| x.id == c.id)
        })
        .ok_or_else(|| CoreError::NotFound(format!("clip {:?}", c.id)))?;
    *slot = c.clone();
    Ok(())
}

impl Command for ClipEdit {
    fn label(&self) -> String {
        self.label.clone()
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        put(project, self.timeline, &self.after)
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        put(project, self.timeline, &self.before)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::FrameRange;
    use crate::timeline::{ClipSource, EffectInstance, Generator};

    fn clip() -> Clip {
        let mut c = Clip::new(
            "c",
            ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            FrameRange::new(10, 50),
        );
        c.effects.push(EffectInstance {
            effect: "Gaussian Blur".into(),
            enabled: true,
            params: vec![("radius".into(), ParamValue::Float(2.0))],
        });
        c
    }

    #[test]
    fn every_param_sets_gets_and_resets() -> CoreResult<()> {
        let mut c = clip();
        for s in CLIP_PARAMS {
            assert_eq!(get(&c, s.id), Some(s.default), "{} default", s.id);
            let v = (s.default + 7.0).min(s.max);
            edit(&mut c, s.id, v, 0.0)?;
            assert!((get(&c, s.id).unwrap_or(f64::NAN) - v).abs() < 1e-4, "{}", s.id);
            edit(&mut c, s.id, s.default, 0.0)?;
        }
        edit(&mut c, "fx.0.radius", 5.5, 0.0)?;
        assert_eq!(get(&c, "fx.0.radius"), Some(5.5));
        assert!(edit(&mut c, "nope", 1.0, 0.0).is_err());
        Ok(())
    }

    #[test]
    fn keyframes_animate_linearly_and_toggle_off() -> CoreResult<()> {
        let mut c = clip();
        toggle_key(&mut c, "opacity", 0.0)?;
        edit(&mut c, "opacity", 0.0, 20.0)?;
        assert!(has_key(&c, "opacity", 20.0) && is_animated(&c, "opacity"));
        // Frame 20 of the timeline is clip frame 10: half way from 100 % to 0 %.
        assert!((animated(&c, 20).opacity - 0.5).abs() < 1e-6);
        assert!((get(&c, "opacity").unwrap_or(0.0) - 100.0).abs() < 1e-9, "static value untouched");
        toggle_key(&mut c, "opacity", 20.0)?;
        toggle_key(&mut c, "opacity", 0.0)?;
        assert!(c.keyframes.is_empty() && !is_animated(&c, "opacity"));
        assert!(toggle_key(&mut c, "speed", 0.0).is_err());
        Ok(())
    }
}
