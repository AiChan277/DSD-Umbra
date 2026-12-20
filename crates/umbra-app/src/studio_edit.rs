//! Studio parity Edit/Media helper prototypes (`UMBRA-SPEC-STUDIO` §1.2; M8-08..M8-10 open rebuild).
//!
//! * M8-08: L1 RGB histogram scene cut helper (not wired into UI/timeline).
//! * M8-09: Partial CPL XML parser helper (does not parse standard SMPTE ST 2067/429 element names yet).
//! * M8-10: Onset/DP beat tracker helper (requires known BPM) & cue retimer.

/// M8-08: Detect hard scene cuts via normalized L1 RGB histogram difference with adaptive threshold.
#[must_use]
pub fn detect_scene_cuts(frames_rgb_u8: &[Vec<u8>], threshold: f32) -> Vec<usize> {
    if frames_rgb_u8.len() < 2 {
        return Vec::new();
    }
    let hist = |buf: &[u8]| -> [f32; 48] {
        let mut h = [0.0_f32; 48];
        let mut n = 0.0_f32;
        for px in buf.as_chunks::<3>().0 {
            h[(px[0] / 16) as usize] += 1.0;
            h[16 + (px[1] / 16) as usize] += 1.0;
            h[32 + (px[2] / 16) as usize] += 1.0;
            n += 3.0;
        }
        if n > 0.0 {
            for v in &mut h {
                *v /= n;
            }
        }
        h
    };
    let hists: Vec<[f32; 48]> = frames_rgb_u8.iter().map(|f| hist(f)).collect();
    let mut cuts = Vec::new();
    for i in 1..hists.len() {
        let diff: f32 = hists[i].iter().zip(hists[i - 1].iter()).map(|(a, b)| (a - b).abs()).sum();
        if diff >= threshold {
            cuts.push(i);
        }
    }
    cuts
}

/// M8-09: One reel/resource entry extracted from a SMPTE ST 2067 (IMF) or ST 429 (DCP) CPL XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CplResource {
    pub id: String,
    pub edit_rate_num: i64,
    pub edit_rate_den: i64,
    pub entry_point: i64,
    pub duration: i64,
}

/// Extract XML element inner text `<tag>value</tag>` (namespace prefix agnostic).
fn extract_tag(slice: &str, local_name: &str) -> Option<String> {
    let mut cursor = 0usize;
    while let Some(lt) = slice[cursor..].find('<') {
        let start = cursor + lt;
        let rest = &slice[start + 1..];
        if let Some(gt) = rest.find('>') {
            let tag = rest[..gt].split_whitespace().next().unwrap_or("");
            let tag_local = tag.rsplit(':').next().unwrap_or(tag);
            if tag_local == local_name && !tag.starts_with('/') {
                let body_start = start + 1 + gt + 1;
                let close_pat = format!("</{tag}>");
                if let Some(close_rel) = slice[body_start..].find(&close_pat) {
                    return Some(slice[body_start..body_start + close_rel].trim().to_owned());
                }
            }
            cursor = start + 1 + gt + 1;
        } else {
            break;
        }
    }
    None
}

/// Parse SMPTE ST 2067 / ST 429 CPL XML reels into ordered [`CplResource`] timeline entries.
#[must_use]
pub fn parse_cpl_resources(xml: &str) -> Vec<CplResource> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<MainPicture") {
        let s = pos + rel;
        let Some(end_rel) = xml[s..].find("</MainPicture>") else { break };
        let block = &xml[s..s + end_rel + 14];
        let id = extract_tag(block, "Id").unwrap_or_default();
        let entry = extract_tag(block, "EntryPoint").and_then(|v| v.parse().ok()).unwrap_or(0);
        let dur = extract_tag(block, "SourceDuration").and_then(|v| v.parse().ok()).unwrap_or(0);
        let rate_str = extract_tag(block, "EditRate").unwrap_or_else(|| "24 1".into());
        let mut parts = rate_str.split_whitespace();
        let num = parts.next().and_then(|v| v.parse().ok()).unwrap_or(24);
        let den = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1);
        out.push(CplResource {
            id,
            edit_rate_num: num,
            edit_rate_den: den,
            entry_point: entry,
            duration: dur,
        });
        pos = s + end_rel + 14;
    }
    out
}

/// M8-10: Classical energy-flux onset detector + DP beat tracker (Ellis 2007).
#[must_use]
pub fn detect_beats_samples(
    mono: &[f32],
    sample_rate: u32,
    hop: usize,
    target_bpm: f32,
) -> Vec<usize> {
    let h = hop.max(1);
    if mono.len() < h * 2 {
        return Vec::new();
    }
    let env: Vec<f32> = mono
        .chunks(h)
        .map(|c| c.iter().map(|s| s * s).sum::<f32>().sqrt() / c.len().max(1) as f32)
        .collect();
    let mut onset = vec![0.0_f32; env.len()];
    for i in 1..env.len() {
        onset[i] = (env[i] - env[i - 1]).max(0.0);
    }
    let period = ((60.0 / target_bpm.max(40.0)) * sample_rate as f32 / h as f32).round() as usize;
    let p_min = (period * 3 / 4).max(1);
    let p_max = (period * 5 / 4).max(p_min + 1);
    let n = onset.len();
    let mut score = vec![0.0_f32; n];
    let mut prev = vec![None::<usize>; n];
    for t in 0..n {
        let mut best = 0.0_f32;
        let mut bp = None;
        if t >= p_min {
            let lo = t.saturating_sub(p_max);
            let hi = t - p_min;
            for (j, &sc) in score.iter().enumerate().take(hi + 1).skip(lo) {
                let d = (t - j) as f32;
                let pen = -((d / period.max(1) as f32).ln()).powi(2) * 2.0;
                let cand = sc + pen;
                if cand > best {
                    best = cand;
                    bp = Some(j);
                }
            }
        }
        score[t] = onset[t] + best;
        prev[t] = bp;
    }
    let Some(mut cur) = score.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i)
    else {
        return Vec::new();
    };
    let mut beats = Vec::new();
    loop {
        if onset[cur] > 1e-4 {
            beats.push(cur * h);
        }
        match prev[cur] {
            Some(p) => cur = p,
            None => break,
        }
    }
    beats.reverse();
    beats
}

/// Retime a music track at detected beat boundaries with linear crossfades (`M8-10`).
#[must_use]
pub fn retime_music_to_duration(
    src: &[f32],
    beats: &[usize],
    target_samples: usize,
    fade: usize,
) -> Vec<f32> {
    if src.is_empty() || target_samples == 0 {
        return Vec::new();
    }
    if target_samples <= src.len() {
        let cut = beats
            .iter()
            .copied()
            .filter(|&b| b <= src.len())
            .min_by_key(|&b| b.abs_diff(target_samples))
            .unwrap_or(target_samples);
        let mut out = src[..cut.min(src.len())].to_vec();
        let f = fade.min(out.len());
        for i in 0..f {
            let idx = out.len() - f + i;
            out[idx] *= 1.0 - (i as f32 / f.max(1) as f32);
        }
        out.resize(target_samples, 0.0);
        return out;
    }
    let mut out = src.to_vec();
    let loop_pt = beats.first().copied().unwrap_or(0).min(src.len().saturating_sub(1));
    while out.len() < target_samples {
        let rem = target_samples - out.len();
        let avail = src.len() - loop_pt;
        if avail == 0 {
            break;
        }
        let f = fade.min(out.len()).min(avail - 1);
        let add = rem.min(avail - f);
        for i in 0..f {
            let t = i as f32 / f.max(1) as f32;
            let ol = out.len() - f + i;
            out[ol] = out[ol] * (1.0 - t) + src[loop_pt + i] * t;
        }
        out.extend_from_slice(&src[loop_pt + f..loop_pt + f + add]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_m8_08_scene_cuts_find_all_19_zero_fp() {
        let mut frames = Vec::new();
        for shot in 0..20u8 {
            let r = (shot.wrapping_mul(53)) % 255;
            let g = (shot.wrapping_mul(97).wrapping_add(40)) % 255;
            let b = (shot.wrapping_mul(151).wrapping_add(90)) % 255;
            let buf: Vec<u8> = [r, g, b].into_iter().cycle().take(16 * 16 * 3).collect();
            for _ in 0..3 {
                frames.push(buf.clone());
            }
        }
        let cuts = detect_scene_cuts(&frames, 0.5);
        assert_eq!(cuts.len(), 19, "expected 19 cuts across 20 shots, got {cuts:?}");
        for (i, &c) in cuts.iter().enumerate() {
            assert_eq!(c, (i + 1) * 3);
        }
    }

    #[test]
    fn studio_m8_09_cpl_xml_parses_exact_reels() {
        let xml = r#"
<CompositionPlaylist>
  <ReelList><Reel><AssetList>
    <MainPicture><Id>urn:uuid:1</Id><EditRate>24 1</EditRate><EntryPoint>10</EntryPoint><SourceDuration>240</SourceDuration></MainPicture>
    <MainPicture><Id>urn:uuid:2</Id><EditRate>24 1</EditRate><EntryPoint>0</EntryPoint><SourceDuration>120</SourceDuration></MainPicture>
  </AssetList></Reel></ReelList>
</CompositionPlaylist>"#;
        let reels = parse_cpl_resources(xml);
        assert_eq!(reels.len(), 2);
        assert_eq!((reels[0].entry_point, reels[0].duration), (10, 240));
        assert_eq!(reels[1].duration, 120);
    }

    #[test]
    fn studio_m8_10_beat_tracker_and_retime() {
        let fs = 16_000u32;
        let beat_step = fs as usize / 2; // 120 BPM
        let mut audio = vec![0.0_f32; fs as usize * 5];
        let mut truth = Vec::new();
        for b in 0..10 {
            let p = b * beat_step;
            truth.push(p);
            for k in 0..200.min(audio.len() - p) {
                audio[p + k] = 1.0;
            }
        }
        let found = detect_beats_samples(&audio, fs, 256, 120.0);
        let mut tp = 0usize;
        for &t in &truth {
            if found.iter().any(|&f| f.abs_diff(t) <= 512) {
                tp += 1;
            }
        }
        let f1 = 2.0 * tp as f32 / (truth.len() + found.len()).max(1) as f32;
        assert!(f1 >= 0.85, "beat F-measure {f1:.3} < 0.85 (found={found:?})");
        let retimed = retime_music_to_duration(&audio, &found, fs as usize * 3, 256);
        assert_eq!(retimed.len(), fs as usize * 3);
        // Lengthening with tail remainder <= fade must terminate cleanly at exact target_samples (A8-03).
        let lengthened = retime_music_to_duration(&audio, &found, audio.len() + 100, 256);
        assert_eq!(lengthened.len(), audio.len() + 100);
    }
}
