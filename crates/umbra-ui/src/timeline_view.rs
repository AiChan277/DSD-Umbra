//! Edit page timeline widget (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` 4.8, task M3-03): track
//! headers, ruler, zoom, clips, playhead, In/Out and snapping indicator.
//!
//! Drawing is virtualised: each track draws only the clips that overlap the visible frame range,
//! found by binary search in the sorted clip list, so the cost does not grow with the clip count.

use crate::theme::{ScaledMetrics, Theme};
use dear_imgui_rs::{MouseButton, Ui};
use umbra_core::ids::ClipId;
use umbra_core::timeline::{Clip, Timeline, Track};

/// View state of the timeline panel (not saved with the project).
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineView {
    /// Horizontal zoom.
    pub px_per_frame: f32,
    /// First visible frame.
    pub scroll: f64,
    pub playhead: i64,
    /// Snapping (`edit.snapping_toggle`, N).
    pub snapping: bool,
    pub selected: Vec<ClipId>,
    /// Source patching: destination video and audio track indices (V1 = 0, A1 = 0).
    pub patch_video: Option<usize>,
    pub patch_audio: Option<usize>,
    /// CPU time of the last draw in milliseconds (`--bench-timeline`).
    pub last_draw_ms: f64,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            px_per_frame: 4.0,
            scroll: 0.0,
            playhead: 0,
            snapping: true,
            selected: Vec::new(),
            patch_video: Some(0),
            patch_audio: Some(0),
            last_draw_ms: 0.0,
        }
    }
}

impl TimelineView {
    /// Lane width the last draw used, for Zoom to Fit.
    const FIT_WIDTH_PX: f32 = 1400.0;

    /// `timeline.zoom_in` / `zoom_out` (x1.25 per step) and `zoom_fit` (whole timeline).
    pub fn zoom(&mut self, id: &str, duration: i64) {
        self.px_per_frame = match id {
            "timeline.zoom_in" => self.px_per_frame * 1.25,
            "timeline.zoom_out" => self.px_per_frame / 1.25,
            _ => {
                self.scroll = 0.0;
                Self::FIT_WIDTH_PX / duration.max(1) as f32
            }
        }
        .clamp(MIN_PX_PER_FRAME, MAX_PX_PER_FRAME);
    }
}

/// Zoom limits: one pixel per 2 000 frames up to 64 pixels per frame.
pub const MIN_PX_PER_FRAME: f32 = 0.0005;
pub const MAX_PX_PER_FRAME: f32 = 64.0;
/// Snap distance in pixels.
pub const SNAP_PX: f32 = 8.0;

/// Clips of `track` that overlap frames `first..last` (virtualisation).
#[must_use]
pub fn visible_clips(track: &Track, first: i64, last: i64) -> &[Clip] {
    let start = track.clips.partition_point(|c| c.range.end() <= first);
    let end = track.clips.partition_point(|c| c.range.start < last);
    &track.clips[start..end.max(start)]
}

/// Ruler tick spacing in frames for a zoom: the smallest of 1 frame, 1 s, 5 s, 10 s, 30 s, 1 min,
/// 5 min, 10 min, 30 min, 1 h that keeps ticks at least `min_px` apart.
#[must_use]
pub fn tick_step(px_per_frame: f32, fps: i64, min_px: f32) -> i64 {
    let fps = fps.max(1);
    for step in [1, fps, 5 * fps, 10 * fps, 30 * fps, 60 * fps, 300 * fps, 600 * fps, 1800 * fps] {
        if step as f32 * px_per_frame >= min_px {
            return step;
        }
    }
    3600 * fps
}

/// Nearest edit point (clip start or end on any track, In, Out) within `max_frames` of `frame`.
#[must_use]
pub fn snap_target(tl: &Timeline, frame: i64, max_frames: i64) -> Option<i64> {
    let mut best: Option<i64> = None;
    let mut consider = |p: i64| {
        if (p - frame).abs() <= max_frames
            && best.is_none_or(|b| (p - frame).abs() < (b - frame).abs())
        {
            best = Some(p);
        }
    };
    for t in tl.video_tracks.iter().chain(&tl.audio_tracks) {
        for c in visible_clips(t, frame - max_frames, frame + max_frames + 1) {
            consider(c.range.start);
            consider(c.range.end());
        }
    }
    tl.in_point.into_iter().chain(tl.out_point).for_each(&mut consider);
    best
}

/// What the user did in the timeline this frame.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TimelineEvents {
    pub seek: Option<i64>,
    pub clicked: Option<(ClipId, bool)>,
}

/// Draw `tl` into the remaining panel area.
pub fn draw_timeline(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    view: &mut TimelineView,
    tl: &Timeline,
) -> TimelineEvents {
    let started = std::time::Instant::now();
    let mut ev = TimelineEvents::default();
    let s = metrics.dpi_scale;
    let header_w = 120.0 * s;
    let ruler_h = 24.0 * s;
    let track_h = 34.0 * s;
    let origin = ui.cursor_screen_pos();
    let avail = ui.content_region_avail();
    let lane_x = origin[0] + header_w;
    let lane_w = (avail[0] - header_w).max(1.0);
    let fps = tl.frame_rate.as_f64();

    ui.invisible_button("##timeline_area", [avail[0].max(1.0), avail[1].max(1.0)]);
    let hovered = ui.is_item_hovered();
    let io = ui.io();
    if hovered {
        let wheel = io.mouse_wheel();
        if wheel != 0.0 {
            if io.key_ctrl() {
                let anchor =
                    view.scroll + f64::from((io.mouse_pos()[0] - lane_x) / view.px_per_frame);
                view.px_per_frame = (view.px_per_frame * 1.25_f32.powf(wheel))
                    .clamp(MIN_PX_PER_FRAME, MAX_PX_PER_FRAME);
                view.scroll = anchor - f64::from((io.mouse_pos()[0] - lane_x) / view.px_per_frame);
            } else {
                view.scroll -= f64::from(wheel * 60.0 / view.px_per_frame);
            }
            view.scroll = view.scroll.max(0.0);
        }
    }
    let first = view.scroll.floor() as i64;
    let last = first + (lane_w / view.px_per_frame).ceil() as i64 + 1;
    let x_of = |f: i64| lane_x + ((f as f64 - view.scroll) as f32) * view.px_per_frame;
    let frame_at =
        |x: f32| (view.scroll + f64::from((x - lane_x) / view.px_per_frame)).round() as i64;

    // Ruler click or drag moves the playhead (snapping to edit points when enabled).
    let mouse = io.mouse_pos();
    let in_ruler = mouse[1] >= origin[1] && mouse[1] < origin[1] + ruler_h && mouse[0] >= lane_x;
    let mut snapped = None;
    if hovered && in_ruler && ui.is_mouse_down(MouseButton::Left) {
        let mut f = frame_at(mouse[0]).max(0);
        if view.snapping {
            let max = (SNAP_PX / view.px_per_frame).ceil() as i64;
            if let Some(t) = snap_target(tl, f, max) {
                f = t;
                snapped = Some(t);
            }
        }
        view.playhead = f;
        ev.seek = Some(f);
    }

    let tracks: Vec<&Track> = tl.video_tracks.iter().rev().chain(tl.audio_tracks.iter()).collect();
    let col = crate::panels::hex_color;
    let mut header_click = None;
    ui.with_window_draw_list(|dl| {
        let bottom = origin[1] + avail[1];
        let _clip = dl.push_clip_rect(origin, [origin[0] + avail[0], bottom], true);
        dl.add_rect(origin, [origin[0] + avail[0], bottom], col(theme.colors.well))
            .filled(true)
            .build();
        // Ruler.
        let step = tick_step(view.px_per_frame, fps.round() as i64, 80.0 * s);
        let mut f = first - first.rem_euclid(step);
        while f <= last {
            let x = x_of(f);
            dl.add_line(
                [x, origin[1] + ruler_h * 0.55],
                [x, origin[1] + ruler_h],
                col(theme.colors.text_dim),
            )
            .build();
            let tc = umbra_core::time::timecode(tl.start_timecode_frame + f, tl.frame_rate);
            dl.add_text([x + 3.0, origin[1] + 2.0], col(theme.colors.text_dim), tc);
            f += step;
        }
        // In/Out shading.
        if let (Some(i), Some(o)) = (tl.in_point, tl.out_point) {
            dl.add_rect([x_of(i), origin[1]], [x_of(o), bottom], [0.3, 0.3, 0.4, 0.25])
                .filled(true)
                .build();
        }
        // Tracks: header and visible clips only.
        for (row, track) in tracks.iter().enumerate() {
            let y0 = origin[1] + ruler_h + row as f32 * track_h;
            if y0 > bottom {
                break;
            }
            let y1 = y0 + track_h - 2.0 * s;
            dl.add_rect([origin[0], y0], [lane_x - 2.0, y1], col(theme.colors.tile))
                .filled(true)
                .build();
            let is_audio = track.kind == umbra_core::timeline::TrackKind::Audio;
            let index = if is_audio {
                row - tl.video_tracks.len()
            } else {
                tl.video_tracks.len() - 1 - row
            };
            let patch = if is_audio { view.patch_audio } else { view.patch_video };
            if patch == Some(index) {
                dl.add_rect([origin[0], y0], [origin[0] + 4.0 * s, y1], col(theme.colors.accent))
                    .filled(true)
                    .build();
            }
            // A click on a header patches the source to that track (EMAD 4.2 destination control).
            if hovered
                && ui.is_mouse_clicked(MouseButton::Left)
                && mouse[0] < lane_x
                && mouse[1] >= y0
                && mouse[1] < y1
            {
                header_click = Some((is_audio, index));
            }
            let mut label = track.name.clone();
            if track.locked {
                label.push_str("  locked");
            }
            if !track.auto_select {
                label.push_str("  no auto");
            }
            dl.add_text([origin[0] + 6.0 * s, y0 + 6.0 * s], col(theme.colors.text), label);
            let fill = if track.kind == umbra_core::timeline::TrackKind::Audio {
                theme.colors.track_audio
            } else {
                theme.colors.track_video
            };
            for clip in visible_clips(track, first, last) {
                let x0 = x_of(clip.range.start).max(lane_x);
                let x1 = (x_of(clip.range.end()) - s).min(lane_x + lane_w);
                let selected = view.selected.contains(&clip.id);
                dl.add_rect([x0, y0], [x1, y1], col(fill)).filled(true).rounding(2.0 * s).build();
                if selected {
                    dl.add_rect([x0, y0], [x1, y1], col(theme.colors.accent))
                        .thickness(2.0)
                        .build();
                }
                if x1 - x0 > 24.0 * s {
                    dl.add_text(
                        [x0 + 4.0 * s, y0 + 4.0 * s],
                        col(theme.colors.text_hi),
                        &clip.name,
                    );
                }
                if hovered
                    && ui.is_mouse_clicked(MouseButton::Left)
                    && mouse[0] >= x0
                    && mouse[0] < x1
                    && mouse[1] >= y0
                    && mouse[1] < y1
                {
                    ev.clicked = Some((clip.id, io.key_ctrl()));
                }
            }
        }
        // Playhead and snapping indicator.
        let px = x_of(view.playhead);
        if px >= lane_x {
            dl.add_line([px, origin[1]], [px, bottom], col(theme.colors.playhead))
                .thickness(1.5 * s)
                .build();
        }
        if let Some(t) = snapped {
            let x = x_of(t);
            dl.add_line([x, origin[1] + ruler_h], [x, bottom], col(theme.colors.accent)).build();
        }
    });
    if let Some((is_audio, index)) = header_click {
        let patch = if is_audio { &mut view.patch_audio } else { &mut view.patch_video };
        *patch = if *patch == Some(index) { None } else { Some(index) };
    }
    if let Some((id, toggle)) = ev.clicked {
        if toggle {
            if let Some(i) = view.selected.iter().position(|c| *c == id) {
                view.selected.remove(i);
            } else {
                view.selected.push(id);
            }
        } else {
            view.selected = vec![id];
        }
    }
    view.last_draw_ms = started.elapsed().as_secs_f64() * 1000.0;
    ev
}

/// `n` back-to-back one-second clips on V1 and A1 (the `--bench-timeline` fixture).
#[must_use]
pub fn bench_timeline(n: usize) -> Timeline {
    use umbra_core::timeline::{ClipSource, Generator};
    let mut tl = Timeline::new("Bench", umbra_core::time::Rational { num: 24, den: 1 });
    let half = n / 2;
    for (track, count) in [(0usize, n - half), (1, half)] {
        let clips =
            &mut if track == 0 { &mut tl.video_tracks } else { &mut tl.audio_tracks }[0].clips;
        for i in 0..count {
            let range = umbra_core::time::FrameRange::new(i as i64 * 24, 24);
            clips.push(Clip::new(
                format!("clip {i}"),
                ClipSource::Generator(Generator::Solid { rgba: [0.5, 0.5, 0.5, 1.0] }),
                range,
            ));
        }
    }
    tl
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_clips_is_a_binary_search_window() {
        let tl = bench_timeline(10_000);
        let v1 = &tl.video_tracks[0];
        let vis = visible_clips(v1, 240, 480);
        assert_eq!(vis.len(), 10);
        assert_eq!(vis[0].range.start, 240);
        assert!(visible_clips(v1, 10_000_000, 10_000_100).is_empty());
        assert_eq!(visible_clips(v1, 250, 251).len(), 1, "partial overlap counts");
    }

    #[test]
    fn ticks_and_snapping() {
        assert_eq!(tick_step(64.0, 24, 80.0), 24);
        assert_eq!(tick_step(4.0, 24, 80.0), 24);
        assert_eq!(tick_step(1.0, 24, 80.0), 120);
        let mut tl = bench_timeline(4);
        tl.in_point = Some(30);
        assert_eq!(snap_target(&tl, 26, 3), Some(24));
        assert_eq!(snap_target(&tl, 29, 3), Some(30));
        assert_eq!(snap_target(&tl, 36, 3), None);
    }
}
