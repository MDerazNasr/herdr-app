//! A mod asked from the effect layer sees what the terminals painted in the
//! same frame: the property effect mods rely on to sit exactly on a cursor.
use super::effect_layer::effect_layer;
use crate::terminal::TerminalView;
use gpui::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Point, Render, Size, Styled as _, TestAppContext, VisualTestContext, Window, div};
use herdr_shell::{PaintFunction, ShellRuntime};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};

/// Echoes the cursor it is given, and counts its calls.
const ECHO: &str = "let calls = 0; export function frame(input) { calls += 1; return { ...input, calls }; }";

struct Root {
    terminal: Entity<TerminalView>,
    frame: Rc<PaintFunction>,
    answers: Rc<RefCell<Vec<Value>>>,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (terminal, frame, answers) = (self.terminal.clone(), self.frame.clone(), self.answers.clone());
        div().size_full().relative().child(self.terminal.clone()).child(effect_layer(move |window, cx| {
            let cursor = terminal.read(cx).painted_cursor().expect("the terminal painted its cursor");
            let input = json!({ "x": f32::from(cursor.cell.origin.x), "y": f32::from(cursor.cell.origin.y) });
            answers.borrow_mut().push(frame.call(&input, window, cx).expect("the mod answered"));
            false
        }))
    }
}

/// A scratch mod folder, removed when the test ends.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open<'a>(name: &str, cx: &'a mut TestAppContext) -> (Entity<Root>, Rc<RefCell<Vec<Value>>>, Folder, &'a mut VisualTestContext) {
    cx.update(gpui_base::init);
    cx.update(herdr_shell::init);
    let dir = Folder(std::env::temp_dir().join(format!("herdr-paint-call-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).expect("scratch folder");
    std::fs::write(dir.0.join("effect.js"), ECHO).expect("write module");
    let path = dir.0.clone();
    let answers: Rc<RefCell<Vec<Value>>> = Rc::default();
    let seen = answers.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let module = herdr_shell::prepare_paint_module(&path, "effect.js").expect("prepare the mod");
        let frame = ShellRuntime::load_paint_function(module, "frame", herdr_shell::policy::default(), window, cx)
            .expect("load the mod");
        let terminal = cx.new(|cx| TerminalView::attach(crate::hc::offline(), "t1".into(), (40, 5), cx));
        Root { terminal, frame: Rc::new(frame), answers: seen }
    });
    cx.run_until_parked();
    (root, answers, dir, cx)
}

/// Where cell (col, row) starts, from the grid the terminal reports painting.
fn cell(root: &Entity<Root>, cx: &mut VisualTestContext, col: f32, row: f32) -> (f64, f64) {
    let (origin, size): (Point<Pixels>, Size<Pixels>) =
        root.read_with(cx, |root, cx| root.terminal.read(cx).painted_cursor().expect("painted").grid);
    (f64::from(f32::from(origin.x + size.width * col)), f64::from(f32::from(origin.y + size.height * row)))
}

/// The position a mod answered with. JSON may carry 10.0 back as 10.
fn position(answer: &Value) -> (f64, f64) {
    (answer["x"].as_f64().expect("x"), answer["y"].as_f64().expect("y"))
}

#[gpui::test]
fn the_mod_sees_the_cursor_painted_in_the_same_frame(cx: &mut TestAppContext) {
    let (root, answers, _dir, cx) = open("same-frame", cx);
    assert_eq!(position(answers.borrow().last().expect("asked on the first frame")), cell(&root, cx, 0., 0.));
    let asked = answers.borrow().len();

    // Row 3, column 8 (1-based): the cursor jumps there, then one frame draws.
    root.update(cx, |root, cx| root.terminal.update(cx, |t, cx| t.ingest_test_output(b"\x1b[3;8H", cx)));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    let answers = answers.borrow();
    assert!(answers.len() > asked, "the move drew no frame");
    assert_eq!(position(answers.last().expect("an answer")), cell(&root, cx, 7., 2.), "the mod saw a stale cursor");
}

#[gpui::test]
fn the_mod_is_asked_once_per_paint_and_keeps_its_state(cx: &mut TestAppContext) {
    let (_root, answers, _dir, cx) = open("once-per-paint", cx);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    let answers = answers.borrow();
    let calls: Vec<Value> = answers.iter().map(|answer| answer["calls"].clone()).collect();
    let expected: Vec<Value> = (1..=answers.len()).map(|n| json!(n)).collect();
    assert!(answers.len() >= 2, "only {} paints", answers.len());
    assert_eq!(calls, expected);
}
