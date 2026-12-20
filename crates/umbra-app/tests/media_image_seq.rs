//! `M2-08` image sequence verification tests (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.3, §6.3):
//! - OpenEXR `f32` (`Uncompressed`, `PIZ`, `ZIP16`) bit-exact round-trip + `chromaticities`
//! - OpenEXR `f16` (`PIZ`, `ZIP16`, `DWAA`) precision round-trip + `chromaticities`
//! - PNG 8-bit and 16-bit RGB/RGBA exact round-trip (endian-safe `u16` full range)
//! - Sequence pattern detection (`%0Nd`, `####`, member paths) and gap reporting against real
//!   and temporary sequences (with clean-up of temp files).

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use half::f16;
use umbra_app::image_seq::{
    ExrChromaticities, ExrCompression, ExrPixelFormat, ExrPixels, ImageSeqError, PngImage,
    PngPixels, SequenceFrameImage, decode_cineon, inspect_image_sequence, read_cineon_header,
    read_exr_rgba, read_image_frame, read_png, write_exr_rgba, write_png,
};

fn test_temp_dir(tag: &str) -> Result<PathBuf, Box<dyn Error>> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir =
        std::env::temp_dir().join(format!("umbra_m208_{tag}_{}_{}", std::process::id(), nanos));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn synthetic_hdr_rgba_f32(width: usize, height: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let u = (x as f32) / (width.max(1) as f32);
            let v = (y as f32) / (height.max(1) as f32);
            // Include sub-zero wide-gamut values, scene-referred highlights > 1.0, and smooth gradients.
            let r = -0.125 + u * 6.5;
            let g = 0.015 + v * 3.25;
            let b = (u * v) * 12.0;
            let a = ((x + y) % 17) as f32 / 16.0;
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    out
}

#[test]
fn exr_float_roundtrip_is_bit_exact_with_chromaticities() -> Result<(), Box<dyn Error>> {
    let dir = test_temp_dir("exr_f32")?;
    let width = 32usize;
    let height = 24usize;
    let src = synthetic_hdr_rgba_f32(width, height);
    let src_bits: Vec<u32> = src.iter().map(|f| f.to_bits()).collect();

    let presets = [
        (ExrCompression::Uncompressed, ExrChromaticities::uwg(), "uncompressed_uwg.exr"),
        (ExrCompression::Zip16, ExrChromaticities::rec2020(), "zip16_rec2020.exr"),
        (ExrCompression::Piz, ExrChromaticities::aces_ap1(), "piz_ap1.exr"),
    ];

    for (compression, chrom, name) in presets {
        let path = dir.join(name);
        write_exr_rgba(
            &path,
            width,
            height,
            compression,
            Some(chrom),
            &ExrPixels::Float(src.clone()),
        )?;
        let decoded = read_exr_rgba(&path)?;
        assert_eq!(decoded.width, width);
        assert_eq!(decoded.height, height);
        assert_eq!(decoded.compression, compression);
        assert_eq!(decoded.pixels.format(), ExrPixelFormat::Float);
        let decoded_chrom = decoded.chromaticities.ok_or("missing EXR chromaticities")?;
        assert!(decoded_chrom.approx_eq(&chrom, 1e-6));

        let decoded_bits = decoded.float_bits().ok_or("expected f32 EXR storage")?;
        assert_eq!(decoded_bits, src_bits, "f32 EXR `{name}` was not bit-exact");
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn exr_half_roundtrip_piz_zip16_and_dwaa() -> Result<(), Box<dyn Error>> {
    let dir = test_temp_dir("exr_f16")?;
    let width = 48usize;
    let height = 32usize;
    let src_f32 = synthetic_hdr_rgba_f32(width, height);
    let src_half: Vec<f16> = src_f32.iter().copied().map(f16::from_f32).collect();
    let src_bits: Vec<u16> = src_half.iter().map(|h| h.to_bits()).collect();

    for (compression, chrom, name) in [
        (ExrCompression::Zip16, ExrChromaticities::rec709(), "zip16_f16.exr"),
        (ExrCompression::Piz, ExrChromaticities::uwg(), "piz_f16.exr"),
    ] {
        let path = dir.join(name);
        write_exr_rgba(
            &path,
            width,
            height,
            compression,
            Some(chrom),
            &ExrPixels::Half(src_half.clone()),
        )?;
        let decoded = read_exr_rgba(&path)?;
        assert_eq!(decoded.pixels.format(), ExrPixelFormat::Half);
        assert_eq!(decoded.compression, compression);
        let decoded_chrom = decoded.chromaticities.ok_or("missing EXR chromaticities")?;
        assert!(decoded_chrom.approx_eq(&chrom, 1e-6));
        let decoded_bits = decoded.half_bits().ok_or("expected f16 EXR storage")?;
        assert_eq!(decoded_bits, src_bits, "lossless f16 `{name}` bits differed");
    }

    // DWAA is DCT-lossy on RGB while preserving half-precision format, lossless alpha, and chromaticities.
    let dwaa_path = dir.join("dwaa_f16.exr");
    // Use bounded [0, 1] smooth ramp for DWAA quality bound check so DCT rings cleanly.
    let smooth_f32: Vec<f32> = (0..(width * height * 4))
        .map(|i| {
            let px = i / 4;
            let ch = i % 4;
            let x = (px % width) as f32 / (width as f32);
            let y = (px / width) as f32 / (height as f32);
            match ch {
                0 => x * 0.8 + 0.1,
                1 => y * 0.8 + 0.1,
                2 => (x + y) * 0.4 + 0.1,
                _ => 1.0,
            }
        })
        .collect();
    let smooth_half: Vec<f16> = smooth_f32.iter().copied().map(f16::from_f32).collect();
    let chrom = ExrChromaticities::p3_d65();
    write_exr_rgba(
        &dwaa_path,
        width,
        height,
        ExrCompression::Dwaa(Some(45.0)),
        Some(chrom),
        &ExrPixels::Half(smooth_half.clone()),
    )?;
    let dwaa_decoded = read_exr_rgba(&dwaa_path)?;
    assert_eq!(dwaa_decoded.pixels.format(), ExrPixelFormat::Half);
    assert!(matches!(dwaa_decoded.compression, ExrCompression::Dwaa(_)));
    assert!(
        dwaa_decoded.chromaticities.ok_or("missing DWAA chromaticities")?.approx_eq(&chrom, 1e-6)
    );
    let dwaa_f32 = dwaa_decoded.to_rgba32f();
    let max_err = smooth_half
        .iter()
        .zip(dwaa_f32.iter())
        .map(|(a, b)| (a.to_f32() - *b).abs())
        .fold(0.0f32, f32::max);
    assert!(max_err < 0.05, "DWAA max abs error too large: {max_err}");

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn png_8bit_and_16bit_rgb_and_rgba_roundtrip_is_exact() -> Result<(), Box<dyn Error>> {
    let dir = test_temp_dir("png_exact")?;
    let w = 16u32;
    let h = 12u32;
    let n_px = (w * h) as usize;

    let rgb8: Vec<u8> = (0..(n_px * 3)).map(|i| ((i * 7) % 256) as u8).collect();
    let rgba8: Vec<u8> = (0..(n_px * 4)).map(|i| ((i * 11 + 3) % 256) as u8).collect();

    // Cover full 0..=65535 range including endian-sensitive low/high byte differences (e.g. 0x0102).
    let rgb16: Vec<u16> =
        (0..(n_px * 3)).map(|i| ((i as u32 * 347 + 13) & 0xFFFF) as u16).collect();
    let rgba16: Vec<u16> =
        (0..(n_px * 4)).map(|i| ((i as u32 * 509 + 65500) & 0xFFFF) as u16).collect();

    let cases = [
        ("rgb8.png", PngPixels::Rgb8(rgb8)),
        ("rgba8.png", PngPixels::Rgba8(rgba8)),
        ("rgb16.png", PngPixels::Rgb16(rgb16)),
        ("rgba16.png", PngPixels::Rgba16(rgba16)),
    ];

    for (name, pixels) in cases {
        let path = dir.join(name);
        let img = PngImage { width: w, height: h, pixels };
        write_png(&path, &img)?;
        let decoded = read_png(&path)?;
        assert_eq!(decoded, img, "PNG `{name}` round-trip was not exact");
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn sequence_detection_gap_reporting_and_frame_read() -> Result<(), Box<dyn Error>> {
    // 1. Verify existing generated 48-frame PNG test fixture if present in workspace.
    let fixture_dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-media/png_seq");
    if fixture_dir.is_dir() {
        let pattern = fixture_dir.join("frame_%04d.png");
        let spec = inspect_image_sequence(&pattern)?;
        assert!(!spec.has_gaps(), "expected complete PNG sequence fixture: {}", spec.gap_report());
        assert_eq!(spec.frames.len(), 48);
        let first = read_image_frame(&spec.frames[0].path)?;
        assert!(matches!(first, SequenceFrameImage::Png(_)));
        assert!(first.width() > 0 && first.height() > 0);
    }

    // 2. Write an EXR sequence with intentional frame gaps and inspect via both #### and member path.
    let dir = test_temp_dir("exr_seq_gaps")?;
    let present_frames = [1001u64, 1002, 1004, 1005, 1009, 1010];
    for frame in present_frames {
        let path = dir.join(format!("comp_{frame:04}.exr"));
        let val = frame as f32 / 1000.0;
        let pixels = ExrPixels::Float([val, 0.5, 0.25, 1.0].repeat(4 * 4));
        write_exr_rgba(
            &path,
            4,
            4,
            ExrCompression::Zip16,
            Some(ExrChromaticities::uwg()),
            &pixels,
        )?;
    }

    let spec = inspect_image_sequence(&dir.join("comp_####.exr"))?;
    assert_eq!(spec.start_frame, 1001);
    assert_eq!(spec.end_frame, 1010);
    assert_eq!(spec.missing_frames, vec![1003, 1006, 1007, 1008]);
    assert!(spec.has_gaps());
    assert!(spec.gap_report().contains("1003, 1006-1008"));

    let member_spec = inspect_image_sequence(&dir.join("comp_1009.exr"))?;
    assert_eq!(member_spec.frames.len(), 6);
    let frame_1009 =
        read_image_frame(member_spec.existing_frame_path(1009).ok_or("missing 1009")?)?;
    assert_eq!(frame_1009.width(), 4);
    assert_eq!(frame_1009.height(), 4);
    let px = frame_1009.to_rgba32f();
    assert!((px[0] - 1.009).abs() < 1e-6);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// A Cineon frame of `codes` (RGB 10-bit, packing 5) with the generic header fields Umbra reads.
fn synthetic_cineon(w: u32, h: u32, codes: &[[u16; 3]], big_endian: bool, packing: u8) -> Vec<u8> {
    let put = |b: &mut Vec<u8>, o: usize, v: u32| {
        let bytes = if big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
        b[o..o + 4].copy_from_slice(&bytes);
    };
    let mut b = vec![0u8; 1024];
    put(&mut b, 0, 0x802A_5FD7);
    put(&mut b, 4, 1024);
    b[193] = 3;
    for ch in 0..3 {
        let o = 196 + ch * 28;
        b[o + 1] = ch as u8 + 1;
        b[o + 2] = 10;
        put(&mut b, o + 4, w);
        put(&mut b, o + 8, h);
    }
    b[681] = packing;
    for c in codes {
        let v = (u32::from(c[0]) << 22) | (u32::from(c[1]) << 12) | (u32::from(c[2]) << 2);
        b.extend(if big_endian { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    b
}

#[test]
fn cineon_decodes_exact_code_values_in_both_byte_orders() -> Result<(), Box<dyn Error>> {
    let codes = [
        [0, 95, 685],
        [1023, 512, 1],
        [445, 0, 1023],
        [7, 8, 9],
        [100, 200, 300],
        [1022, 1021, 1020],
    ];
    let want: Vec<u16> = codes.iter().flatten().map(|&c| (c << 6) | (c >> 4)).collect();
    let dir = test_temp_dir("cineon")?;
    for big in [true, false] {
        let bytes = synthetic_cineon(3, 2, &codes, big, 5);
        let img = decode_cineon(&bytes)?;
        assert_eq!((img.width, img.height), (3, 2));
        assert_eq!(img.pixels, PngPixels::Rgb16(want.clone()), "big endian {big}");
        let path = dir.join(format!("frame_{}.cin", u8::from(big)));
        fs::write(&path, &bytes)?;
        assert_eq!(read_cineon_header(&path)?.width, 3);
        let SequenceFrameImage::Png(p) = read_image_frame(&path)? else {
            return Err("Cineon must decode to the 16-bit display-referred path".into());
        };
        assert_eq!(p, img);
    }
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cineon_rejects_unsupported_layouts() {
    let tight = synthetic_cineon(1, 1, &[[1, 2, 3]], true, 0);
    let err = decode_cineon(&tight).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("packing 0 (Umbra reads 5)"), "{err}");
    let mut short = synthetic_cineon(4, 4, &[[1, 2, 3]], true, 5);
    short.truncate(1030);
    assert!(matches!(decode_cineon(&short), Err(ImageSeqError::BufferLengthMismatch { .. })));
    assert!(decode_cineon(b"not a cineon file").is_err());
}

/// The real sample sequence when `UMBRA_CINEON_SAMPLES` names its folder (unset on CI).
#[test]
fn cineon_sample_sequence_when_available() -> Result<(), Box<dyn Error>> {
    let Some(dir) = std::env::var_os("UMBRA_CINEON_SAMPLES") else {
        eprintln!("SKIPPED Cineon sample parity (UMBRA_CINEON_SAMPLES unset)");
        return Ok(());
    };
    let mut frames: Vec<PathBuf> = fs::read_dir(PathBuf::from(dir))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cin")))
        .collect();
    frames.sort();
    let first = frames.first().ok_or("no .cin files")?;
    let spec = inspect_image_sequence(first)?;
    assert_eq!(spec.frames.len(), frames.len(), "one clip covering every frame");
    let h = read_cineon_header(first)?;
    let img = read_image_frame(first)?;
    assert_eq!((img.width(), img.height()), (h.width as usize, h.height as usize));
    eprintln!("[M3-19] {} frames, {}x{} 10-bit", frames.len(), h.width, h.height);
    Ok(())
}
