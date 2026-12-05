// A vim/kitty-style cursor trail, as a Herdr effect mod. Herdr calls frame()
// while the window paints, after the terminals, so the cursor positions here
// are this frame's: the trail's front sits on the cursor with no lag.
import { Scene, cursorQuad } from "./trail.js";

const scene = new Scene();

/**
 * Types from herdr.d.ts at the top of Herdr's home (two folders up).
 * @param {import("../../herdr").EffectFrame} input
 * @returns {import("../../herdr").EffectOutput | null}
 */
export function frame({ now, viewport, cursors, panes }) {
  scene.begin();
  for (const pane of panes) scene.observe(pane.pane, null);
  const focused = cursors.find((cursor) => cursor.focused);
  for (const cursor of cursors) {
    if (cursor !== focused) scene.observe(cursor.pane, null);
  }
  if (focused) {
    const { x, y, width, height, shape, grid } = focused;
    const bounds = [grid.x, grid.y, grid.cell_width, grid.cell_height];
    scene.observe(focused.pane, [cursorQuad([x, y], [width, height], shape), bounds]);
  }
  const drawn = scene.advance(now / 1000, viewport);
  // Like the built-in trail: draw only while moving; at rest the terminal's
  // own cursor is enough, and answering nothing lets Herdr stop asking.
  if (!focused || !drawn || !drawn[1]) return null;
  return { shapes: [{ polygon: drawn[0], color: focused.color }], animating: true };
}
