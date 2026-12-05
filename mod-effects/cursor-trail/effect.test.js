// frame(): the effect.js adapter between Herdr's EffectFrame and the trail.
// Each test loads a fresh copy, since the trail lives in module state.
import { expect, test } from "bun:test";

let copies = 0;
const fresh = async () => (await import(`./effect.js?copy=${copies++}`)).frame;

const VIEW = { width: 800, height: 600, scale: 2, zoom: 1 };
const GRID = { x: 0, y: 0, cell_width: 8, cell_height: 16 };
const cursor = (pane, x, extra = {}) => ({
  pane, terminal: `t${pane}`, focused: true, x, y: 0, width: 8, height: 16,
  shape: "block", color: "#c0caf5ff", grid: GRID, ...extra,
});
const pane = (id, x, focused = true) => ({ pane: id, terminal: `t${id}`, focused, x, y: 0, width: 400, height: 600 });
const input = (now, cursors, panes = cursors.map((c) => pane(c.pane, 0, c.focused))) =>
  ({ now, viewport: VIEW, cursors, panes });

test("a still cursor draws nothing and asks for no frames", async () => {
  const frame = await fresh();
  expect(frame(input(0, [cursor("a", 0)]))).toBeNull();
  expect(frame(input(16, [cursor("a", 0)]))).toBeNull();
});

test("a move draws one polygon in the cursor's color, front on the cursor, and animates", async () => {
  const frame = await fresh();
  frame(input(0, [cursor("a", 0)]));
  const out = frame(input(16, [cursor("a", 100)]));
  expect(out.animating).toBe(true);
  expect(out.shapes.length).toBe(1);
  const [{ polygon, color }] = out.shapes;
  expect(color).toBe("#c0caf5ff");
  expect([polygon[1], polygon[2]]).toEqual([[108, 0], [108, 16]]);
  expect(polygon[0][0]).toBeGreaterThan(0);
  expect(polygon[0][0]).toBeLessThan(100);
});

test("the trail settles, then draws nothing and stops animating", async () => {
  const frame = await fresh();
  frame(input(0, [cursor("a", 0)]));
  frame(input(16, [cursor("a", 100)]));
  expect(frame(input(2000, [cursor("a", 100)]))).toBeNull();
});

test("now is milliseconds: 50 ms into a move the tail is still easing", async () => {
  const frame = await fresh();
  frame(input(0, [cursor("a", 0)]));
  frame(input(16, [cursor("a", 100)]));
  const out = frame(input(66, [cursor("a", 100)]));
  expect(out?.animating).toBe(true);
  expect(out.shapes[0].polygon[0][0]).toBeLessThan(100);
});

test("only the focused cursor trails", async () => {
  const frame = await fresh();
  const other = (x) => cursor("b", x, { focused: false, color: "#ff0000ff" });
  // The unfocused cursor comes first, and it is the one that moves.
  frame(input(0, [other(300), cursor("a", 0)]));
  expect(frame(input(16, [other(500), cursor("a", 0)]))).toBeNull();
});

test("no focused cursor draws nothing", async () => {
  const frame = await fresh();
  expect(frame(input(0, [cursor("a", 0, { focused: false })]))).toBeNull();
  expect(frame(input(0, []))).toBeNull();
});

test("a pane that stopped being visible starts no streak (tab switch)", async () => {
  const frame = await fresh();
  frame(input(0, [cursor("a", 0)]));
  expect(frame(input(16, [cursor("c", 300)]))).toBeNull();
});

test("a visible pane without a painted cursor still counts as visible", async () => {
  const frame = await fresh();
  // Focus moves from a to b; a no longer paints a cursor but is still on screen.
  frame(input(0, [cursor("a", 0)], [pane("a", 0), pane("b", 400, false)]));
  const out = frame(input(16, [cursor("b", 500)], [pane("a", 0, false), pane("b", 400)]));
  expect(out?.animating).toBe(true);
});

test("the answer is what Herdr accepts: 4 finite points, a #rrggbbaa color", async () => {
  const frame = await fresh();
  frame(input(0, [cursor("a", 0)]));
  const out = JSON.parse(JSON.stringify(frame(input(16, [cursor("a", 100, { y: 32 })]))));
  const [{ polygon, color }] = out.shapes;
  expect(polygon.length).toBe(4);
  expect(polygon.every((p) => p.length === 2 && p.every(Number.isFinite))).toBe(true);
  expect(color).toMatch(/^#[0-9a-f]{8}$/);
});
