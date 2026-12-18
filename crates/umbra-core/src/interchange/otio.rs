//! OpenTimelineIO JSON (`Timeline.1`, `Stack.1`, `Track.1`, `Clip.2`, `Gap.1`, `Transition.1`,
//! `Marker.2`, `ExternalReference.1`, `GeneratorReference.1`, `LinearTimeWarp.1`). Non-media
//! sources (generators, compound, adjustment, Stage) travel as a `GeneratorReference.1` of kind
//! `umbra` holding the source in RON, which other OTIO tools show as a generator.

use serde_json::{Value, json};

use super::{Builder, Report, fps, media_path, rate_from_f64};
use crate::error::{CoreError, CoreResult};
use crate::ids::ClipId;
use crate::project::Project;
use crate::time::{FrameRange, Rational};
use crate::timeline::{Clip, ClipSource, Marker, MarkerColor, Speed, Timeline, Track, Transition};
use crate::transition::{Ease, TrackTransition};

fn rt(value: i64, rate: Rational) -> Value {
    json!({"OTIO_SCHEMA": "RationalTime.1", "rate": fps(rate), "value": value as f64})
}

fn range(start: i64, dur: i64, start_rate: Rational, dur_rate: Rational) -> Value {
    json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": rt(start, start_rate), "duration": rt(dur, dur_rate)})
}

const COLORS: [(MarkerColor, &str); 16] = [
    (MarkerColor::Blue, "BLUE"),
    (MarkerColor::Cyan, "CYAN"),
    (MarkerColor::Green, "GREEN"),
    (MarkerColor::Yellow, "YELLOW"),
    (MarkerColor::Red, "RED"),
    (MarkerColor::Pink, "PINK"),
    (MarkerColor::Purple, "PURPLE"),
    (MarkerColor::Fuchsia, "MAGENTA"),
    (MarkerColor::Rose, "ROSE"),
    (MarkerColor::Lavender, "LAVENDER"),
    (MarkerColor::Sky, "SKY"),
    (MarkerColor::Mint, "MINT"),
    (MarkerColor::Lemon, "LEMON"),
    (MarkerColor::Sand, "SAND"),
    (MarkerColor::Cocoa, "COCOA"),
    (MarkerColor::Cream, "CREAM"),
];

fn clip_json(project: &Project, tl: &Timeline, c: &Clip, report: &mut Report) -> CoreResult<Value> {
    let (reference, src_rate) = match media_path(project, c) {
        Some((path, m)) => (
            json!({"OTIO_SCHEMA": "ExternalReference.1", "target_url": path, "name": m.name}),
            m.metadata.frame_rate.unwrap_or(tl.frame_rate),
        ),
        None => {
            let ron = ron::to_string(&c.source).map_err(|e| CoreError::Serialize(e.to_string()))?;
            (
                json!({"OTIO_SCHEMA": "GeneratorReference.1", "generator_kind": "umbra",
                       "parameters": {"ron": ron}}),
                tl.frame_rate,
            )
        }
    };
    let mut effects = Vec::new();
    match c.speed {
        Speed::Constant(r) if r.num == r.den => {}
        Speed::Constant(r) => effects.push(json!({"OTIO_SCHEMA": "LinearTimeWarp.1",
            "time_scalar": r.num as f64 / r.den.max(1) as f64, "effect_name": "LinearTimeWarp"})),
        Speed::Remap(_) => report.add("speed ramps are not written"),
    }
    Ok(json!({
        "OTIO_SCHEMA": "Clip.2",
        "name": c.name,
        "enabled": c.enabled,
        "source_range": range(c.source_in, c.range.duration, src_rate, tl.frame_rate),
        "media_references": {"DEFAULT_MEDIA": reference},
        "active_media_reference_key": "DEFAULT_MEDIA",
        "effects": effects,
        "markers": [],
        "metadata": {},
    }))
}

fn transition_json(t: &TrackTransition, rate: Rational, report: &mut Report) -> Value {
    let kind = match t.kind {
        Transition::CrossDissolve => "SMPTE_Dissolve",
        _ => {
            report.add("transitions other than Cross Dissolve are written as dissolves");
            "SMPTE_Dissolve"
        }
    };
    json!({"OTIO_SCHEMA": "Transition.1", "name": "Cross Dissolve", "transition_type": kind,
           "in_offset": rt(t.before_cut, rate), "out_offset": rt(t.duration - t.before_cut, rate),
           "metadata": {}})
}

fn track_json(
    project: &Project,
    tl: &Timeline,
    t: &Track,
    video: bool,
    report: &mut Report,
) -> CoreResult<Value> {
    let rate = tl.frame_rate;
    let mut children = Vec::new();
    let mut cursor = 0;
    let before = |id: ClipId| t.transitions.iter().find(|x| x.to == Some(id) && x.from.is_none());
    for (i, c) in t.clips.iter().enumerate() {
        if c.range.start > cursor {
            children.push(json!({"OTIO_SCHEMA": "Gap.1", "name": "",
                "source_range": range(0, c.range.start - cursor, rate, rate)}));
        }
        if let Some(x) = before(c.id) {
            children.push(transition_json(x, rate, report));
        }
        children.push(clip_json(project, tl, c, report)?);
        // A transition after this clip: to the next clip at the cut or to transparent.
        let next = t.clips.get(i + 1).filter(|n| n.range.start == c.range.end()).map(|n| n.id);
        if let Some(x) =
            t.transitions.iter().find(|x| x.from == Some(c.id) && (x.to == next || x.to.is_none()))
        {
            children.push(transition_json(x, rate, report));
        }
        cursor = c.range.end();
    }
    Ok(
        json!({"OTIO_SCHEMA": "Track.1", "name": t.name, "kind": if video { "Video" } else { "Audio" },
              "enabled": t.enabled, "children": children, "markers": [], "metadata": {}}),
    )
}

pub(super) fn write(project: &Project, tl: &Timeline, report: &mut Report) -> CoreResult<String> {
    let rate = tl.frame_rate;
    let mut tracks = Vec::new();
    for t in &tl.video_tracks {
        tracks.push(track_json(project, tl, t, true, report)?);
    }
    for t in &tl.audio_tracks {
        tracks.push(track_json(project, tl, t, false, report)?);
    }
    let markers: Vec<Value> = tl
        .markers
        .iter()
        .map(|m| {
            let color = COLORS.iter().find(|(c, _)| *c == m.color).map_or("BLUE", |(_, n)| n);
            json!({"OTIO_SCHEMA": "Marker.2", "name": m.name, "comment": m.note, "color": color,
                   "marked_range": range(m.frame, m.duration, rate, rate), "metadata": {}})
        })
        .collect();
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": tl.name,
        "global_start_time": rt(tl.start_timecode_frame, rate),
        "tracks": {"OTIO_SCHEMA": "Stack.1", "name": "tracks", "children": tracks,
                   "markers": markers, "metadata": {}},
        "metadata": {},
    });
    serde_json::to_string_pretty(&doc).map_err(|e| CoreError::Serialize(e.to_string()))
}

fn schema(v: &Value) -> &str {
    v.get("OTIO_SCHEMA").and_then(Value::as_str).unwrap_or("")
}

/// `(value, rate)` of a `RationalTime.1`.
fn time(v: Option<&Value>) -> CoreResult<(f64, f64)> {
    let v = v.ok_or_else(|| CoreError::Parse("missing time".into()))?;
    let value = v
        .get("value")
        .and_then(Value::as_f64)
        .ok_or_else(|| CoreError::Parse("time without value".into()))?;
    let rate = v
        .get("rate")
        .and_then(Value::as_f64)
        .filter(|r| *r > 0.0)
        .ok_or_else(|| CoreError::Parse("time without rate".into()))?;
    Ok((value, rate))
}

/// A time in frames of `rate`.
fn frames(v: Option<&Value>, rate: Rational) -> CoreResult<i64> {
    let (value, r) = time(v)?;
    Ok((value * fps(rate) / r).round() as i64)
}

pub(super) fn read(b: &mut Builder<'_>, text: &str, name: &str) -> CoreResult<()> {
    let doc: Value = serde_json::from_str(text).map_err(|e| CoreError::Parse(e.to_string()))?;
    if schema(&doc) != "Timeline.1" {
        return Err(CoreError::Parse(format!("expected Timeline.1, found {}", schema(&doc))));
    }
    let stack =
        doc.get("tracks").ok_or_else(|| CoreError::Parse("timeline without tracks".into()))?;
    let tracks = stack.get("children").and_then(Value::as_array).cloned().unwrap_or_default();
    let first_time = tracks
        .iter()
        .flat_map(|t| t.get("children").and_then(Value::as_array).into_iter().flatten())
        .find_map(|c| c.get("source_range").and_then(|r| r.get("duration")));
    let rate_f = doc
        .get("global_start_time")
        .or(first_time)
        .and_then(|t| t.get("rate"))
        .and_then(Value::as_f64)
        .unwrap_or(24.0);
    let rate = rate_from_f64(rate_f);
    let start_tc = match doc.get("global_start_time") {
        Some(t) if !t.is_null() => frames(Some(t), rate)?,
        _ => 0,
    };
    let tl_name = doc.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or(name);
    b.begin(tl_name, rate, start_tc);
    let (mut v_index, mut a_index) = (0, 0);
    for t in &tracks {
        if schema(t) != "Track.1" {
            b.report.add(format!("{} in the stack is not read", schema(t)));
            continue;
        }
        let video = t.get("kind").and_then(Value::as_str) != Some("Audio");
        let index = if video { &mut v_index } else { &mut a_index };
        let i = *index;
        *index += 1;
        let track = b.track(video, i)?;
        if let Some(n) = t.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            track.name = n.to_owned();
        }
        track.enabled = t.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        read_track(b, t, video, i, rate)?;
    }
    for m in stack.get("markers").and_then(Value::as_array).into_iter().flatten() {
        let r = m.get("marked_range");
        let color = m.get("color").and_then(Value::as_str).unwrap_or("BLUE");
        let marker = Marker {
            frame: frames(r.and_then(|r| r.get("start_time")), rate)?,
            duration: frames(r.and_then(|r| r.get("duration")), rate)?,
            name: m.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
            note: m.get("comment").and_then(Value::as_str).unwrap_or("").to_owned(),
            color: COLORS.iter().find(|(_, n)| *n == color).map_or(MarkerColor::Blue, |(c, _)| *c),
        };
        b.tl()?.markers.push(marker);
    }
    Ok(())
}

fn read_track(
    b: &mut Builder<'_>,
    t: &Value,
    video: bool,
    index: usize,
    rate: Rational,
) -> CoreResult<()> {
    let mut cursor = 0;
    // Transition waiting for the clip after it: (in_offset, out_offset, from clip).
    let mut pending: Option<(i64, i64, Option<ClipId>)> = None;
    let mut last: Option<ClipId> = None;
    for item in t.get("children").and_then(Value::as_array).into_iter().flatten() {
        match schema(item) {
            "Gap.1" => {
                cursor += frames(item.get("source_range").and_then(|r| r.get("duration")), rate)?;
                if let Some((i, o, from)) = pending.take() {
                    b.transition(video, index, tt(from, None, i, o))?;
                }
                last = None;
            }
            "Transition.1" => {
                let i = frames(item.get("in_offset"), rate)?;
                let o = frames(item.get("out_offset"), rate)?;
                pending = Some((i, o, last));
            }
            "Clip.2" | "Clip.1" => {
                let id = read_clip(b, item, video, index, rate, cursor)?;
                if let Some((i, o, from)) = pending.take() {
                    b.transition(video, index, tt(from, id, i, o))?;
                }
                cursor += frames(item.get("source_range").and_then(|r| r.get("duration")), rate)?;
                last = id;
            }
            other => {
                b.report.add(format!("{other} in a track is not read"));
                if let Some(d) = item.get("source_range").and_then(|r| r.get("duration")) {
                    cursor += frames(Some(d), rate)?;
                }
                last = None;
            }
        }
    }
    if let Some((i, o, from)) = pending {
        b.transition(video, index, tt(from, None, i, o))?;
    }
    Ok(())
}

fn tt(from: Option<ClipId>, to: Option<ClipId>, before: i64, after: i64) -> TrackTransition {
    TrackTransition {
        kind: Transition::CrossDissolve,
        from,
        to,
        duration: before + after,
        before_cut: before,
        ease: Ease::Linear,
    }
}

fn read_clip(
    b: &mut Builder<'_>,
    item: &Value,
    video: bool,
    index: usize,
    rate: Rational,
    at: i64,
) -> CoreResult<Option<ClipId>> {
    let sr = item
        .get("source_range")
        .ok_or_else(|| CoreError::Parse("clip without source_range".into()))?;
    let duration = frames(sr.get("duration"), rate)?;
    let (start, _) = time(sr.get("start_time"))?;
    let name = item.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
    let refs = item.get("media_references");
    let key =
        item.get("active_media_reference_key").and_then(Value::as_str).unwrap_or("DEFAULT_MEDIA");
    let reference = refs.and_then(|r| r.get(key)).or_else(|| item.get("media_reference"));
    let source = match reference {
        Some(r) if schema(r) == "ExternalReference.1" => {
            let path = r.get("target_url").and_then(Value::as_str).unwrap_or("");
            let path = path.strip_prefix("file://").unwrap_or(path);
            let mname =
                r.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or(&name);
            ClipSource::Media(b.media(path, mname, video))
        }
        Some(r) if schema(r) == "GeneratorReference.1" => {
            let ron = r.get("parameters").and_then(|p| p.get("ron")).and_then(Value::as_str);
            match ron.and_then(|s| ron::from_str::<ClipSource>(s).ok()) {
                Some(s) => s,
                None => {
                    b.report.add("generators of other applications are read as gaps");
                    return Ok(None);
                }
            }
        }
        _ => {
            b.report.add("clips without a media reference are read as gaps");
            return Ok(None);
        }
    };
    let mut clip = Clip::new(name, source, FrameRange::new(at, duration));
    clip.source_in = start.round() as i64;
    clip.enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    for e in item.get("effects").and_then(Value::as_array).into_iter().flatten() {
        match (schema(e), e.get("time_scalar").and_then(Value::as_f64)) {
            ("LinearTimeWarp.1", Some(s)) => {
                let num = (s * 10_000.0).round() as i64;
                let g = gcd(num.abs(), 10_000).max(1);
                clip.speed = Speed::Constant(Rational { num: num / g, den: 10_000 / g });
            }
            (other, _) => b.report.add(format!("clip effect {other} is not read")),
        }
    }
    b.place(video, index, clip)
}

const fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}
