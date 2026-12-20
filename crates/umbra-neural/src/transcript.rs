//! Text-based transcript editing & IntelliScript alignment (`UMBRA-SPEC-STUDIO` §1.2; M9-02, M9-11).

use crate::subtitles::WordToken;

/// Transcript storing timestamped words with search, In/Out mapping, and ripple-delete ranges.
#[derive(Debug, Clone, Default)]
pub struct Transcript {
    pub words: Vec<WordToken>,
}

impl Transcript {
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<usize> {
        let q = query.to_ascii_lowercase();
        self.words
            .iter()
            .enumerate()
            .filter(|(_, w)| w.text.to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    /// Map a word index span `[start_word, end_word]` (inclusive) to exact frame `(in_frame, out_frame)`.
    #[must_use]
    pub fn range_to_frames(
        &self,
        start_word: usize,
        end_word: usize,
        fps: f64,
    ) -> Option<(i64, i64)> {
        let a = self.words.get(start_word)?;
        let b = self.words.get(end_word)?;
        if end_word < start_word {
            return None;
        }
        Some(((a.start_sec * fps).round() as i64, (b.end_sec * fps).round() as i64))
    }

    /// Ripple-delete word range `[start_word, end_word]`, returning removed frame span `(in, out)`.
    pub fn ripple_delete_range(
        &mut self,
        start_word: usize,
        end_word: usize,
        fps: f64,
    ) -> Option<(i64, i64)> {
        let (f_in, f_out) = self.range_to_frames(start_word, end_word, fps)?;
        let removed_dur = self.words[end_word].end_sec - self.words[start_word].start_sec;
        self.words.drain(start_word..=end_word);
        for w in self.words.iter_mut().skip(start_word) {
            w.start_sec -= removed_dur;
            w.end_sec -= removed_dur;
        }
        Some((f_in, f_out))
    }
}

/// M9-11: Align takes against script lines by Jaccard token overlap and assemble best takes in order.
#[must_use]
pub fn intelliscript_assemble(script_lines: &[&str], takes: &[(&str, &str)]) -> Vec<String> {
    let tokenize = |s: &str| -> Vec<String> {
        s.split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase())
            .filter(|w| !w.is_empty())
            .collect()
    };
    script_lines
        .iter()
        .filter_map(|line| {
            let ltoks = tokenize(line);
            takes
                .iter()
                .max_by(|a, b| {
                    let score = |txt: &str| {
                        let ttoks = tokenize(txt);
                        let inter = ltoks.iter().filter(|w| ttoks.contains(w)).count();
                        inter as f64 / (ltoks.len() + ttoks.len() - inter).max(1) as f64
                    };
                    score(a.1).total_cmp(&score(b.1))
                })
                .map(|(id, _)| (*id).to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_02_transcript_ripple_delete_frame_accurate() {
        let mut tr = Transcript {
            words: vec![
                WordToken { text: "Hello".into(), start_sec: 0.0, end_sec: 0.5 },
                WordToken { text: "um".into(), start_sec: 0.5, end_sec: 1.0 },
                WordToken { text: "world".into(), start_sec: 1.0, end_sec: 1.5 },
            ],
        };
        assert_eq!(tr.search("um"), vec![1]);
        let cut = tr.ripple_delete_range(1, 1, 24.0);
        assert_eq!(cut, Some((12, 24)));
        assert_eq!(tr.words.len(), 2);
        assert!((tr.words[1].start_sec - 0.5).abs() < 1e-9);
    }

    #[test]
    fn m9_11_intelliscript_assembles_three_takes_in_order() {
        let script = ["good morning everyone", "welcome to the studio", "let us begin"];
        let takes = [
            ("take_3", "let us begin now"),
            ("take_1", "good morning everyone today"),
            ("take_2", "welcome to the studio friends"),
        ];
        assert_eq!(intelliscript_assemble(&script, &takes), vec!["take_1", "take_2", "take_3"]);
    }
}
