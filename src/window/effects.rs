//! Effect mods: the layout's root `effects` list. Each is a mod folder with an
//! `effect.js` whose `frame` export the window asks, while it paints, what to
//! draw over the panes. Loading happens off the frame path; painting only
//! calls what has loaded.

use herdr_shell::PaintFunction;
use serde_json::Value;
use std::{path::PathBuf, rc::Rc, time::SystemTime};

/// What the window needs to know about a mod folder to load its effect.
pub(super) struct Folder {
    pub dir: PathBuf,
    pub stamp: SystemTime,
    pub has_effect: bool,
}

/// A load to start: prepare `dir` off the UI thread, then hand the result to
/// [`Effects::finish`] with `load`.
#[derive(Debug, PartialEq)]
pub(super) struct Load {
    pub name: String,
    pub dir: PathBuf,
    pub load: u64,
}

enum State {
    Loading,
    Ready(Rc<PaintFunction>),
    Failed,
}

struct Slot {
    name: String,
    /// The folder stamp this slot was loaded (or is loading) from.
    stamp: Option<SystemTime>,
    /// Which load is current; a finished load that isn't is dropped.
    load: u64,
    state: State,
    error: Option<String>,
    answer: Option<Value>,
    /// What it drew last, drawn again on frames it isn't asked.
    shapes: Vec<Shape>,
    /// Its last call went over [`SLOW_FRAME`]; shown until a call doesn't.
    slow: Option<std::time::Duration>,
}

/// The window's effect mods, in layout order.
#[derive(Default)]
pub(super) struct Effects {
    slots: Vec<Slot>,
    loads: u64,
    /// The first painted frame: `now` counts from here.
    origin: Option<std::time::Instant>,
    /// Shapes painted in the last frame, across effects.
    painted: usize,
    /// The input effects were last asked with, `now` left out; `None` asks
    /// on the next frame whatever it brings.
    asked: Option<Value>,
    /// Some effect answered `animating` last time it was asked.
    animating: bool,
}

/// A call that takes longer than this is reported: a frame at 120 Hz is
/// 8.3 ms and the window has its own drawing to do in it. An assumed budget.
pub(super) const SLOW_FRAME: std::time::Duration = std::time::Duration::from_millis(4);

impl Effects {
    /// Matches the slots to `wanted` and answers the loads to start: a mod
    /// that is new, or whose folder changed since it loaded. A folder that is
    /// missing or has no `effect.js` is an error, not a load.
    pub fn plan(&mut self, wanted: &[String], folder: impl Fn(&str) -> Option<Folder>) -> Vec<Load> {
        let mut old = std::mem::take(&mut self.slots);
        let mut loads = Vec::new();
        for name in wanted {
            if self.slots.iter().any(|slot| &slot.name == name) {
                continue;
            }
            let kept = old.iter().position(|slot| &slot.name == name).map(|at| old.swap_remove(at));
            let found = folder(name);
            let mut slot = kept.unwrap_or_else(|| Slot { name: name.clone(), stamp: None, load: 0, state: State::Failed, error: None, answer: None, shapes: Vec::new(), slow: None });
            match found {
                None => {
                    slot.stamp = None;
                    slot.fail(format!("no mod folder named {name:?}"));
                }
                Some(f) if !f.has_effect => {
                    slot.stamp = None;
                    slot.fail("the mod has no effect.js".to_owned());
                }
                Some(f) if slot.stamp == Some(f.stamp) => {}
                Some(f) => {
                    self.loads += 1;
                    slot.stamp = Some(f.stamp);
                    slot.load = self.loads;
                    slot.state = State::Loading;
                    slot.error = None;
                    loads.push(Load { name: name.clone(), dir: f.dir, load: self.loads });
                }
            }
            self.slots.push(slot);
        }
        loads
    }

    /// Takes a finished load, unless a newer one replaced it or its mod left
    /// the list meanwhile.
    pub fn finish(&mut self, name: &str, load: u64, result: anyhow::Result<PaintFunction>) {
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.name == name && slot.load == load) else {
            return;
        };
        match result {
            Ok(function) => {
                slot.state = State::Ready(Rc::new(function));
                slot.error = None;
                slot.shapes.clear();
                self.asked = None;
            }
            Err(error) => slot.fail(format!("{error:#}")),
        }
    }

    /// Milliseconds from the first frame effects painted to `now`.
    pub fn millis_since_first_frame(&mut self, now: std::time::Instant) -> f64 {
        let origin = *self.origin.get_or_insert(now);
        now.saturating_duration_since(origin).as_secs_f64() * 1000.0
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Asks every loaded effect for this frame and paints what each answers,
    /// in layout order. A throw or an answer that can't be drawn is that
    /// effect's error until it answers well again; the others still draw.
    ///
    /// When nothing an effect reads has changed (`now` aside) and none is
    /// animating, they aren't asked: the window redrew for its own reasons,
    /// and their last shapes are drawn again. Answers whether any effect
    /// asked for another frame.
    pub fn paint(&mut self, input: &Value, window: &mut gpui::Window, cx: &mut gpui::App) -> bool {
        let mut unchanged = input.clone();
        if let Some(object) = unchanged.as_object_mut() {
            object.remove("now");
        }
        if !self.animating && self.asked.as_ref() == Some(&unchanged) {
            self.painted = paint_shapes(self.slots.iter().flat_map(|slot| &slot.shapes), window);
            return false;
        }
        self.asked = Some(unchanged);
        self.animating = false;
        for slot in &mut self.slots {
            let State::Ready(function) = &slot.state else { continue };
            let started = std::time::Instant::now();
            let output = function.call(input, window, cx).map_err(|e| format!("{e:#}")).and_then(|answer| {
                let output = parse_output(&answer);
                slot.answer = Some(answer);
                output
            });
            let took = started.elapsed();
            if took > SLOW_FRAME && slot.slow.is_none() {
                tracing::warn!(mod_name = %slot.name, "effect.js: frame took {} ms", took.as_millis());
            }
            slot.slow = (took > SLOW_FRAME).then_some(took);
            match output {
                Ok(output) => {
                    slot.error = None;
                    self.animating |= output.animating;
                    slot.shapes = output.shapes;
                }
                Err(error) => {
                    if slot.error.as_ref() != Some(&error) {
                        tracing::warn!(mod_name = %slot.name, "effect.js: {error}");
                    }
                    slot.error = Some(error);
                    slot.shapes.clear();
                }
            }
        }
        self.painted = paint_shapes(self.slots.iter().flat_map(|slot| &slot.shapes), window);
        self.animating
    }

    /// How many shapes the last frame painted.
    #[cfg(test)]
    pub fn painted(&self) -> usize {
        self.painted
    }

    /// `(mod, problem)` for each effect that failed to load or to answer,
    /// or whose last answer was slow.
    pub fn errors(&self) -> impl Iterator<Item = (&str, String)> {
        self.slots.iter().flat_map(|slot| {
            let slow = slot.slow.map(|took| format!(
                "frame took {} ms; a frame has about 8 ms for everything it draws (budget {} ms)",
                took.as_millis(), SLOW_FRAME.as_millis()
            ));
            slot.error.clone().into_iter().chain(slow).map(|problem| (slot.name.as_str(), problem))
        })
    }

    /// The last answer of each loaded effect, in layout order.
    #[cfg(test)]
    pub fn answers(&self) -> Vec<(&str, Option<&Value>)> {
        self.slots.iter().filter(|slot| matches!(slot.state, State::Ready(_))).map(|slot| (slot.name.as_str(), slot.answer.as_ref())).collect()
    }
}

impl Slot {
    fn fail(&mut self, error: String) {
        if self.error.as_ref() != Some(&error) {
            tracing::warn!(mod_name = %self.name, "effect.js: {error}");
        }
        self.state = State::Failed;
        self.answer = None;
        self.shapes.clear();
        self.error = Some(error);
    }
}

/// Most shapes one effect may draw in a frame, and most corners per shape:
/// generous for trails, rings and flashes, and a bound on per-frame work.
/// Assumed budgets, not measured limits.
pub(super) const MAX_SHAPES: usize = 64;
pub(super) const MAX_POINTS: usize = 256;

/// What an effect asked for this frame.
#[derive(Debug, Default)]
pub(super) struct Output {
    pub shapes: Vec<Shape>,
    /// Ask again next frame; otherwise the window rests until something changes.
    pub animating: bool,
}

/// A filled polygon in window pixels.
#[derive(Clone, Debug)]
pub(super) struct Shape {
    pub points: Vec<[f32; 2]>,
    pub color: gpui::Hsla,
}

/// Reads `frame`'s answer: `{ shapes?: [{ polygon: [[x, y], …], color: "#rrggbb[aa]" }], animating?: boolean }`.
/// `null` draws nothing. The error says what is wrong, for the mod's author.
pub(super) fn parse_output(answer: &Value) -> Result<Output, String> {
    if answer.is_null() {
        return Ok(Output::default());
    }
    let Some(object) = answer.as_object() else {
        return Err(format!("frame must answer an object (or nothing), not {answer}"));
    };
    let animating = match object.get("animating") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(moving)) => *moving,
        Some(other) => return Err(format!("animating must be true or false, not {other}")),
    };
    let shapes = match object.get("shapes") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(shapes)) => shapes.as_slice(),
        Some(other) => return Err(format!("shapes must be a list, not {other}")),
    };
    if shapes.len() > MAX_SHAPES {
        return Err(format!("{} shapes in one frame; at most {MAX_SHAPES}", shapes.len()));
    }
    let shapes = shapes.iter().enumerate().map(|(i, shape)| parse_shape(shape).map_err(|e| format!("shapes[{i}]: {e}"))).collect::<Result<_, _>>()?;
    Ok(Output { shapes, animating })
}

fn parse_shape(shape: &Value) -> Result<Shape, String> {
    let Some(polygon) = shape.get("polygon").and_then(Value::as_array) else {
        return Err("needs a polygon: a list of [x, y] points".into());
    };
    if polygon.len() < 3 {
        return Err(format!("a polygon needs at least 3 points, not {}", polygon.len()));
    }
    if polygon.len() > MAX_POINTS {
        return Err(format!("{} points in one polygon; at most {MAX_POINTS}", polygon.len()));
    }
    let points = polygon.iter().map(|point| {
        let coordinate = |i: usize| point.get(i).and_then(Value::as_f64).filter(|v| v.is_finite()).map(|v| v as f32);
        match (point.as_array().map(Vec::len), coordinate(0), coordinate(1)) {
            (Some(2), Some(x), Some(y)) => Ok([x, y]),
            _ => Err(format!("each point must be [x, y] with finite numbers, not {point}")),
        }
    }).collect::<Result<_, _>>()?;
    let color = shape.get("color").and_then(Value::as_str).and_then(parse_color)
        .ok_or_else(|| format!("needs a color \"#rgb\", \"#rrggbb\" or \"#rrggbbaa\", not {}", shape.get("color").unwrap_or(&Value::Null)))?;
    Ok(Shape { points, color })
}

/// Fills each shape; answers how many were painted.
fn paint_shapes<'a>(shapes: impl Iterator<Item = &'a Shape>, window: &mut gpui::Window) -> usize {
    let mut painted = 0;
    for shape in shapes {
        let mut path = gpui::PathBuilder::fill();
        let points: Vec<_> = shape.points.iter().map(|&[x, y]| gpui::point(gpui::px(x), gpui::px(y))).collect();
        path.add_polygon(&points, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, shape.color);
            painted += 1;
        }
    }
    painted
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub(super) fn parse_color(text: &str) -> Option<gpui::Hsla> {
    let hex = text.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let long = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).chain("ff".chars()).collect(),
        6 => format!("{hex}ff"),
        8 => hex.to_owned(),
        _ => return None,
    };
    let value = u32::from_str_radix(&long, 16).ok()?;
    Some(gpui::rgba(value).into())
}

/// One painted cursor as an effect mod receives it: window pixels, a shape
/// name and a `#rrggbbaa` color.
pub(super) fn cursor_input(pane: &str, terminal: &str, report: &crate::terminal::CursorReport) -> Value {
    let (origin, cell) = report.grid;
    serde_json::json!({
        "pane": pane,
        "terminal": terminal,
        "focused": report.focused,
        "x": f32::from(report.cell.origin.x),
        "y": f32::from(report.cell.origin.y),
        "width": f32::from(report.cell.size.width),
        "height": f32::from(report.cell.size.height),
        "shape": shape_name(report.shape),
        "color": color_hex(report.color),
        "grid": {
            "x": f32::from(origin.x),
            "y": f32::from(origin.y),
            "cell_width": f32::from(cell.width),
            "cell_height": f32::from(cell.height),
        },
    })
}

pub(super) fn shape_name(shape: crate::vt::CursorShape) -> &'static str {
    use crate::vt::CursorShape;
    match shape {
        CursorShape::Block => "block",
        CursorShape::Bar => "bar",
        CursorShape::Underline => "underline",
        CursorShape::Hollow => "hollow",
    }
}

pub(super) fn color_hex(color: gpui::Hsla) -> String {
    let rgba = gpui::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", byte(rgba.r), byte(rgba.g), byte(rgba.b), byte(rgba.a))
}

#[cfg(test)]
mod tests {
    use super::{Effects, Folder, Load};
    use std::{path::PathBuf, time::{Duration, SystemTime}};

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn folder(name: &str, stamp: u64) -> Option<Folder> {
        Some(Folder { dir: PathBuf::from(format!("/mods/{name}")), stamp: at(stamp), has_effect: true })
    }

    fn names(loads: &[Load]) -> Vec<(&str, u64)> {
        loads.iter().map(|load| (load.name.as_str(), load.load)).collect()
    }

    /// The errors, borrowed for comparing with literals.
    fn errors(effects: &Effects) -> Vec<(String, String)> {
        effects.errors().map(|(name, error)| (name.to_owned(), error)).collect()
    }

    fn wanted(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn an_answer_gives_filled_polygons_in_colors_and_whether_it_moves() {
        let output = super::parse_output(&serde_json::json!({
            "shapes": [
                { "polygon": [[0, 0], [10, 0], [10, 5]], "color": "#ff0000" },
                { "polygon": [[1.5, 2], [3, 4], [5, 6], [7, 8]], "color": "#00ff0080" },
            ],
            "animating": true,
        }))
        .expect("valid");

        assert!(output.animating);
        assert_eq!(output.shapes.len(), 2);
        assert_eq!(output.shapes[0].points, [[0., 0.], [10., 0.], [10., 5.]]);
        assert_eq!(output.shapes[0].color, gpui::Hsla::from(gpui::rgb(0xff0000)));
        assert_eq!(super::color_hex(output.shapes[1].color), "#00ff0080");
    }

    #[test]
    fn nothing_or_an_empty_answer_draws_nothing_and_rests() {
        for answer in [serde_json::json!(null), serde_json::json!({})] {
            let output = super::parse_output(&answer).expect("valid");
            assert!(output.shapes.is_empty() && !output.animating, "{answer}");
        }
    }

    #[test]
    fn a_wrong_answer_says_what_is_wrong() {
        let cases = [
            (serde_json::json!(3), "an object"),
            (serde_json::json!({ "shapes": 1 }), "shapes"),
            (serde_json::json!({ "animating": "yes" }), "animating"),
            (serde_json::json!({ "shapes": [{ "polygon": [[0, 0], [1, 1]], "color": "#fff" }] }), "at least 3"),
            (serde_json::json!({ "shapes": [{ "polygon": [[0, 0], [1, "x"], [2, 2]], "color": "#fff" }] }), "point"),
            (serde_json::json!({ "shapes": [{ "polygon": [[0, 0], [1, 1], [2, 2]], "color": "red" }] }), "color"),
            (serde_json::json!({ "shapes": [{ "polygon": [[0, 0], [1, 1], [2, 2]] }] }), "color"),
        ];
        for (answer, mentions) in cases {
            let error = super::parse_output(&answer).expect_err(&answer.to_string());
            assert!(error.contains(mentions), "{answer}: {error}");
        }
    }

    #[test]
    fn short_and_long_hex_colors_are_read() {
        let read = |text: &str| super::parse_color(text).map(super::color_hex);
        assert_eq!(read("#f80"), Some("#ff8800ff".into()));
        assert_eq!(read("#ff8800"), Some("#ff8800ff".into()));
        assert_eq!(read("#ff880040"), Some("#ff880040".into()));
        assert_eq!(read("ff8800"), None);
        assert_eq!(read("#ff88"), None);
    }

    #[test]
    fn an_answer_too_large_to_draw_each_frame_is_refused() {
        let point = serde_json::json!([0, 0]);
        let many_points = serde_json::json!({ "shapes": [{ "polygon": vec![point; super::MAX_POINTS + 1], "color": "#fff" }] });
        assert!(super::parse_output(&many_points).unwrap_err().contains("points"));
        let shape = serde_json::json!({ "polygon": [[0, 0], [1, 0], [1, 1]], "color": "#fff" });
        let many_shapes = serde_json::json!({ "shapes": vec![shape; super::MAX_SHAPES + 1] });
        assert!(super::parse_output(&many_shapes).unwrap_err().contains("shapes"));
    }

    #[test]
    fn a_cursor_is_given_as_plain_numbers_names_and_a_hex_color() {
        use crate::{terminal::CursorReport, vt::CursorShape};
        use gpui::{Bounds, point, px, rgb, size};
        let report = CursorReport {
            cell: Bounds::new(point(px(30.), px(40.)), size(px(16.), px(20.))),
            shape: CursorShape::Underline,
            color: rgb(0xff8000).into(),
            focused: true,
            grid: (point(px(14.), px(20.)), size(px(8.), px(20.))),
        };

        assert_eq!(super::cursor_input("pa", "t1", &report), serde_json::json!({
            "pane": "pa", "terminal": "t1", "focused": true,
            "x": 30.0, "y": 40.0, "width": 16.0, "height": 20.0,
            "shape": "underline", "color": "#ff8000ff",
            "grid": { "x": 14.0, "y": 20.0, "cell_width": 8.0, "cell_height": 20.0 },
        }));
    }

    #[test]
    fn every_cursor_shape_has_a_name() {
        use crate::vt::CursorShape;
        let names: Vec<_> = [CursorShape::Block, CursorShape::Bar, CursorShape::Underline, CursorShape::Hollow].into_iter().map(super::shape_name).collect();
        assert_eq!(names, ["block", "bar", "underline", "hollow"]);
    }

    #[test]
    fn a_color_keeps_its_alpha() {
        let half: gpui::Hsla = gpui::Rgba { r: 0.0, g: 0.0, b: 1.0, a: 0.5 }.into();
        assert_eq!(super::color_hex(half), "#0000ff80");
    }

    #[test]
    fn listed_mods_load_once_and_again_when_their_folder_changes() {
        let mut effects = Effects::default();
        let first = effects.plan(&wanted(&["glow", "trail"]), |name| folder(name, 1));
        assert_eq!(names(&first), [("glow", 1), ("trail", 2)]);
        assert_eq!(first[0].dir, PathBuf::from("/mods/glow"));

        assert!(effects.plan(&wanted(&["glow", "trail"]), |name| folder(name, 1)).is_empty(), "unchanged folders don't reload");

        let edited = effects.plan(&wanted(&["glow", "trail"]), |name| folder(name, if name == "trail" { 2 } else { 1 }));
        assert_eq!(names(&edited), [("trail", 3)]);
    }

    #[test]
    fn a_mod_removed_from_the_list_is_dropped_and_its_late_load_ignored() {
        let mut effects = Effects::default();
        effects.plan(&wanted(&["glow"]), |name| folder(name, 1));
        assert!(effects.plan(&[], |name| folder(name, 1)).is_empty());
        assert!(effects.is_empty());

        effects.finish("glow", 1, Err(anyhow::anyhow!("late")));
        assert_eq!(effects.errors().count(), 0, "a load for a mod no longer listed changed nothing");
    }

    #[test]
    fn only_the_newest_load_of_a_mod_counts() {
        let mut effects = Effects::default();
        effects.plan(&wanted(&["glow"]), |name| folder(name, 1));
        effects.plan(&wanted(&["glow"]), |name| folder(name, 2));

        effects.finish("glow", 1, Err(anyhow::anyhow!("stale")));
        assert_eq!(effects.errors().count(), 0, "the superseded load was ignored");
        effects.finish("glow", 2, Err(anyhow::anyhow!("current")));
        assert_eq!(errors(&effects), [("glow".into(), "current".into())]);
    }

    #[test]
    fn a_missing_folder_or_effect_is_an_error_and_others_still_load() {
        let mut effects = Effects::default();
        let loads = effects.plan(&wanted(&["gone", "plain", "glow"]), |name| match name {
            "gone" => None,
            "plain" => Some(Folder { dir: PathBuf::from("/mods/plain"), stamp: at(1), has_effect: false }),
            _ => folder(name, 1),
        });

        assert_eq!(names(&loads), [("glow", 1)]);
        assert_eq!(errors(&effects), [("gone".into(), "no mod folder named \"gone\"".into()), ("plain".into(), "the mod has no effect.js".into())]);
    }

    #[test]
    fn a_failed_load_waits_for_an_edit_then_retries() {
        let mut effects = Effects::default();
        effects.plan(&wanted(&["glow"]), |name| folder(name, 1));
        effects.finish("glow", 1, Err(anyhow::anyhow!("syntax error")));

        assert!(effects.plan(&wanted(&["glow"]), |name| folder(name, 1)).is_empty(), "no retry until the folder changes");
        assert_eq!(errors(&effects), [("glow".into(), "syntax error".into())]);

        let retry = effects.plan(&wanted(&["glow"]), |name| folder(name, 2));
        assert_eq!(names(&retry), [("glow", 2)]);
        assert_eq!(effects.errors().count(), 0, "a retry clears the error while it loads");
    }

    #[test]
    fn a_name_listed_twice_loads_once() {
        let mut effects = Effects::default();
        let loads = effects.plan(&wanted(&["glow", "glow"]), |name| folder(name, 1));
        assert_eq!(names(&loads), [("glow", 1)]);
    }
}
