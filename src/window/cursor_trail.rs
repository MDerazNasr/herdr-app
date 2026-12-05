//! The cursor trail's motion: a four-corner shape that stretches from where
//! the cursor was to where it is, then shrinks back into it. Pure: callers
//! pass the time, so the motion is frame-rate independent and testable.

use crate::vt::CursorShape;
use std::collections::HashSet;
use std::time::Instant;

/// Corners clockwise from the top left, in window px.
pub(super) type Quad = [[f32; 2]; 4];

/// What resets the trail when it changes: the window's size, scale factor and zoom.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub zoom: f32,
}

/// Seconds-based tuning from the spec. A larger divisor gives a faster, shorter tail.
const SPEED: f32 = 1.8;
/// A corner this close to its goal (px) snaps to it and stops.
const SNAP: f32 = 0.25;
/// The longest step the first frame of a new movement may take, so time a
/// pane spent idle doesn't count as animation time.
const FIRST_STEP: f32 = 1.0 / 60.0;
/// Bar width and underline height, px, as the terminal draws them.
const LINE: f32 = 2.0;

/// The cursor's quad for its cell at `origin`: a block fills the cell, a bar
/// is 2 px wide, an underline 2 px tall at the bottom. A hollow cursor trails
/// as a block.
pub(super) fn cursor_quad(origin: [f32; 2], cell: [f32; 2], shape: CursorShape) -> Quad {
    let [x, y] = origin;
    let [w, h] = cell;
    let (top, w) = match shape {
        CursorShape::Block | CursorShape::Hollow => (y, w),
        CursorShape::Bar => (y, LINE),
        CursorShape::Underline => (y + h - LINE, w),
    };
    let bottom = y + h;
    [[x, top], [x + w, top], [x + w, bottom], [x, bottom]]
}

/// Seconds for a corner's remaining gap to fall to 2^-10, for its alignment
/// with the motion (+1 leading, -1 trailing).
pub(super) fn decay(alignment: f32) -> f32 {
    (0.55 - 0.25 * alignment) / SPEED
}

/// Moves one corner toward `goal`. Leading corners snap, so the front stays
/// on the real cursor (easing every corner draws a detached second cursor);
/// trailing corners ease by real time.
fn step(corner: [f32; 2], goal: [f32; 2], center: [f32; 2], dt: f32) -> [f32; 2] {
    let delta = [goal[0] - corner[0], goal[1] - corner[1]];
    let radial = [goal[0] - center[0], goal[1] - center[1]];
    let length = delta[0].hypot(delta[1]) * radial[0].hypot(radial[1]);
    let alignment = if length > 0.0 { ((delta[0] * radial[0] + delta[1] * radial[1]) / length).clamp(-1.0, 1.0) } else { 0.0 };
    let remaining = if alignment >= 0.0 { 0.0 } else { (-10.0 * dt / decay(alignment)).exp2() };
    let mut next = [goal[0] - delta[0] * remaining, goal[1] - delta[1] * remaining];
    for axis in 0..2 {
        if (goal[axis] - next[axis]).abs() < SNAP {
            next[axis] = goal[axis];
        }
    }
    next
}

/// One terminal's cursor motion.
#[derive(Default)]
pub(super) struct Trail {
    corners: Option<Quad>,
    target: Option<Quad>,
    updated: Option<Instant>,
    viewport: Option<Viewport>,
}

impl Trail {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// The quad to draw at `now`, and whether it is still moving.
    pub(super) fn advance(&mut self, target: Quad, now: Instant, viewport: Viewport) -> (Quad, bool) {
        if self.viewport != Some(viewport) {
            self.reset();
            self.viewport = Some(viewport);
        }
        let dt = self.updated.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        let dt = if self.target != Some(target) { dt.min(FIRST_STEP) } else { dt };
        self.updated = Some(now);
        self.target = Some(target);
        let Some(corners) = self.corners else {
            self.corners = Some(target);
            return (target, false);
        };
        let center = [(target[0][0] + target[2][0]) / 2.0, (target[0][1] + target[2][1]) / 2.0];
        let next: Quad = std::array::from_fn(|i| step(corners[i], target[i], center, dt));
        self.corners = Some(next);
        (next, next != target)
    }
}

/// One trail for a window's visible terminals, so focus moving between
/// visible splits draws across the divider. Panes are identified by the
/// caller; `bounds` is the pane's own geometry (origin and cell size).
#[derive(Default)]
pub(super) struct Scene {
    trail: Trail,
    visible: HashSet<usize>,
    focused: Option<(usize, Quad, [f32; 4])>,
    previous: Option<(usize, [f32; 4])>,
    /// What the last `advance` answered.
    last: Option<(Quad, bool)>,
}

impl Scene {
    /// Starts a frame: forgets which panes were visible.
    pub(super) fn begin(&mut self) {
        self.visible.clear();
        self.focused = None;
    }

    /// A visible pane, with its cursor quad and bounds when it is the focused one.
    pub(super) fn observe(&mut self, pane: usize, cursor: Option<(Quad, [f32; 4])>) {
        self.visible.insert(pane);
        if let Some((quad, bounds)) = cursor {
            self.focused = Some((pane, quad, bounds));
        }
    }

    /// The trail to draw this frame, or None when no pane reported a cursor.
    /// The trail resets when the last pane is no longer visible (a tab
    /// switch) or the same pane's own geometry changed (resize, zoom, relayout).
    pub(super) fn advance(&mut self, now: Instant, viewport: Viewport) -> Option<(Quad, bool)> {
        let Some((pane, quad, bounds)) = self.focused else {
            self.trail.reset();
            self.previous = None;
            self.last = None;
            return None;
        };
        if self.previous.is_some_and(|(old, old_bounds)| !self.visible.contains(&old) || (old == pane && old_bounds != bounds)) {
            self.trail.reset();
        }
        self.previous = Some((pane, bounds));
        self.last = Some(self.trail.advance(quad, now, viewport));
        self.last
    }

    /// What the last frame drew from: the quad and whether it was moving.
    #[cfg(test)]
    pub(super) fn last(&self) -> Option<(Quad, bool)> {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const VIEW: Viewport = Viewport { width: 800.0, height: 600.0, scale: 2.0, zoom: 1.0 };
    const PANE: [f32; 4] = [0.0, 0.0, 8.0, 16.0];

    fn cell(x: f32) -> Quad {
        [[x, 0.0], [x + 8.0, 0.0], [x + 8.0, 16.0], [x, 16.0]]
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    // ---- the spec's five behaviours -----------------------------------------

    #[test]
    fn starts_stationary_then_converges_and_stops() {
        let mut trail = Trail::default();
        let t0 = Instant::now();
        assert_eq!(trail.advance(cell(0.0), t0, VIEW), (cell(0.0), false));
        let (quad, moving) = trail.advance(cell(100.0), t0 + Duration::from_millis(16), VIEW);
        assert!(moving);
        assert!(quad[0][0] > 0.0 && quad[0][0] < 100.0, "trailing corner between old and new: {quad:?}");
        assert_eq!(trail.advance(cell(100.0), t0 + Duration::from_secs(1), VIEW), (cell(100.0), false));
    }

    #[test]
    fn motion_after_a_long_idle_still_animates() {
        let mut trail = Trail::default();
        let t0 = Instant::now();
        trail.advance(cell(0.0), t0, VIEW);
        let (quad, moving) = trail.advance(cell(100.0), t0 + Duration::from_secs(600), VIEW);
        assert!(moving);
        // dt is capped at 1/60 s: the top-left corner (alignment -0.447) keeps
        // 2^(-10 * (1/60) / 0.3677) = 0.7304 of its 100 px gap.
        assert!(close(quad[0][0], 26.96), "{quad:?}");
    }

    #[test]
    fn continuous_typing_keeps_the_front_attached_in_both_directions() {
        let mut trail = Trail::default();
        let t0 = Instant::now();
        trail.advance(cell(0.0), t0, VIEW);
        let (quad, _) = trail.advance(cell(8.0), t0 + Duration::from_millis(40), VIEW);
        assert_eq!((quad[1], quad[2]), (cell(8.0)[1], cell(8.0)[2]), "right edge on the cursor");
        let (quad, _) = trail.advance(cell(16.0), t0 + Duration::from_millis(80), VIEW);
        assert_eq!((quad[1], quad[2]), (cell(16.0)[1], cell(16.0)[2]));
        assert!(quad[0][0] < 16.0, "tail behind while typing: {quad:?}");
        let (quad, _) = trail.advance(cell(-100.0), t0 + Duration::from_millis(120), VIEW);
        assert_eq!((quad[0], quad[3]), (cell(-100.0)[0], cell(-100.0)[3]), "left edge on the cursor");
        assert!(quad[1][0] > -92.0, "tail behind moving left: {quad:?}");
    }

    #[test]
    fn focus_crosses_visible_splits_but_not_tabs() {
        let mut scene = Scene::default();
        let t0 = Instant::now();
        let right_pane = [500.0, 0.0, 8.0, 16.0];
        scene.begin();
        scene.observe(1, Some((cell(0.0), PANE)));
        scene.observe(2, None);
        scene.advance(t0, VIEW);
        // Focus moves to the visible right split: the trail crosses the divider.
        scene.begin();
        scene.observe(1, None);
        scene.observe(2, Some((cell(500.0), right_pane)));
        let (quad, moving) = scene.advance(t0 + Duration::from_millis(16), VIEW).unwrap();
        assert!(moving);
        assert!(quad[0][0] < 250.0, "tail still near the old pane: {quad:?}");
        assert_eq!(quad[1], cell(500.0)[1], "front on the new pane's cursor");
        // A tab switch: the old pane is no longer visible, so no streak.
        scene.begin();
        scene.observe(3, Some((cell(0.0), PANE)));
        assert_eq!(scene.advance(t0 + Duration::from_millis(32), VIEW), Some((cell(0.0), false)));
    }

    #[test]
    fn reset_and_resize_do_not_connect_unrelated_positions() {
        let mut trail = Trail::default();
        let t0 = Instant::now();
        trail.advance(cell(0.0), t0, VIEW);
        let resized = Viewport { width: 900.0, ..VIEW };
        assert_eq!(trail.advance(cell(100.0), t0, resized), (cell(100.0), false), "window size");
        let rescaled = Viewport { scale: 1.0, ..resized };
        assert_eq!(trail.advance(cell(0.0), t0, rescaled), (cell(0.0), false), "scale factor");
        let zoomed = Viewport { zoom: 1.25, ..rescaled };
        assert_eq!(trail.advance(cell(100.0), t0, zoomed), (cell(100.0), false), "zoom");
        trail.reset();
        assert_eq!(trail.advance(cell(0.0), t0, zoomed), (cell(0.0), false), "explicit reset");
    }

    // ---- tuning values ------------------------------------------------------

    #[test]
    fn decay_spans_the_fast_and_slow_figures() {
        assert!(close(decay(1.0), 0.1667), "leading: 0.30 / 1.8");
        assert!(close(decay(0.0), 0.3056), "sideways: 0.55 / 1.8");
        assert!(close(decay(-1.0), 0.4444), "directly behind: 0.80 / 1.8");
    }

    #[test]
    fn leading_corners_snap_at_once() {
        // Goal straight ahead of the corner, away from the cursor centre: alignment +1.
        assert_eq!(step([0.0, 0.0], [100.0, 0.0], [90.0, 0.0], 0.0), [100.0, 0.0]);
    }

    #[test]
    fn a_corner_within_a_quarter_pixel_snaps_and_stops() {
        // Trailing (alignment -1) and 0.2 px away: snaps even with no time passed.
        assert_eq!(step([0.0, 0.0], [0.2, 0.0], [10.0, 0.0], 0.0), [0.2, 0.0]);
        // 0.3 px away with no time passed: stays.
        assert_eq!(step([0.0, 0.0], [0.3, 0.0], [10.0, 0.0], 0.0), [0.0, 0.0]);
    }

    #[test]
    fn a_trailing_corner_eases_by_real_time() {
        // Directly behind (alignment -1): after one decay period 2^-10 of the gap remains.
        let after = step([0.0, 0.0], [1024.0, 0.0], [2000.0, 0.0], 0.8 / 1.8);
        assert!(close(after[0], 1023.0), "{after:?}");
    }

    #[test]
    fn mid_stream_frames_use_their_real_time() {
        let mut trail = Trail::default();
        let t0 = Instant::now();
        trail.advance(cell(0.0), t0, VIEW);
        trail.advance(cell(100.0), t0 + Duration::from_millis(16), VIEW);
        // Same target 2 s later: the whole 2 s counts, so it has settled.
        assert_eq!(trail.advance(cell(100.0), t0 + Duration::from_secs(2), VIEW), (cell(100.0), false));
    }

    // ---- cursor shapes ------------------------------------------------------

    #[test]
    fn block_fills_the_cell() {
        assert_eq!(cursor_quad([10.0, 20.0], [8.0, 16.0], CursorShape::Block), [[10.0, 20.0], [18.0, 20.0], [18.0, 36.0], [10.0, 36.0]]);
    }

    #[test]
    fn a_wide_block_fills_both_cells() {
        assert_eq!(cursor_quad([10.0, 20.0], [16.0, 16.0], CursorShape::Block), [[10.0, 20.0], [26.0, 20.0], [26.0, 36.0], [10.0, 36.0]]);
    }

    #[test]
    fn bar_is_two_pixels_wide() {
        assert_eq!(cursor_quad([10.0, 20.0], [8.0, 16.0], CursorShape::Bar), [[10.0, 20.0], [12.0, 20.0], [12.0, 36.0], [10.0, 36.0]]);
    }

    #[test]
    fn underline_is_two_pixels_tall_at_the_bottom() {
        assert_eq!(cursor_quad([10.0, 20.0], [8.0, 16.0], CursorShape::Underline), [[10.0, 34.0], [18.0, 34.0], [18.0, 36.0], [10.0, 36.0]]);
    }

    #[test]
    fn hollow_trails_as_a_block() {
        assert_eq!(cursor_quad([10.0, 20.0], [8.0, 16.0], CursorShape::Hollow), cursor_quad([10.0, 20.0], [8.0, 16.0], CursorShape::Block));
    }

    // ---- scene resets -------------------------------------------------------

    #[test]
    fn no_cursor_this_frame_resets() {
        let mut scene = Scene::default();
        let t0 = Instant::now();
        scene.begin();
        scene.observe(1, Some((cell(0.0), PANE)));
        scene.advance(t0, VIEW);
        scene.begin();
        scene.observe(1, None);
        assert_eq!(scene.advance(t0 + Duration::from_millis(16), VIEW), None);
        scene.begin();
        scene.observe(1, Some((cell(100.0), PANE)));
        assert_eq!(scene.advance(t0 + Duration::from_millis(32), VIEW), Some((cell(100.0), false)), "no streak from before the gap");
    }

    #[test]
    fn the_focused_panes_own_geometry_change_resets() {
        let mut scene = Scene::default();
        let t0 = Instant::now();
        scene.begin();
        scene.observe(1, Some((cell(0.0), PANE)));
        scene.advance(t0, VIEW);
        scene.begin();
        scene.observe(1, Some((cell(100.0), [40.0, 0.0, 8.0, 16.0])));
        assert_eq!(scene.advance(t0 + Duration::from_millis(16), VIEW), Some((cell(100.0), false)));
    }

    // ---- shape stays drawable -----------------------------------------------

    /// Every frame of a move in each of 8 directions is finite and convex
    /// (a single filled polygon with no self-intersection).
    #[test]
    fn every_frame_is_finite_and_convex_in_every_direction() {
        let directions = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0)];
        for (dx, dy) in directions {
            let mut trail = Trail::default();
            let t0 = Instant::now();
            let start = [400.0, 300.0];
            let goal = [start[0] + dx * 120.0, start[1] + dy * 64.0];
            trail.advance(cursor_quad(start, [8.0, 16.0], CursorShape::Block), t0, VIEW);
            let target = cursor_quad(goal, [8.0, 16.0], CursorShape::Block);
            for frame in 1..=40 {
                let (quad, _) = trail.advance(target, t0 + Duration::from_millis(frame * 16), VIEW);
                assert!(quad.iter().flatten().all(|v| v.is_finite()), "({dx}, {dy}) frame {frame}: {quad:?}");
                assert!(convex(&quad), "({dx}, {dy}) frame {frame}: {quad:?}");
            }
        }
    }

    /// No two consecutive edges turn opposite ways (zero turns allowed).
    fn convex(quad: &Quad) -> bool {
        let turns: Vec<f32> = (0..4)
            .map(|i| {
                let (a, b, c) = (quad[i], quad[(i + 1) % 4], quad[(i + 2) % 4]);
                (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
            })
            .collect();
        turns.iter().all(|t| *t >= -1e-3) || turns.iter().all(|t| *t <= 1e-3)
    }
}
