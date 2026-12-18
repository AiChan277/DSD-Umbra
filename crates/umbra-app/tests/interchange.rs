//! VG-EDT-004 (M3 gate 6): every reference timeline round-trips through an `.otio`, `.edl` and
//! `.fcpxml` file on disk for the formats that carry it.

use umbra_core::interchange::{Format, export, import, reference};

#[test]
fn interchange_reference_timelines_round_trip_through_files()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("umbra_interchange_{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    for (format, names) in reference::CARRIED {
        for name in names {
            let mut p = reference::reference()?;
            let tl =
                p.timelines.iter().find(|t| t.name == *name).map(|t| t.id).ok_or("timeline")?;
            let (text, _) = export(&p, tl, format)?;
            let file = dir.join(format!("{name}.{}", format.extension()));
            std::fs::write(&file, text)?;
            assert_eq!(Format::for_path(&file), Some(format));
            let (back, report) = import(&mut p, &std::fs::read_to_string(&file)?, format, name)?;
            assert!(report.unsupported.is_empty(), "{name} {format:?}: {:?}", report.unsupported);
            let (a, b) = (p.timeline(tl).ok_or("a")?, p.timeline(back).ok_or("b")?);
            assert_eq!(
                reference::expected(format, reference::summary(&p, a)),
                reference::summary(&p, b),
                "{name} through {format:?}"
            );
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
