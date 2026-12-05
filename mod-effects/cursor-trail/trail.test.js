// The trail's motion, ported test for test from the built-in version's
// cursor_trail.rs (branch feat/cursor-trail). Times are seconds.
import { describe, expect, test } from "bun:test";
import { Scene, Trail, cursorQuad, decay, step } from "./trail.js";

const VIEW = { width: 800, height: 600, scale: 2, zoom: 1 };
const PANE = [0, 0, 8, 16];

const cell = (x) => [[x, 0], [x + 8, 0], [x + 8, 16], [x, 16]];
const close = (a, b) => Math.abs(a - b) < 0.01;

describe("the spec's five behaviours", () => {
  test("starts stationary, then converges and stops", () => {
    const trail = new Trail();
    expect(trail.advance(cell(0), 0, VIEW)).toEqual([cell(0), false]);
    const [quad, moving] = trail.advance(cell(100), 0.016, VIEW);
    expect(moving).toBe(true);
    expect(quad[0][0] > 0 && quad[0][0] < 100).toBe(true);
    expect(trail.advance(cell(100), 1, VIEW)).toEqual([cell(100), false]);
  });

  test("motion after a long idle still animates", () => {
    const trail = new Trail();
    trail.advance(cell(0), 0, VIEW);
    const [quad, moving] = trail.advance(cell(100), 600, VIEW);
    expect(moving).toBe(true);
    // dt is capped at 1/60 s: the top-left corner (alignment -0.447) keeps
    // 2^(-10 * (1/60) / 0.3677) = 0.7304 of its 100 px gap.
    expect(close(quad[0][0], 26.96)).toBe(true);
  });

  test("continuous typing keeps the front attached in both directions", () => {
    const trail = new Trail();
    trail.advance(cell(0), 0, VIEW);
    let [quad] = trail.advance(cell(8), 0.04, VIEW);
    expect([quad[1], quad[2]]).toEqual([cell(8)[1], cell(8)[2]]);
    [quad] = trail.advance(cell(16), 0.08, VIEW);
    expect([quad[1], quad[2]]).toEqual([cell(16)[1], cell(16)[2]]);
    expect(quad[0][0]).toBeLessThan(16);
    [quad] = trail.advance(cell(-100), 0.12, VIEW);
    expect([quad[0], quad[3]]).toEqual([cell(-100)[0], cell(-100)[3]]);
    expect(quad[1][0]).toBeGreaterThan(-92);
  });

  test("focus crosses visible splits but not tabs", () => {
    const scene = new Scene();
    const rightPane = [500, 0, 8, 16];
    scene.begin();
    scene.observe("1", [cell(0), PANE]);
    scene.observe("2", null);
    scene.advance(0, VIEW);
    // Focus moves to the visible right split: the trail crosses the divider.
    scene.begin();
    scene.observe("1", null);
    scene.observe("2", [cell(500), rightPane]);
    const [quad, moving] = scene.advance(0.016, VIEW);
    expect(moving).toBe(true);
    expect(quad[0][0]).toBeLessThan(250);
    expect(quad[1]).toEqual(cell(500)[1]);
    // A tab switch: the old pane is no longer visible, so no streak.
    scene.begin();
    scene.observe("3", [cell(0), PANE]);
    expect(scene.advance(0.032, VIEW)).toEqual([cell(0), false]);
  });

  test("reset and resize do not connect unrelated positions", () => {
    const trail = new Trail();
    trail.advance(cell(0), 0, VIEW);
    const resized = { ...VIEW, width: 900 };
    expect(trail.advance(cell(100), 0, resized)).toEqual([cell(100), false]);
    const rescaled = { ...resized, scale: 1 };
    expect(trail.advance(cell(0), 0, rescaled)).toEqual([cell(0), false]);
    const zoomed = { ...rescaled, zoom: 1.25 };
    expect(trail.advance(cell(100), 0, zoomed)).toEqual([cell(100), false]);
    trail.reset();
    expect(trail.advance(cell(0), 0, zoomed)).toEqual([cell(0), false]);
  });
});

describe("tuning values", () => {
  test("decay spans the fast and slow figures", () => {
    expect(close(decay(1), 0.1667)).toBe(true); // leading: 0.30 / 1.8
    expect(close(decay(0), 0.3056)).toBe(true); // sideways: 0.55 / 1.8
    expect(close(decay(-1), 0.4444)).toBe(true); // directly behind: 0.80 / 1.8
  });

  test("leading corners snap at once", () => {
    // Goal straight ahead of the corner, away from the cursor centre: alignment +1.
    expect(step([0, 0], [100, 0], [90, 0], 0)).toEqual([100, 0]);
  });

  test("a corner within a quarter pixel snaps and stops", () => {
    // Trailing (alignment -1) and 0.2 px away: snaps even with no time passed.
    expect(step([0, 0], [0.2, 0], [10, 0], 0)).toEqual([0.2, 0]);
    // 0.3 px away with no time passed: stays.
    expect(step([0, 0], [0.3, 0], [10, 0], 0)).toEqual([0, 0]);
  });

  test("a trailing corner eases by real time", () => {
    // Directly behind (alignment -1): after one decay period 2^-10 of the gap remains.
    const after = step([0, 0], [1024, 0], [2000, 0], 0.8 / 1.8);
    expect(close(after[0], 1023)).toBe(true);
  });

  test("mid-stream frames use their real time", () => {
    const trail = new Trail();
    trail.advance(cell(0), 0, VIEW);
    trail.advance(cell(100), 0.016, VIEW);
    // Same target 2 s later: the whole 2 s counts, so it has settled.
    expect(trail.advance(cell(100), 2, VIEW)).toEqual([cell(100), false]);
  });
});

describe("cursor shapes", () => {
  test("block fills the cell", () => {
    expect(cursorQuad([10, 20], [8, 16], "block")).toEqual([[10, 20], [18, 20], [18, 36], [10, 36]]);
  });

  test("a wide block fills both cells", () => {
    expect(cursorQuad([10, 20], [16, 16], "block")).toEqual([[10, 20], [26, 20], [26, 36], [10, 36]]);
  });

  test("bar is two pixels wide", () => {
    expect(cursorQuad([10, 20], [8, 16], "bar")).toEqual([[10, 20], [12, 20], [12, 36], [10, 36]]);
  });

  test("underline is two pixels tall at the bottom", () => {
    expect(cursorQuad([10, 20], [8, 16], "underline")).toEqual([[10, 34], [18, 34], [18, 36], [10, 36]]);
  });

  test("hollow trails as a block", () => {
    expect(cursorQuad([10, 20], [8, 16], "hollow")).toEqual([[10, 20], [18, 20], [18, 36], [10, 36]]);
  });
});

describe("scene resets", () => {
  test("no cursor this frame resets", () => {
    const scene = new Scene();
    scene.begin();
    scene.observe("1", [cell(0), PANE]);
    scene.advance(0, VIEW);
    scene.begin();
    scene.observe("1", null);
    expect(scene.advance(0.016, VIEW)).toBeNull();
    scene.begin();
    scene.observe("1", [cell(100), PANE]);
    expect(scene.advance(0.032, VIEW)).toEqual([cell(100), false]);
  });

  test("the focused pane's own geometry change resets", () => {
    const scene = new Scene();
    scene.begin();
    scene.observe("1", [cell(0), PANE]);
    scene.advance(0, VIEW);
    scene.begin();
    scene.observe("1", [cell(100), [40, 0, 8, 16]]);
    expect(scene.advance(0.016, VIEW)).toEqual([cell(100), false]);
  });
});

describe("the shape stays drawable", () => {
  // No two consecutive edges turn opposite ways (zero turns allowed).
  const convex = (quad) => {
    const turns = [0, 1, 2, 3].map((i) => {
      const [a, b, c] = [quad[i], quad[(i + 1) % 4], quad[(i + 2) % 4]];
      return (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
    });
    return turns.every((t) => t >= -1e-3) || turns.every((t) => t <= 1e-3);
  };

  // Every frame of a move in each of 8 directions is finite and convex
  // (a single filled polygon with no self-intersection).
  test.each([[1, 0], [1, 1], [0, 1], [-1, 1], [-1, 0], [-1, -1], [0, -1], [1, -1]])(
    "every frame moving (%d, %d) is finite and convex",
    (dx, dy) => {
      const trail = new Trail();
      const start = [400, 300];
      const goal = [start[0] + dx * 120, start[1] + dy * 64];
      trail.advance(cursorQuad(start, [8, 16], "block"), 0, VIEW);
      const target = cursorQuad(goal, [8, 16], "block");
      const frames = Array.from({ length: 40 }, (_, i) => trail.advance(target, (i + 1) * 0.016, VIEW)[0]);
      expect(frames.flat(2).every(Number.isFinite)).toBe(true);
      expect(frames.filter((quad) => !convex(quad))).toEqual([]);
    },
  );
});
