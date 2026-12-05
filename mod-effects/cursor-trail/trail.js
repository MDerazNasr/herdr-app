// The cursor trail's motion: a four-corner shape that stretches from where
// the cursor was to where it is, then shrinks back into it. Pure: callers
// pass the time (seconds), so the motion is frame-rate independent and
// testable. Ported from the built-in version's cursor_trail.rs.

/** @typedef {number[][]} Quad Corners clockwise from the top left, window px. */
/** @typedef {{ width: number, height: number, scale: number, zoom: number }} Viewport What resets the trail when it changes. */

/** Seconds-based tuning from the spec. A larger divisor gives a faster, shorter tail. */
const SPEED = 1.8;
/** A corner this close to its goal (px) snaps to it and stops. */
const SNAP = 0.25;
/** The longest step the first frame of a new movement may take, so time a
 *  pane spent idle doesn't count as animation time. */
const FIRST_STEP = 1 / 60;
/** Bar width and underline height, px, as the terminal draws them. */
const LINE = 2;

/** The cursor's quad (corners clockwise from the top left) for its cell at
 *  `origin`: a block fills the cell, a bar is 2 px wide, an underline 2 px
 *  tall at the bottom. A hollow cursor trails as a block. */
export function cursorQuad([x, y], [w, h], shape) {
  const top = shape === "underline" ? y + h - LINE : y;
  const width = shape === "bar" ? LINE : w;
  const bottom = y + h;
  return [[x, top], [x + width, top], [x + width, bottom], [x, bottom]];
}

/** Seconds for a corner's remaining gap to fall to 2^-10, for its alignment
 *  with the motion (+1 leading, -1 trailing). */
export function decay(alignment) {
  return (0.55 - 0.25 * alignment) / SPEED;
}

/** Moves one corner toward `goal`. Leading corners snap, so the front stays
 *  on the real cursor (easing every corner draws a detached second cursor);
 *  trailing corners ease by real time. */
export function step(corner, goal, center, dt) {
  const delta = [goal[0] - corner[0], goal[1] - corner[1]];
  const radial = [goal[0] - center[0], goal[1] - center[1]];
  const length = Math.hypot(...delta) * Math.hypot(...radial);
  const alignment = length > 0 ? clamp((delta[0] * radial[0] + delta[1] * radial[1]) / length, -1, 1) : 0;
  const remaining = alignment >= 0 ? 0 : 2 ** ((-10 * dt) / decay(alignment));
  return [0, 1].map((axis) => {
    const next = goal[axis] - delta[axis] * remaining;
    return Math.abs(goal[axis] - next) < SNAP ? goal[axis] : next;
  });
}

/** One cursor's motion. */
export class Trail {
  /** @type {Quad | null} */ corners = null;
  /** @type {Quad | null} */ target = null;
  /** @type {number | null} */ updated = null;
  /** @type {Viewport | null} */ viewport = null;

  reset() {
    this.corners = this.target = this.updated = this.viewport = null;
  }

  /** The quad to draw at `now` (seconds), and whether it is still moving. */
  advance(target, now, viewport) {
    if (!sameViewport(this.viewport, viewport)) {
      this.reset();
      this.viewport = { ...viewport };
    }
    const elapsed = this.updated === null ? 0 : Math.max(0, now - this.updated);
    const dt = sameQuad(this.target, target) ? elapsed : Math.min(elapsed, FIRST_STEP);
    this.updated = now;
    this.target = target;
    if (this.corners === null) {
      this.corners = target;
      return [target, false];
    }
    const center = [(target[0][0] + target[2][0]) / 2, (target[0][1] + target[2][1]) / 2];
    const next = this.corners.map((corner, i) => step(corner, target[i], center, dt));
    this.corners = next;
    return [next, !sameQuad(next, target)];
  }
}

/** One trail for a window's visible terminals, so focus moving between
 *  visible splits draws across the divider. `bounds` is the pane's own
 *  geometry (grid origin and cell size). */
export class Scene {
  trail = new Trail();
  /** @type {Set<string>} */ visible = new Set();
  /** @type {{ pane: string, quad: Quad, bounds: number[] } | null} */ focused = null;
  /** @type {{ pane: string, bounds: number[] } | null} */ previous = null;

  /** Starts a frame: forgets which panes were visible. */
  begin() {
    this.visible.clear();
    this.focused = null;
  }

  /** A visible pane, with `[quad, bounds]` when it is the focused one. */
  observe(pane, cursor) {
    this.visible.add(pane);
    if (cursor) this.focused = { pane, quad: cursor[0], bounds: cursor[1] };
  }

  /** `[quad, moving]` to draw this frame, or null when no pane reported a
   *  cursor. The trail resets when the last pane is no longer visible (a tab
   *  switch) or the same pane's own geometry changed (resize, zoom, relayout). */
  advance(now, viewport) {
    const focused = this.focused;
    if (!focused) {
      this.trail.reset();
      this.previous = null;
      return null;
    }
    const previous = this.previous;
    if (previous && (!this.visible.has(previous.pane) || (previous.pane === focused.pane && !sameList(previous.bounds, focused.bounds)))) {
      this.trail.reset();
    }
    this.previous = { pane: focused.pane, bounds: focused.bounds };
    return this.trail.advance(focused.quad, now, viewport);
  }
}

const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
const sameList = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
const sameQuad = (a, b) => a !== null && a.every((corner, i) => sameList(corner, b[i]));
const sameViewport = (a, b) =>
  a !== null && a.width === b.width && a.height === b.height && a.scale === b.scale && a.zoom === b.zoom;
