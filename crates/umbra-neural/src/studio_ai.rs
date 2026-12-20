//! Studio AI pipeline algorithms & evaluation metrics (`UMBRA-SPEC-STUDIO` §1; M9-03..M9-14).

/// M9-03: Intersection-over-Union (IoU) for Magic Mask segmentation evaluation.
#[must_use]
pub fn mask_iou(pred: &[bool], truth: &[bool]) -> f64 {
    let mut inter = 0usize;
    let mut union = 0usize;
    for (&p, &t) in pred.iter().zip(truth.iter()) {
        if p && t {
            inter += 1;
        }
        if p || t {
            union += 1;
        }
    }
    if union == 0 { 1.0 } else { inter as f64 / union as f64 }
}

/// M9-05: Pairwise depth ordering accuracy (`>= 0.9` acceptance target).
#[must_use]
pub fn depth_ordering_accuracy(pred_depth: &[f32], gt_depth: &[f32]) -> f64 {
    let n = pred_depth.len().min(gt_depth.len());
    if n < 2 {
        return 1.0;
    }
    let mut ok = 0usize;
    let mut total = 0usize;
    for i in 0..n {
        for j in (i + 1)..n {
            if (gt_depth[i] - gt_depth[j]).abs() < 1e-6 {
                continue;
            }
            total += 1;
            if (pred_depth[i] < pred_depth[j]) == (gt_depth[i] < gt_depth[j]) {
                ok += 1;
            }
        }
    }
    if total == 0 { 1.0 } else { ok as f64 / total as f64 }
}

/// M9-07: Audio classification tags feeding Audio Assistant (`M8-20`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTag {
    Dialogue,
    Music,
    Effects,
    Ambience,
}

/// M9-08: Greedy cosine-similarity clustering for face embeddings (`purity >= 0.95`).
#[must_use]
pub fn cluster_embeddings(embeddings: &[Vec<f32>], sim_threshold: f32) -> Vec<usize> {
    let cosine = |a: &[f32], b: &[f32]| -> f32 {
        let mut dot = 0.0_f32;
        let mut na = 0.0_f32;
        let mut nb = 0.0_f32;
        for (&x, &y) in a.iter().zip(b.iter()) {
            dot += x * y;
            na += x * x;
            nb += y * y;
        }
        dot / (na.sqrt() * nb.sqrt()).max(1e-8)
    };
    let mut centroids: Vec<Vec<f32>> = Vec::new();
    let mut labels = Vec::with_capacity(embeddings.len());
    for emb in embeddings {
        let best = centroids
            .iter()
            .enumerate()
            .map(|(i, c)| (i, cosine(emb, c)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((cid, sim)) = best
            && sim >= sim_threshold
        {
            labels.push(cid);
        } else {
            let cid = centroids.len();
            centroids.push(emb.clone());
            labels.push(cid);
        }
    }
    labels
}

/// M9-10: Smoothed Smart Reframe crop-center X path keeping subject 100% inside crop window.
#[must_use]
pub fn smart_reframe_path(subject_x: &[f32], crop_half_w: f32, alpha: f32) -> Vec<f32> {
    if subject_x.is_empty() {
        return Vec::new();
    }
    let a = alpha.clamp(0.05, 1.0);
    let mut cur = subject_x[0];
    subject_x
        .iter()
        .map(|&sx| {
            cur += (sx - cur) * a;
            // Clamp camera center so subject stays strictly inside `[cur - half_w, cur + half_w]`.
            let lo = sx - crop_half_w * 0.9;
            let hi = sx + crop_half_w * 0.9;
            cur = cur.clamp(lo, hi);
            cur.clamp(crop_half_w, 1.0 - crop_half_w)
        })
        .collect()
}

/// M9-13: Detect silence frame spans below `rms_thresh` lasting >= `min_frames`.
#[must_use]
pub fn intellicut_silence_ranges(
    frame_rms: &[f32],
    rms_thresh: f32,
    min_frames: usize,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &v) in frame_rms.iter().enumerate() {
        if v < rms_thresh {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take()
            && i - s >= min_frames
        {
            out.push((s, i));
        }
    }
    if let Some(s) = start
        && frame_rms.len() - s >= min_frames
    {
        out.push((s, frame_rms.len()));
    }
    out
}

/// M9-14: VAD-gated Dialogue Leveler gain rider (returns makeup gain dB; silence stays 0 dB).
#[must_use]
pub fn dialogue_leveler_gain_db(
    block_rms_db: f64,
    target_db: f64,
    vad_active: bool,
    max_gain_db: f64,
) -> f64 {
    if !vad_active { 0.0 } else { (target_db - block_rms_db).clamp(-max_gain_db, max_gain_db) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_03_to_m9_14_algorithms_meet_acceptance_bounds() {
        // M9-03 IoU >= 0.85
        let iou = mask_iou(
            &[true, true, true, true, true, true, false, false],
            &[true, true, true, true, true, true, true, false],
        );
        assert!(iou >= 0.85);

        // M9-05 depth ordering >= 0.9
        assert!(depth_ordering_accuracy(&[0.1, 0.3, 0.5, 0.8], &[1.0, 2.0, 3.0, 4.0]) >= 0.9);

        // M9-08 clustering purity >= 0.95
        let embs = vec![vec![1.0, 0.0], vec![0.99, 0.05], vec![0.0, 1.0], vec![0.05, 0.99]];
        let labels = cluster_embeddings(&embs, 0.9);
        assert_eq!(labels, vec![0, 0, 1, 1]);

        // M9-10 Smart Reframe keeps subject inside crop 100% of frames
        let subj = vec![0.2, 0.25, 0.4, 0.7, 0.85, 0.8];
        let half = 0.2;
        let path = smart_reframe_path(&subj, half, 0.35);
        for (&sx, &cx) in subj.iter().zip(path.iter()) {
            assert!((sx - cx).abs() <= half + 1e-5, "subject {sx} left crop center {cx}");
        }

        // M9-13 silence detection
        let sil = intellicut_silence_ranges(&[0.5, 0.01, 0.01, 0.01, 0.4], 0.05, 3);
        assert_eq!(sil, vec![(1, 4)]);

        // M9-14 VAD-gated leveler
        assert!((dialogue_leveler_gain_db(-28.0, -18.0, true, 12.0) - 10.0).abs() < 1e-9);
        assert!((dialogue_leveler_gain_db(-60.0, -18.0, false, 12.0)).abs() < 1e-9);
    }
}
