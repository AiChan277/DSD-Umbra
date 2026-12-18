//! VG-EDT-004 reference timelines and their round trips through every format.

use super::reference::{reference, summary};
use super::*;
use crate::project::Project;

fn round_trip(name: &str, format: Format) -> CoreResult<Report> {
    let mut p = reference()?;
    let tl = p
        .timelines
        .iter()
        .find(|t| t.name == name)
        .map(|t| t.id)
        .ok_or_else(|| CoreError::NotFound(name.into()))?;
    let (text, mut report) = export(&p, tl, format)?;
    let media_before = p.media_pool.items.len();
    let (back, import_report) = import(&mut p, &text, format, "imported")?;
    report.unsupported.extend(import_report.unsupported);
    assert_eq!(
        p.media_pool.items.len(),
        media_before,
        "{name} {format:?}: media resolved by path\n{text}"
    );
    let (a, b) = (p.timeline(tl), p.timeline(back));
    let (Some(a), Some(b)) = (a, b) else { return Err(CoreError::NotFound("timeline".into())) };
    let want = super::reference::expected(format, summary(&p, a));
    assert_eq!(want, summary(&p, b), "{name} through {format:?}\n{text}");
    Ok(report)
}

#[test]
fn interchange_otio_round_trips_every_reference_timeline() -> CoreResult<()> {
    for name in ["cuts", "dissolves", "multitrack", "umbra_only"] {
        let r = round_trip(name, Format::Otio)?;
        assert!(r.unsupported.is_empty(), "{name}: {:?}", r.unsupported);
    }
    Ok(())
}

#[test]
fn interchange_edl_round_trips_cuts_and_dissolves() -> CoreResult<()> {
    for name in ["cuts", "dissolves"] {
        let r = round_trip(name, Format::Edl)?;
        assert!(r.unsupported.is_empty(), "{name}: {:?}", r.unsupported);
    }
    Ok(())
}

#[test]
fn interchange_fcpxml_round_trips_cuts_dissolves_and_lanes() -> CoreResult<()> {
    for name in ["cuts", "dissolves", "multitrack"] {
        let r = round_trip(name, Format::Fcpxml)?;
        let colours = r.unsupported.iter().all(|l| l.contains("marker colours"));
        assert!(colours, "{name}: {:?}", r.unsupported);
    }
    Ok(())
}

#[test]
fn interchange_reports_what_a_format_cannot_carry() -> CoreResult<()> {
    let p = reference()?;
    let umbra = p
        .timelines
        .iter()
        .find(|t| t.name == "umbra_only")
        .map(|t| t.id)
        .ok_or_else(|| CoreError::NotFound("t".into()))?;
    let (_, r) = export(&p, umbra, Format::Edl)?;
    assert!(r.unsupported.iter().any(|l| l.contains("generators")), "{r:?}");
    assert!(r.unsupported.iter().any(|l| l.contains("marker durations")), "{r:?}");
    let multi = p
        .timelines
        .iter()
        .find(|t| t.name == "multitrack")
        .map(|t| t.id)
        .ok_or_else(|| CoreError::NotFound("t".into()))?;
    let (_, r) = export(&p, multi, Format::Edl)?;
    assert!(r.unsupported.iter().any(|l| l.contains("above V1")), "{r:?}");
    // An unknown element is listed, never dropped silently.
    let mut q = Project::new("q");
    let fcp = "<fcpxml version=\"1.10\"><resources><format id=\"r1\" frameDuration=\"1/24s\"/></resources><library><event><project name=\"p\"><sequence format=\"r1\" tcStart=\"0s\"><spine><title name=\"t\" offset=\"0s\" duration=\"1s\"/></spine></sequence></project></event></library></fcpxml>";
    let (_, r) = import(&mut q, fcp, Format::Fcpxml, "x")?;
    assert_eq!(r.unsupported, vec!["FCPXML element title is not read".to_owned()]);
    Ok(())
}

#[test]
fn drop_frame_timecode_parses_back() {
    for f in [0, 1799, 1800, 17_982, 107_892, 1_000_000] {
        let tc = crate::time::timecode(f, Rational::FPS_29_97);
        assert_eq!(crate::project::parse_smpte_frames(&tc, Rational::FPS_29_97), Some(f), "{tc}");
    }
}
