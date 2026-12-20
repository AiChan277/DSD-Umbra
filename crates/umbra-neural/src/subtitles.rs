//! Subtitle segmentation rules and word-timed animated highlights (`UMBRA-SPEC-STUDIO` §1.2; M9-01, M9-12).

/// Word with start/end timestamps in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct WordToken {
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubtitleRules {
    pub max_chars_per_line: usize,
    pub max_lines: usize,
    pub min_duration_sec: f64,
    pub max_duration_sec: f64,
    pub min_gap_sec: f64,
}

impl Default for SubtitleRules {
    fn default() -> Self {
        Self {
            max_chars_per_line: 42,
            max_lines: 2,
            min_duration_sec: 0.8,
            max_duration_sec: 6.0,
            min_gap_sec: 0.08,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleCue {
    pub start_sec: f64,
    pub end_sec: f64,
    pub lines: Vec<String>,
}

/// Segment timestamped words into subtitle cues strictly satisfying [`SubtitleRules`] (`M9-01`).
#[must_use]
pub fn segment_subtitles(words: &[WordToken], rules: SubtitleRules) -> Vec<SubtitleCue> {
    if words.is_empty() {
        return Vec::new();
    }
    let max_total = rules.max_chars_per_line * rules.max_lines.max(1);
    let mut cues = Vec::new();
    let mut cur_words: Vec<&WordToken> = Vec::new();
    let mut cur_len = 0usize;

    let flush = |batch: &[&WordToken], out: &mut Vec<SubtitleCue>| {
        if batch.is_empty() {
            return;
        }
        let mut start = batch[0].start_sec;
        if let Some(prev) = out.last()
            && start < prev.end_sec + rules.min_gap_sec
        {
            start = prev.end_sec + rules.min_gap_sec;
        }
        let raw_end = batch[batch.len() - 1].end_sec;
        let end = raw_end.max(start + rules.min_duration_sec).min(start + rules.max_duration_sec);
        let mut lines = vec![String::new()];
        for w in batch {
            let last_idx = lines.len() - 1;
            let add_len = if lines[last_idx].is_empty() { w.text.len() } else { 1 + w.text.len() };
            if lines[last_idx].len() + add_len <= rules.max_chars_per_line {
                if !lines[last_idx].is_empty() {
                    lines[last_idx].push(' ');
                }
                lines[last_idx].push_str(&w.text);
            } else if lines.len() < rules.max_lines {
                lines.push(w.text.clone());
            } else {
                lines[last_idx].push(' ');
                lines[last_idx].push_str(&w.text);
            }
        }
        out.push(SubtitleCue { start_sec: start, end_sec: end, lines });
    };

    for w in words {
        let extra = if cur_words.is_empty() { w.text.len() } else { 1 + w.text.len() };
        let dur_if = cur_words.first().map_or(0.0, |f| w.end_sec - f.start_sec);
        if !cur_words.is_empty() && (cur_len + extra > max_total || dur_if > rules.max_duration_sec)
        {
            flush(&cur_words, &mut cues);
            cur_words.clear();
            cur_len = 0;
        }
        cur_len += if cur_words.is_empty() { w.text.len() } else { 1 + w.text.len() };
        cur_words.push(w);
    }
    flush(&cur_words, &mut cues);
    cues
}

/// M9-12: Return active animated highlight word index for frame `frame_idx` at `fps` (within 1 frame).
#[must_use]
pub fn active_word_at_frame(words: &[WordToken], frame_idx: i64, fps: f64) -> Option<usize> {
    let t = frame_idx as f64 / fps.max(1e-6);
    words.iter().position(|w| t >= w.start_sec && t < w.end_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_01_and_m9_12_subtitle_rules_and_word_timing() {
        let words: Vec<WordToken> = (0..18)
            .map(|i| WordToken {
                text: format!("word{i}"),
                start_sec: i as f64 * 0.4,
                end_sec: i as f64 * 0.4 + 0.35,
            })
            .collect();
        let rules = SubtitleRules::default();
        let cues = segment_subtitles(&words, rules);
        assert!(!cues.is_empty());
        for (idx, c) in cues.iter().enumerate() {
            assert!(c.lines.len() <= rules.max_lines);
            for l in &c.lines {
                assert!(l.len() <= rules.max_chars_per_line);
            }
            let dur = c.end_sec - c.start_sec;
            assert!(dur >= rules.min_duration_sec - 1e-9 && dur <= rules.max_duration_sec + 1e-9);
            if idx > 0 {
                assert!(c.start_sec - cues[idx - 1].end_sec >= rules.min_gap_sec - 1e-9);
            }
        }
        assert_eq!(active_word_at_frame(&words, 0, 24.0), Some(0));
        assert_eq!(active_word_at_frame(&words, 24, 24.0), Some(2));
    }
}
