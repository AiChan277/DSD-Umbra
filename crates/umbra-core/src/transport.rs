//! Viewer transport: JKL shuttle, frame stepping, In/Out marks and markers
//! (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` section 3.4, task M3-02).
//!
//! Pure state machine: the UI feeds key presses and releases and the elapsed time; playback
//! scheduling from the audio clock replaces the time source with M3-10.

/// Shuttle keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShuttleKey {
    J,
    K,
    L,
}

/// Fastest shuttle speed (EMAD 3.4).
pub const MAX_SHUTTLE: f64 = 64.0;
/// Speed while K is held and J or L is held (EMAD 3.4).
pub const SLOW_SPEED: f64 = 0.25;
/// How long J or L must stay down with K held before slow play starts (a tap only steps).
pub const HOLD_SECONDS: f64 = 0.25;

/// Transport state of one viewer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Transport {
    /// Current frame, `0..duration`.
    pub position: i64,
    /// Signed playback speed in multiples of real time (0 = stopped).
    pub speed: f64,
    /// Number of frames of the loaded clip.
    pub duration: i64,
    pub mark_in: Option<i64>,
    pub mark_out: Option<i64>,
    /// Marker frames, sorted and unique.
    pub markers: Vec<i64>,
    k_held: bool,
    /// J or L held while K is down, with the seconds it has been held.
    slow: Option<(ShuttleKey, f64)>,
    /// Sub-frame remainder of `advance`.
    frac: f64,
}

impl Transport {
    /// Transport for a clip of `duration` frames, parked on frame 0.
    #[must_use]
    pub fn new(duration: i64) -> Self {
        Self { duration: duration.max(0), ..Self::default() }
    }

    fn last_frame(&self) -> i64 {
        (self.duration - 1).max(0)
    }

    /// Key press (key repeat must not be forwarded).
    pub fn press(&mut self, key: ShuttleKey) {
        match key {
            ShuttleKey::K => {
                self.k_held = true;
                self.speed = 0.0;
                self.slow = None;
            }
            ShuttleKey::J | ShuttleKey::L if self.k_held => {
                self.step(if key == ShuttleKey::L { 1 } else { -1 });
                self.slow = Some((key, 0.0));
            }
            ShuttleKey::L => self.shuttle(1.0),
            ShuttleKey::J => self.shuttle(-1.0),
        }
    }

    /// Repeated presses in the playing direction double the speed up to 64x [ED20 p.53]; the other direction
    /// starts at 1x.
    fn shuttle(&mut self, dir: f64) {
        self.frac = 0.0;
        self.speed = if self.speed * dir > 0.0 {
            (self.speed * 2.0).clamp(-MAX_SHUTTLE, MAX_SHUTTLE)
        } else {
            dir
        };
    }

    /// Key release.
    pub fn release(&mut self, key: ShuttleKey) {
        match key {
            ShuttleKey::K => {
                self.k_held = false;
                self.slow = None;
                self.speed = 0.0;
            }
            _ => {
                if self.slow.is_some_and(|(k, _)| k == key) {
                    self.slow = None;
                    self.speed = 0.0;
                }
            }
        }
    }

    /// Space: play forward at 1x when stopped, stop when playing.
    pub fn toggle_play(&mut self) {
        self.speed = if self.speed == 0.0 { 1.0 } else { 0.0 };
        self.frac = 0.0;
    }

    /// Stop and move `delta` frames, clamped to the clip.
    pub fn step(&mut self, delta: i64) {
        self.speed = 0.0;
        self.frac = 0.0;
        self.position = (self.position + delta).clamp(0, self.last_frame());
    }

    /// Stop and park on `frame`, clamped to the clip.
    pub fn seek(&mut self, frame: i64) {
        self.step(frame - self.position);
    }

    /// Advance by `seconds` of wall time at `fps`; playback stops at either end of the clip.
    pub fn advance(&mut self, seconds: f64, fps: f64) {
        if let Some((key, held)) = &mut self.slow {
            *held += seconds;
            if *held >= HOLD_SECONDS {
                self.speed = if *key == ShuttleKey::L { SLOW_SPEED } else { -SLOW_SPEED };
            }
        }
        if self.speed == 0.0 {
            return;
        }
        let frames = self.speed * fps * seconds + self.frac;
        let whole = frames.trunc();
        self.frac = frames - whole;
        let target = self.position + whole as i64;
        self.position = target.clamp(0, self.last_frame());
        if target != self.position {
            self.speed = 0.0;
            self.frac = 0.0;
        }
    }

    /// I: In mark at the current frame (an Out before it is cleared).
    pub fn mark_in_here(&mut self) {
        self.mark_in = Some(self.position);
        if self.mark_out.is_some_and(|o| o < self.position) {
            self.mark_out = None;
        }
    }

    /// O: Out mark at the current frame (an In after it is cleared).
    pub fn mark_out_here(&mut self) {
        self.mark_out = Some(self.position);
        if self.mark_in.is_some_and(|i| i > self.position) {
            self.mark_in = None;
        }
    }

    /// M: marker at the current frame (a second press on the same frame keeps one marker).
    pub fn add_marker_here(&mut self) {
        if let Err(i) = self.markers.binary_search(&self.position) {
            self.markers.insert(i, self.position);
        }
    }

    /// Jump to the nearest marker after (`forward`) or before the current frame.
    pub fn goto_marker(&mut self, forward: bool) -> bool {
        let next = if forward {
            self.markers.iter().copied().find(|m| *m > self.position)
        } else {
            self.markers.iter().rev().copied().find(|m| *m < self.position)
        };
        next.map(|m| self.seek(m)).is_some()
    }

    /// Up/Down in the source viewer: previous/next of In, Out, start and end.
    pub fn goto_edit(&mut self, forward: bool) {
        let mut points = vec![0, self.last_frame()];
        points.extend(self.mark_in);
        points.extend(self.mark_out);
        points.sort_unstable();
        let target = if forward {
            points.into_iter().find(|p| *p > self.position)
        } else {
            points.into_iter().rev().find(|p| *p < self.position)
        };
        if let Some(t) = target {
            self.seek(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShuttleKey::{J, K, L};

    fn t() -> Transport {
        let mut t = Transport::new(10_000);
        t.seek(5_000);
        t
    }

    #[test]
    fn l_presses_double_forward_up_to_64x() {
        let mut t = t();
        let mut speeds = Vec::new();
        for _ in 0..8 {
            t.press(L);
            t.release(L);
            speeds.push(t.speed);
        }
        assert_eq!(speeds, [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 64.0]);
    }

    #[test]
    fn j_presses_double_reverse_up_to_64x() {
        let mut t = t();
        let mut speeds = Vec::new();
        for _ in 0..8 {
            t.press(J);
            t.release(J);
            speeds.push(t.speed);
        }
        assert_eq!(speeds, [-1.0, -2.0, -4.0, -8.0, -16.0, -32.0, -64.0, -64.0]);
    }

    #[test]
    fn opposite_key_starts_the_other_direction_at_1x() {
        let mut t = t();
        for _ in 0..3 {
            t.press(L);
        }
        assert_eq!(t.speed, 4.0);
        t.press(J);
        assert_eq!(t.speed, -1.0);
        t.press(L);
        assert_eq!(t.speed, 1.0);
    }

    #[test]
    fn k_stops() {
        let mut t = t();
        t.press(L);
        t.press(L);
        t.press(K);
        t.release(K);
        assert_eq!(t.speed, 0.0);
    }

    #[test]
    fn k_plus_l_and_k_plus_j_step_one_frame() {
        let mut t = t();
        t.press(K);
        t.press(L);
        t.release(L);
        assert_eq!(t.position, 5_001);
        t.press(J);
        t.release(J);
        t.press(J);
        t.release(J);
        assert_eq!(t.position, 4_999);
        assert_eq!(t.speed, 0.0);
    }

    #[test]
    fn k_held_with_l_held_plays_forward_at_quarter_speed() {
        let mut t = t();
        t.press(K);
        t.press(L);
        assert_eq!(t.position, 5_001, "the press itself steps one frame");
        t.advance(HOLD_SECONDS, 24.0);
        assert_eq!(t.speed, SLOW_SPEED);
        let before = t.position;
        t.advance(2.0, 24.0);
        assert_eq!(t.position - before, 12, "24 fps x 0.25 = 6 frames per second");
        t.release(L);
        assert_eq!(t.speed, 0.0);
    }

    #[test]
    fn k_held_with_j_held_plays_reverse_at_quarter_speed() {
        let mut t = t();
        t.press(K);
        t.press(J);
        t.advance(HOLD_SECONDS, 24.0);
        assert_eq!(t.speed, -SLOW_SPEED);
        t.release(K);
        assert_eq!(t.speed, 0.0);
    }

    #[test]
    fn playback_advances_and_stops_at_the_clip_ends() {
        let mut t = Transport::new(48);
        t.press(L);
        t.advance(0.5, 24.0);
        assert_eq!(t.position, 12);
        t.press(L);
        t.advance(10.0, 24.0);
        assert_eq!((t.position, t.speed), (47, 0.0));
        t.press(J);
        t.advance(10.0, 24.0);
        assert_eq!((t.position, t.speed), (0, 0.0));
    }

    #[test]
    fn space_toggles_and_arrows_step() {
        let mut t = t();
        t.toggle_play();
        assert_eq!(t.speed, 1.0);
        t.toggle_play();
        assert_eq!(t.speed, 0.0);
        t.step(1);
        t.step(1);
        t.step(-1);
        assert_eq!(t.position, 5_001);
    }

    #[test]
    fn marks_and_markers() {
        let mut t = t();
        t.mark_in_here();
        t.seek(5_100);
        t.mark_out_here();
        assert_eq!((t.mark_in, t.mark_out), (Some(5_000), Some(5_100)));
        t.seek(5_200);
        t.mark_in_here();
        assert_eq!((t.mark_in, t.mark_out), (Some(5_200), None), "In after Out clears Out");
        for f in [300, 100, 200, 200] {
            t.seek(f);
            t.add_marker_here();
        }
        assert_eq!(t.markers, [100, 200, 300]);
        t.seek(150);
        assert!(t.goto_marker(true));
        assert_eq!(t.position, 200);
        assert!(t.goto_marker(false));
        assert_eq!(t.position, 100);
        assert!(!t.goto_marker(false));
        t.goto_edit(true);
        assert_eq!(t.position, 5_200, "next edit point is the In mark");
        t.goto_edit(true);
        assert_eq!(t.position, 9_999);
    }
}
