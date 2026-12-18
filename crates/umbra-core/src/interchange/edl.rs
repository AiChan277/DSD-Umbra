//! EDL CMX 3600: one event per clip on V1 and A1 to A4, cuts and dissolves, `* FROM CLIP NAME:`
//! and `* SOURCE FILE:` comments, `* LOC:` markers. A dissolve is the standard event pair (a
//! zero-length cut of the outgoing clip, then the incoming clip with `D`); the cut point inside
//! it travels as `* UMBRA CUT:` (frames after the dissolve start), centred when absent.

use super::{Builder, Report, media_path};
use crate::error::{CoreError, CoreResult};
use crate::ids::ClipId;
use crate::project::{Project, parse_smpte_frames};
use crate::time::{FrameRange, Rational, timecode};
use crate::timeline::{Clip, ClipSource, Marker, MarkerColor, Timeline, Transition};
use crate::transition::{Ease, TrackTransition};

const MAX_AUDIO: usize = 4;

fn channel(video: bool, index: usize) -> String {
    match (video, index) {
        (true, _) => "V".to_owned(),
        (false, 0) => "A".to_owned(),
        (false, i) => format!("A{}", i + 1),
    }
}

fn reel(name: &str) -> String {
    let r: String = name.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    if r.is_empty() { "AX".to_owned() } else { r.to_ascii_uppercase() }
}

struct Event {
    rec_in: i64,
    lines: String,
}

pub(super) fn write(project: &Project, tl: &Timeline, report: &mut Report) -> String {
    let rate = tl.frame_rate;
    let tc = |f: i64| timecode(f, rate);
    let drop = tc(0).contains(';');
    let mut events: Vec<Event> = Vec::new();
    if tl.video_tracks.iter().skip(1).any(|t| !t.clips.is_empty()) {
        report.add("EDL: video tracks above V1 are not written");
    }
    if tl.audio_tracks.iter().skip(MAX_AUDIO).any(|t| !t.clips.is_empty()) {
        report.add("EDL: audio tracks above A4 are not written");
    }
    let tracks = tl
        .video_tracks
        .iter()
        .take(1)
        .map(|t| (true, 0, t))
        .chain(tl.audio_tracks.iter().take(MAX_AUDIO).enumerate().map(|(i, t)| (false, i, t)));
    for (video, index, t) in tracks {
        let ch = channel(video, index);
        for c in &t.clips {
            let Some((path, m)) = media_path(project, c) else {
                report.add("EDL: generators and compound clips are not written");
                continue;
            };
            let r = reel(if m.metadata.reel.is_empty() { &m.name } else { &m.metadata.reel });
            let src0 = m.metadata.start_timecode_frame + c.source_in;
            let rec0 = tl.start_timecode_frame + c.range.start;
            let comments = format!("* FROM CLIP NAME: {}\n* SOURCE FILE: {path}\n", c.name);
            let incoming = t.transitions.iter().find(|x| x.to == Some(c.id));
            let cut_out = t
                .transitions
                .iter()
                .find(|x| x.from == Some(c.id) && x.to.is_some())
                .map_or(0, |x| x.before_cut);
            if incoming.is_some_and(|x| x.from.is_none())
                || t.transitions.iter().any(|x| x.from == Some(c.id) && x.to.is_none())
            {
                report.add("EDL: transitions from or to transparent are not written");
            }
            let mut lines = String::new();
            match incoming.filter(|x| x.from.is_some()) {
                Some(x) => {
                    if x.kind != Transition::CrossDissolve {
                        report.add(
                            "EDL: transitions other than Cross Dissolve are written as dissolves",
                        );
                    }
                    let from = x.from.and_then(|id| t.clips.iter().find(|p| p.id == id));
                    let (from_reel, from_src_out) = from
                        .and_then(|p| media_path(project, p).map(|(_, pm)| (p, pm)))
                        .map_or(("BL".to_owned(), 0), |(p, pm)| {
                            let rr = reel(if pm.metadata.reel.is_empty() {
                                &pm.name
                            } else {
                                &pm.metadata.reel
                            });
                            (
                                rr,
                                pm.metadata.start_timecode_frame + p.source_in + p.range.duration
                                    - x.before_cut,
                            )
                        });
                    let start = rec0 - x.before_cut;
                    lines.push_str(&format!(
                        "{{n}}  {from_reel:<8} {ch:<5} C        {} {} {} {}\n",
                        tc(from_src_out),
                        tc(from_src_out),
                        tc(start),
                        tc(start)
                    ));
                    lines.push_str(&format!(
                        "{{n}}  {r:<8} {ch:<5} D    {:03} {} {} {} {}\n",
                        x.duration,
                        tc(src0 - x.before_cut),
                        tc(src0 + c.range.duration - cut_out),
                        tc(start),
                        tc(rec0 + c.range.duration - cut_out)
                    ));
                    lines.push_str(&format!("* UMBRA CUT: {}\n", x.before_cut));
                }
                None => lines.push_str(&format!(
                    "{{n}}  {r:<8} {ch:<5} C        {} {} {} {}\n",
                    tc(src0),
                    tc(src0 + c.range.duration - cut_out),
                    tc(rec0),
                    tc(rec0 + c.range.duration - cut_out)
                )),
            }
            lines.push_str(&comments);
            events.push(Event { rec_in: rec0, lines });
        }
    }
    events.sort_by_key(|e| e.rec_in);
    let mut out = format!(
        "TITLE: {}\nFCM: {}\n\n",
        tl.name,
        if drop { "DROP FRAME" } else { "NON-DROP FRAME" }
    );
    for (n, e) in events.iter().enumerate() {
        out.push_str(&e.lines.replace("{n}", &format!("{:03}", n + 1)));
        out.push('\n');
    }
    for m in &tl.markers {
        if m.duration > 1 || !m.note.is_empty() {
            report.add("EDL: marker durations and notes are not written");
        }
        let color = if m.color == MarkerColor::Red { "RED" } else { "BLUE" };
        if !matches!(m.color, MarkerColor::Red | MarkerColor::Blue) {
            report.add("EDL: marker colours other than red and blue are not written");
        }
        out.push_str(&format!(
            "* LOC: {} {color:<7} {}\n",
            tc(tl.start_timecode_frame + m.frame),
            m.name
        ));
    }
    out
}

/// One parsed event line.
struct Line {
    event: String,
    channel: String,
    dissolve: Option<i64>,
    src: (i64, i64),
    rec: (i64, i64),
}

fn parse_line(l: &str, rate: Rational) -> Option<Line> {
    let t: Vec<&str> = l.split_whitespace().collect();
    if t.len() < 8 || !t[0].chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (dissolve, rest) = match t[3] {
        "C" => (None, &t[4..]),
        k if k.starts_with('D') || k.starts_with('W') => {
            (t.get(4).and_then(|d| d.parse().ok()), t.get(5..)?)
        }
        _ => return None,
    };
    let f = |i: usize| rest.get(i).and_then(|s| parse_smpte_frames(s, rate));
    Some(Line {
        event: t[0].to_owned(),
        channel: t[2].to_owned(),
        dissolve,
        src: (f(0)?, f(1)?),
        rec: (f(2)?, f(3)?),
    })
}

fn track_of(ch: &str) -> Option<(bool, usize)> {
    match ch {
        "V" => Some((true, 0)),
        "A" | "A1" => Some((false, 0)),
        "A2" => Some((false, 1)),
        "A3" => Some((false, 2)),
        "A4" => Some((false, 3)),
        _ => None,
    }
}

pub(super) fn read(b: &mut Builder<'_>, text: &str, name: &str) -> CoreResult<()> {
    let drop = text.lines().any(|l| l.trim() == "FCM: DROP FRAME");
    // EDLs carry no rate: drop frame means 29.97, otherwise the rate of the project's first
    // timeline (24 when there is none). shortcut: no rate prompt, add one with the import dialog.
    let rate = if drop {
        Rational::FPS_29_97
    } else {
        b.project.timelines.first().map_or(Rational::FPS_24, |t| t.frame_rate)
    };
    let title = text
        .lines()
        .find_map(|l| l.strip_prefix("TITLE:"))
        .map(str::trim)
        .filter(|t| !t.is_empty());
    // The timeline starts at 01:00:00:00 (Resolve's default) when the first event is at or after
    // it, else at 00:00:00:00.
    let first_rec =
        text.lines().filter_map(|l| parse_line(l, rate)).map(|l| l.rec.0).min().unwrap_or(0);
    let hour =
        parse_smpte_frames(if drop { "01:00:00;00" } else { "01:00:00:00" }, rate).unwrap_or(0);
    let start_tc = if first_rec >= hour { hour } else { 0 };
    b.begin(title.unwrap_or(name), rate, start_tc);

    // Group lines with their comments.
    let mut groups: Vec<(Line, Vec<String>)> = Vec::new();
    for l in text.lines() {
        if let Some(line) = parse_line(l, rate) {
            groups.push((line, Vec::new()));
        } else if let Some(c) = l.trim().strip_prefix('*') {
            if let Some(loc) = c.trim().strip_prefix("LOC:") {
                read_loc(b, loc, rate, start_tc)?;
            } else if let Some(g) = groups.last_mut() {
                g.1.push(c.trim().to_owned());
            }
        } else if !l.trim().is_empty() && !l.starts_with("TITLE:") && !l.starts_with("FCM:") {
            b.report.add(format!("EDL line not read: {}", l.trim()));
        }
    }
    let comment = |cs: &[String], key: &str| {
        cs.iter().find_map(|c| c.strip_prefix(key).map(|v| v.trim().to_owned()))
    };
    // Last clip per track, to attach a dissolve to the clip it comes from.
    let mut last: Vec<((bool, usize), ClipId, i64)> = Vec::new();
    for (i, (line, cs)) in groups.iter().enumerate() {
        let Some((video, index)) = track_of(&line.channel) else {
            b.report.add(format!("EDL channel {} is not read", line.channel));
            continue;
        };
        // The zero-length cut that opens a dissolve pair carries no clip.
        let opens_dissolve =
            groups.get(i + 1).is_some_and(|(n, _)| n.event == line.event && n.dissolve.is_some());
        if opens_dissolve && line.rec.0 == line.rec.1 {
            continue;
        }
        let path = comment(cs, "SOURCE FILE:");
        let clip_name = comment(cs, "FROM CLIP NAME:").unwrap_or_default();
        let id = b.media(path.as_deref().unwrap_or(&clip_name), &clip_name, video);
        let src_tc = b.media_start_tc(id);
        let (mut rec_in, mut src_in) = (line.rec.0 - start_tc, line.src.0 - src_tc);
        let dur_total = line.rec.1 - line.rec.0;
        let mut transition = None;
        if let Some(d) = line.dissolve {
            let cut =
                comment(cs, "UMBRA CUT:").and_then(|v| v.parse::<i64>().ok()).unwrap_or(d / 2);
            let from = last
                .iter()
                .rev()
                .find(|(k, _, end)| *k == (video, index) && *end == rec_in)
                .map(|(_, id, _)| *id);
            // The outgoing clip plays on to the cut.
            if let Some(f) = from {
                extend(b, video, index, f, cut)?;
            }
            rec_in += cut;
            src_in += cut;
            transition = Some((from, d, cut));
        }
        let dur = dur_total - (rec_in + start_tc - line.rec.0);
        let mut clip = Clip::new(clip_name, ClipSource::Media(id), FrameRange::new(rec_in, dur));
        clip.source_in = src_in;
        let cid = b.place(video, index, clip)?;
        if let (Some((from, d, cut)), Some(to)) = (transition, cid) {
            b.transition(
                video,
                index,
                TrackTransition {
                    kind: Transition::CrossDissolve,
                    from,
                    to: Some(to),
                    duration: d,
                    before_cut: cut,
                    ease: Ease::Linear,
                },
            )?;
        }
        if let Some(id) = cid {
            last.push(((video, index), id, rec_in + dur));
        }
    }
    Ok(())
}

/// Lengthen clip `id` by `frames` at its end (the outgoing side of a dissolve).
fn extend(
    b: &mut Builder<'_>,
    video: bool,
    index: usize,
    id: ClipId,
    frames: i64,
) -> CoreResult<()> {
    let t = b.track(video, index)?;
    let c = t
        .clips
        .iter_mut()
        .find(|c| c.id == id)
        .ok_or_else(|| CoreError::Parse("dissolve without its clip".into()))?;
    c.range.duration += frames;
    Ok(())
}

fn read_loc(b: &mut Builder<'_>, loc: &str, rate: Rational, start_tc: i64) -> CoreResult<()> {
    let mut parts = loc.split_whitespace();
    let Some(frame) = parts.next().and_then(|t| parse_smpte_frames(t, rate)) else {
        b.report.add(format!("EDL marker not read: {loc}"));
        return Ok(());
    };
    let color = match parts.next() {
        Some("RED") => MarkerColor::Red,
        _ => MarkerColor::Blue,
    };
    let name = parts.collect::<Vec<_>>().join(" ");
    b.tl()?.markers.push(Marker {
        frame: frame - start_tc,
        duration: 1,
        name,
        note: String::new(),
        color,
    });
    Ok(())
}
