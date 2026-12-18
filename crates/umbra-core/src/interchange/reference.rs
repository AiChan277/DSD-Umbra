//! VG-EDT-004 reference timelines (`cuts`, `dissolves`, `multitrack`, `umbra_only`) and the
//! summary the round trips compare: everything the formats carry, clip ids as positions.

use super::{ClipId, Format, MediaId, MediaItem, MediaKind, MediaMetadata};
use crate::error::CoreResult;
use crate::project::Project;
use crate::time::{FrameRange, Rational};
use crate::timeline::{
    Clip, ClipSource, Generator, Marker, MarkerColor, Speed, Timeline, TrackKind, Transition,
};
use crate::transition::{Ease, TrackTransition};

fn media(p: &mut Project, name: &str, start_tc: i64) -> MediaId {
    let item = MediaItem {
        id: MediaId::new(),
        kind: MediaKind::Video,
        path: format!("/media/{name}.mov"),
        name: name.to_owned(),
        metadata: MediaMetadata {
            start_timecode_frame: start_tc,
            reel: name.to_ascii_uppercase(),
            ..MediaMetadata::default()
        },
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: crate::media::MASTER_BIN,
        color: None,
    };
    let id = item.id;
    p.media_pool.items.push(item);
    id
}

fn clip(name: &str, m: MediaId, start: i64, dur: i64, src: i64) -> Clip {
    let mut c = Clip::new(name, ClipSource::Media(m), FrameRange::new(start, dur));
    c.source_in = src;
    c
}

fn dissolve(
    from: Option<ClipId>,
    to: Option<ClipId>,
    duration: i64,
    before_cut: i64,
) -> TrackTransition {
    TrackTransition {
        kind: Transition::CrossDissolve,
        from,
        to,
        duration,
        before_cut,
        ease: Ease::Linear,
    }
}

fn marker(frame: i64, name: &str, color: MarkerColor) -> Marker {
    Marker { frame, duration: 1, name: name.to_owned(), note: String::new(), color }
}

/// The reference project: `cuts`, `dissolves` (EDL, FCPXML, OTIO) and `multitrack` (FCPXML,
/// OTIO) and `umbra_only` (OTIO).
pub fn reference() -> CoreResult<Project> {
    let mut p = Project::new("ref");
    let (a, b, c) = (media(&mut p, "a", 0), media(&mut p, "b", 86_400), media(&mut p, "c", 100));
    let snd = media(&mut p, "snd", 0);

    let mut cuts = Timeline::new("cuts", Rational::FPS_24);
    cuts.start_timecode_frame = 86_400;
    cuts.video_tracks[0].insert_clip(clip("A", a, 0, 48, 10))?;
    cuts.video_tracks[0].insert_clip(clip("B", b, 48, 24, 0))?;
    cuts.video_tracks[0].insert_clip(clip("C", c, 96, 30, 5))?;
    cuts.audio_tracks[0].insert_clip(clip("S", snd, 0, 72, 0))?;
    cuts.markers.push(marker(12, "first", MarkerColor::Blue));
    cuts.markers.push(marker(100, "late", MarkerColor::Red));
    p.timelines.push(cuts);

    let mut dis = Timeline::new("dissolves", Rational::FPS_24);
    let (x, y, z) = (clip("X", a, 0, 48, 30), clip("Y", b, 48, 48, 30), clip("Z", c, 96, 24, 30));
    let ids = (x.id, y.id, z.id);
    for k in [x, y, z] {
        dis.video_tracks[0].insert_clip(k)?;
    }
    dis.video_tracks[0].transitions.push(dissolve(Some(ids.0), Some(ids.1), 24, 12));
    dis.video_tracks[0].transitions.push(dissolve(Some(ids.1), Some(ids.2), 10, 4));
    dis.audio_tracks[0].insert_clip(clip("S", snd, 0, 120, 0))?;
    p.timelines.push(dis);

    let mut multi = Timeline::new("multitrack", Rational::FPS_29_97);
    multi.start_timecode_frame = 107_892; // 01:00:00;00 drop frame
    multi.video_tracks[0].insert_clip(clip("A", a, 0, 60, 0))?;
    let mut v2 = crate::timeline::Track::new(TrackKind::Video, "V2");
    v2.insert_clip(clip("B", b, 30, 60, 3))?;
    let mut off = clip("C", c, 100, 20, 0);
    off.enabled = false;
    v2.insert_clip(off)?;
    multi.video_tracks.push(v2);
    let mut a2 = crate::timeline::Track::new(TrackKind::Audio, "A2");
    a2.insert_clip(clip("S", snd, 10, 50, 7))?;
    multi.audio_tracks.push(a2);
    let first = multi.video_tracks[0].clips[0].id;
    multi.video_tracks[0].transitions.push(dissolve(None, Some(first), 12, 0));
    multi.markers.push(marker(40, "mid", MarkerColor::Blue));
    p.timelines.push(multi);

    let mut umbra = Timeline::new("umbra_only", Rational::FPS_25);
    let mut slow = clip("slow", a, 0, 50, 0);
    slow.speed = Speed::Constant(Rational { num: 1, den: 2 });
    umbra.video_tracks[0].insert_clip(slow)?;
    let title = Clip::new(
        "solid",
        ClipSource::Generator(Generator::Solid { rgba: [1.0, 0.5, 0.0, 1.0] }),
        FrameRange::new(50, 25),
    );
    let tid = title.id;
    umbra.video_tracks[0].insert_clip(title)?;
    umbra.video_tracks[0].transitions.push(dissolve(Some(tid), None, 10, 10));
    umbra.markers.push(Marker {
        frame: 5,
        duration: 20,
        name: "long".into(),
        note: "with a note".into(),
        color: MarkerColor::Mint,
    });
    p.timelines.push(umbra);
    Ok(p)
}

/// Everything the formats carry, with clip ids replaced by their position.
pub fn summary(p: &Project, tl: &Timeline) -> Vec<String> {
    let mut out = vec![format!("{} {:?} tc {}", tl.name, tl.frame_rate, tl.start_timecode_frame)];
    for (kind, tracks) in [("V", &tl.video_tracks), ("A", &tl.audio_tracks)] {
        for (i, t) in tracks.iter().enumerate().filter(|(_, t)| !t.clips.is_empty()) {
            let pos =
                |id: Option<ClipId>| id.and_then(|id| t.clips.iter().position(|c| c.id == id));
            for c in &t.clips {
                let src = match &c.source {
                    ClipSource::Media(m) => {
                        p.media_pool.item(*m).map_or("?".into(), |m| m.path.clone())
                    }
                    other => format!("{other:?}"),
                };
                out.push(format!(
                    "{kind}{} {} {src} at {} dur {} in {} on {} speed {:?}",
                    i + 1,
                    c.name,
                    c.range.start,
                    c.range.duration,
                    c.source_in,
                    c.enabled,
                    c.speed
                ));
            }
            for x in &t.transitions {
                out.push(format!(
                    "{kind}{} {:?} {:?}->{:?} {} {}",
                    i + 1,
                    x.kind,
                    pos(x.from),
                    pos(x.to),
                    x.duration,
                    x.before_cut
                ));
            }
        }
    }
    for m in &tl.markers {
        out.push(format!("marker {} {} {} {:?} {}", m.frame, m.duration, m.name, m.color, m.note));
    }
    out
}

/// The reference timelines each format carries in full.
pub const CARRIED: [(Format, &[&str]); 3] = [
    (Format::Otio, &["cuts", "dissolves", "multitrack", "umbra_only"]),
    (Format::Edl, &["cuts", "dissolves"]),
    (Format::Fcpxml, &["cuts", "dissolves", "multitrack"]),
];

/// `summary` of the original as it should come back through `format`: FCPXML has no marker
/// colours (reported on export), so they come back blue.
#[must_use]
pub fn expected(format: Format, mut lines: Vec<String>) -> Vec<String> {
    if format == Format::Fcpxml {
        for l in lines.iter_mut().filter(|l| l.starts_with("marker")) {
            *l = l.replace("Red", "Blue");
        }
    }
    lines
}
