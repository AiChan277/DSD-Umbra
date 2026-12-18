//! FCPXML 1.10, basic (EMAD 9): V1 is the primary spine of `asset-clip` and `gap` elements; other
//! tracks are connected clips with `lane` (V2 = 1, A1 = -1, A2 = -2) on the spine element under
//! their start; `transition` elements on the spine; markers on the spine element under them.
//! Times are rational seconds in sequence time, which starts at `tcStart`.

use quick_xml::Reader;
use quick_xml::escape::escape;
use quick_xml::events::{BytesStart, Event};

use super::{Builder, Report, media_path};
use crate::error::{CoreError, CoreResult};
use crate::ids::ClipId;
use crate::project::Project;
use crate::time::{FrameRange, Rational};
use crate::timeline::{Clip, ClipSource, Marker, MarkerColor, Timeline, Transition};
use crate::transition::{Ease, TrackTransition};

/// `frames` of `rate` as FCPXML rational seconds.
fn t(frames: i64, rate: Rational) -> String {
    if frames == 0 { "0s".to_owned() } else { format!("{}/{}s", frames * rate.den, rate.num) }
}

/// FCPXML seconds (`a/bs` or `as`) in frames of `rate`.
fn frames(v: &str, rate: Rational) -> CoreResult<i64> {
    let s = v.strip_suffix('s').ok_or_else(|| CoreError::Parse(format!("bad time {v}")))?;
    let (a, b) = s.split_once('/').unwrap_or((s, "1"));
    let a: f64 = a.parse().map_err(|_| CoreError::Parse(format!("bad time {v}")))?;
    let b: f64 = b.parse().map_err(|_| CoreError::Parse(format!("bad time {v}")))?;
    Ok((a * rate.num as f64 / (b * rate.den as f64)).round() as i64)
}

struct Spine {
    offset: i64,
    duration: i64,
    xml: String,
    children: Vec<String>,
}

pub(super) fn write(project: &Project, tl: &Timeline, report: &mut Report) -> String {
    let r = tl.frame_rate;
    let tc0 = tl.start_timecode_frame;
    let mut assets: Vec<(String, String, String)> = Vec::new(); // (id, name, path)
    let mut asset_id = |path: &str, name: &str| -> String {
        if let Some(a) = assets.iter().find(|a| a.2 == path) {
            return a.0.clone();
        }
        let id = format!("r{}", assets.len() + 2);
        assets.push((id.clone(), name.to_owned(), path.to_owned()));
        id
    };
    let mut clip_xml = |c: &Clip,
                        offset: i64,
                        lane: Option<i32>,
                        report: &mut Report|
     -> Option<String> {
        let Some((path, m)) = media_path(project, c) else {
            report.add("FCPXML: generators and compound clips are written as gaps");
            return None;
        };
        let id = asset_id(&path, &m.name);
        let lane = lane.map_or(String::new(), |l| format!(" lane=\"{l}\""));
        let enabled = if c.enabled { "" } else { " enabled=\"0\"" };
        Some(format!(
            "<asset-clip ref=\"{id}\" name=\"{}\"{lane} offset=\"{}\" start=\"{}\" duration=\"{}\"{enabled}",
            escape(c.name.as_str()),
            t(offset, r),
            t(c.source_in, r),
            t(c.range.duration, r)
        ))
    };
    let end = tl
        .video_tracks
        .iter()
        .chain(&tl.audio_tracks)
        .flat_map(|t| &t.clips)
        .map(|c| c.range.end())
        .max()
        .unwrap_or(0);
    // Primary spine: V1 with gaps, up to the end of the longest track.
    let mut spine: Vec<Spine> = Vec::new();
    let mut cursor = 0;
    let gap = |from: i64, to: i64| Spine {
        offset: from,
        duration: to - from,
        xml: format!(
            "<gap name=\"Gap\" offset=\"{}\" start=\"0s\" duration=\"{}\"",
            t(tc0 + from, r),
            t(to - from, r)
        ),
        children: Vec::new(),
    };
    let v1 = tl.video_tracks.first();
    for c in v1.map(|t| t.clips.as_slice()).unwrap_or_default() {
        if c.range.start > cursor {
            spine.push(gap(cursor, c.range.start));
        }
        let xml = clip_xml(c, tc0 + c.range.start, None, report)
            .unwrap_or_else(|| gap(c.range.start, c.range.end()).xml);
        spine.push(Spine {
            offset: c.range.start,
            duration: c.range.duration,
            xml,
            children: Vec::new(),
        });
        cursor = c.range.end();
    }
    if end > cursor {
        spine.push(gap(cursor, end));
    }
    // Connected clips: parent is the spine element under the clip start; local time is the
    // parent's start plus the distance from the parent's offset.
    let lanes = tl
        .video_tracks
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, t)| (i as i32, t))
        .chain(tl.audio_tracks.iter().enumerate().map(|(i, t)| (-(i as i32) - 1, t)));
    for (lane, track) in lanes {
        if !track.transitions.is_empty() {
            report.add("FCPXML: transitions outside V1 are not written");
        }
        for c in &track.clips {
            let Some(p) = spine
                .iter()
                .position(|s| c.range.start >= s.offset && c.range.start < s.offset + s.duration)
            else {
                continue;
            };
            let parent_start = parent_start_frames(v1, spine[p].offset);
            if let Some(x) =
                clip_xml(c, parent_start + c.range.start - spine[p].offset, Some(lane), report)
            {
                spine[p].children.push(format!("{x}/>"));
            }
        }
    }
    for m in &tl.markers {
        let Some(p) =
            spine.iter().position(|s| m.frame >= s.offset && m.frame < s.offset + s.duration)
        else {
            report.add("FCPXML: markers after the last clip are not written");
            continue;
        };
        if m.color != MarkerColor::Blue {
            report.add("FCPXML: marker colours are not written");
        }
        let start = parent_start_frames(v1, spine[p].offset) + m.frame - spine[p].offset;
        spine[p].children.push(format!(
            "<marker start=\"{}\" duration=\"{}\" value=\"{}\" note=\"{}\"/>",
            t(start, r),
            t(m.duration, r),
            escape(m.name.as_str()),
            escape(m.note.as_str())
        ));
    }
    let transitions = v1.map(|t| t.transitions.as_slice()).unwrap_or_default();
    // The cut of a V1 transition: the end of its outgoing clip or the start of its incoming one.
    let cut_of = |x: &TrackTransition| {
        let clips = v1.map(|t| t.clips.as_slice()).unwrap_or_default();
        x.from.and_then(|id| clips.iter().find(|c| c.id == id)).map(|c| c.range.end()).or_else(
            || x.to.and_then(|id| clips.iter().find(|c| c.id == id)).map(|c| c.range.start),
        )
    };
    let transition_xml = |cut: i64, report: &mut Report| {
        let mut out = String::new();
        for x in transitions.iter().filter(|x| cut_of(x) == Some(cut)) {
            if x.kind != Transition::CrossDissolve {
                report
                    .add("FCPXML: transitions other than Cross Dissolve are written as dissolves");
            }
            out.push_str(&format!(
                "          <transition name=\"Cross Dissolve\" offset=\"{}\" duration=\"{}\"/>\n",
                t(tc0 + cut - x.before_cut, r),
                t(x.duration, r)
            ));
        }
        out
    };
    let mut body = transition_xml(0, report);
    for s in &spine {
        if s.children.is_empty() {
            body.push_str(&format!("          {}/>\n", s.xml));
        } else {
            body.push_str(&format!("          {}>\n", s.xml));
            for c in &s.children {
                body.push_str(&format!("            {c}\n"));
            }
            let tag = if s.xml.starts_with("<gap") { "gap" } else { "asset-clip" };
            body.push_str(&format!("          </{tag}>\n"));
        }
        body.push_str(&transition_xml(s.offset + s.duration, report));
    }
    let mut res = format!("    <format id=\"r1\" frameDuration=\"{}/{}s\"/>\n", r.den, r.num);
    for (id, name, path) in &assets {
        res.push_str(&format!(
            "    <asset id=\"{id}\" name=\"{}\" start=\"0s\" hasVideo=\"1\" hasAudio=\"1\" format=\"r1\">\n      <media-rep kind=\"original-media\" src=\"{}\"/>\n    </asset>\n",
            escape(name.as_str()), escape(format!("file://{path}").as_str())
        ));
    }
    let drop = crate::time::timecode(0, r).contains(';');
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.10\">\n  <resources>\n{res}  </resources>\n  <library>\n    <event name=\"Umbra\">\n      <project name=\"{}\">\n        <sequence format=\"r1\" tcStart=\"{}\" tcFormat=\"{}\" duration=\"{}\">\n          <spine>\n{body}          </spine>\n        </sequence>\n      </project>\n    </event>\n  </library>\n</fcpxml>\n",
        escape(tl.name.as_str()),
        t(tc0, r),
        if drop { "DF" } else { "NDF" },
        t(end, r)
    )
}

/// Local start (source frames) of the spine element at timeline frame `offset`: a clip's
/// `start`, 0 for a gap.
fn parent_start_frames(v1: Option<&crate::timeline::Track>, offset: i64) -> i64 {
    v1.and_then(|t| t.clips.iter().find(|c| c.range.start == offset)).map_or(0, |c| c.source_in)
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.try_get_attribute(name)
        .ok()
        .flatten()
        .and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok())
        .map(|v| v.into_owned())
}

/// A spine element while its children are read: timeline offset and local start, in frames.
struct Parent {
    offset: i64,
    start: i64,
}

pub(super) fn read(b: &mut Builder<'_>, text: &str, name: &str) -> CoreResult<()> {
    let mut reader = Reader::from_str(text);
    let mut rate = Rational::FPS_24;
    let mut tc0 = 0;
    let mut assets: Vec<(String, String, String)> = Vec::new();
    let mut asset: Option<(String, String)> = None;
    let mut project_name = name.to_owned();
    let mut in_spine = false;
    let mut stack: Vec<Option<Parent>> = Vec::new();
    let mut primary: Vec<(ClipId, i64, i64)> = Vec::new(); // V1 clips: id, start, end
    let mut transitions: Vec<(i64, i64)> = Vec::new(); // offset, duration (timeline frames)
    loop {
        let ev = reader.read_event().map_err(|e| CoreError::Parse(e.to_string()))?;
        let (e, empty) = match &ev {
            Event::Start(e) => (e.clone(), false),
            Event::Empty(e) => (e.clone(), true),
            Event::End(e) => {
                if in_spine && !stack.is_empty() {
                    stack.pop();
                } else if e.name().as_ref() == b"spine" {
                    in_spine = false;
                } else if e.name().as_ref() == b"asset" {
                    asset = None;
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
        let mut parent = None;
        match tag.as_str() {
            "format" => {
                if let Some(fd) =
                    attr(&e, "frameDuration").and_then(|v| v.strip_suffix('s').map(str::to_owned))
                    && let Some((n, d)) = fd.split_once('/')
                    && let (Ok(n), Ok(d)) = (n.parse::<i64>(), d.parse::<i64>())
                    && n > 0
                {
                    rate = Rational { num: d, den: n };
                }
            }
            "asset" => {
                let id = attr(&e, "id").unwrap_or_default();
                let nm = attr(&e, "name").unwrap_or_default();
                if let Some(src) = attr(&e, "src") {
                    assets.push((id, nm, src));
                } else {
                    asset = Some((id, nm));
                }
            }
            "media-rep" => {
                if let (Some((id, nm)), Some(src)) = (&asset, attr(&e, "src")) {
                    assets.push((id.clone(), nm.clone(), src));
                }
            }
            "project" => project_name = attr(&e, "name").unwrap_or(project_name),
            "sequence" => {
                tc0 = attr(&e, "tcStart").map(|v| frames(&v, rate)).transpose()?.unwrap_or(0);
                b.begin(&project_name, rate, tc0);
            }
            "spine" if stack.is_empty() => in_spine = true,
            _ if !in_spine => {}
            "gap" | "asset-clip" | "transition" | "marker" => {
                let get = |k: &str| attr(&e, k).map(|v| frames(&v, rate)).transpose();
                let up = stack.iter().rev().flatten().next().map(|p| (p.offset, p.start));
                match tag.as_str() {
                    "marker" => {
                        let (po, ps) = up.unwrap_or((0, 0));
                        let m = Marker {
                            frame: po + get("start")?.unwrap_or(0) - ps,
                            duration: get("duration")?.unwrap_or(1),
                            name: attr(&e, "value").unwrap_or_default(),
                            note: attr(&e, "note").unwrap_or_default(),
                            color: MarkerColor::Blue,
                        };
                        b.tl()?.markers.push(m);
                    }
                    "transition" => {
                        let off = get("offset")?.unwrap_or(0) - tc0;
                        transitions.push((off, get("duration")?.unwrap_or(0)));
                    }
                    _ => {
                        let (offset, start, duration) = (
                            get("offset")?.unwrap_or(0),
                            get("start")?.unwrap_or(0),
                            get("duration")?.unwrap_or(0),
                        );
                        let at = match up {
                            Some((po, ps)) => po + offset - ps,
                            None => offset - tc0,
                        };
                        parent = Some(Parent { offset: at, start });
                        if tag == "asset-clip" {
                            let lane: i32 =
                                attr(&e, "lane").and_then(|l| l.parse().ok()).unwrap_or(0);
                            let (video, index) = if lane >= 0 {
                                (true, lane as usize)
                            } else {
                                (false, (-lane - 1) as usize)
                            };
                            if up.is_some() && lane == 0 {
                                b.report.add("FCPXML: connected clips without a lane are not read");
                            } else {
                                let r = attr(&e, "ref").unwrap_or_default();
                                let (nm, src) = assets
                                    .iter()
                                    .find(|a| a.0 == r)
                                    .map(|a| (a.1.clone(), a.2.clone()))
                                    .unwrap_or_default();
                                let path = src.strip_prefix("file://").unwrap_or(&src).to_owned();
                                let id = b.media(&path, &nm, video);
                                let mut clip = Clip::new(
                                    attr(&e, "name").unwrap_or(nm),
                                    ClipSource::Media(id),
                                    FrameRange::new(at, duration),
                                );
                                clip.source_in = start;
                                clip.enabled = attr(&e, "enabled").as_deref() != Some("0");
                                if let Some(cid) = b.place(video, index, clip)?
                                    && video
                                    && index == 0
                                {
                                    primary.push((cid, at, at + duration));
                                }
                            }
                        }
                    }
                }
            }
            other => {
                b.report.add(format!("FCPXML element {other} is not read"));
            }
        }
        if !empty && in_spine && tag != "spine" {
            stack.push(parent);
        }
    }
    // Transitions: the cut is the V1 edit inside the transition, nearest its middle.
    for (off, dur) in transitions {
        let mid = off + dur / 2;
        let edits =
            primary.iter().flat_map(|(_, s, e)| [*s, *e]).filter(|f| *f >= off && *f <= off + dur);
        let Some(cut) = edits.min_by_key(|f| (f - mid).abs()) else {
            b.report.add("FCPXML: a transition without an edit under it is not read");
            continue;
        };
        let from = primary.iter().find(|(_, _, e)| *e == cut).map(|c| c.0);
        let to = primary.iter().find(|(_, s, _)| *s == cut).map(|c| c.0);
        b.transition(
            true,
            0,
            TrackTransition {
                kind: Transition::CrossDissolve,
                from,
                to,
                duration: dur,
                before_cut: cut - off,
                ease: Ease::Linear,
            },
        )?;
    }
    if b.timeline.is_none() {
        return Err(CoreError::Parse("no sequence in the FCPXML".into()));
    }
    Ok(())
}
