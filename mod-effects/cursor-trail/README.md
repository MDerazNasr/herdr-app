# cursor-trail

A vim/kitty-style cursor trail for Herdr, as an effect mod. When the focused
terminal's cursor moves, a four-corner shape stretches from where it was to
where it is, then shrinks back into it. The front stays on the cursor; the
tail eases by real time, so it looks the same at any frame rate.

It needs a Herdr with effect mods (`effect.js`, the layout's `"effects"`).

## Install

1. Copy `effect.js` and `trail.js` into `mods/cursor-trail/` in Herdr's home
   (the folder that holds `layouts/` and `herdr.d.ts`).
2. In `layouts/<your layout>.json`, add `"effects": ["cursor-trail"]` at the
   root.
3. From Herdr's home, `herdr-app check mods/cursor-trail` should print
   `check passed: mods/cursor-trail`.

To turn it off, remove it from `"effects"`.

## How it works

- `trail.js` is the motion and nothing else: pure functions and two small
  classes. Callers pass the time, so tests drive it directly. It is a line-for-line
  port of the built-in version's `cursor_trail.rs`.
- `effect.js` is the adapter. Herdr calls `frame(input)` while the window
  paints, after the terminals, so `input.cursors` holds this frame's cursor
  positions. It answers one polygon in the cursor's color with
  `animating: true` while the trail moves, and `null` once it settles, so a
  still window costs nothing.
- Leading corners jump to the cursor; trailing corners ease toward it (fast
  sideways, slower straight behind). A corner within 0.25 px snaps.
- The trail resets instead of streaking when the window's size, scale or zoom
  changes, when the focused pane's own grid moves, when the previous pane is
  no longer on screen (a tab switch), or when no terminal has a focused
  cursor (a popup took focus). Focus moving between visible splits draws one
  trail across the divider.
- Herdr skips effects while the system asks to reduce motion.

## Tests

```sh
bun test mods/cursor-trail
```

- `trail.test.js`: the built-in version's 18 motion tests, ported one for one
  (the 8-direction convexity test runs as 8 cases).
- `effect.test.js`: the adapter, from `EffectFrame` in to `EffectOutput` out.
