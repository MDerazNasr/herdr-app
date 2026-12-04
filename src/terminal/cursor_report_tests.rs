//! What a terminal reports about its painted cursor (see `CursorReport`).
use super::{CursorReport, TerminalView};
use crate::vt::CursorShape;
use gpui::{AppContext as _, Bounds, Context, Entity, Hsla, IntoElement, ParentElement as _, Pixels, Point, Render, Size, Styled as _, TestAppContext, VisualTestContext, Window, div, point, rgb, size};

struct Root(Entity<TerminalView>);
impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// A painted 40x5 terminal that has received `output`.
fn painted<'a>(output: &[u8], cx: &'a mut TestAppContext) -> (Entity<Root>, &'a mut VisualTestContext) {
    cx.update(gpui_base::init);
    let output = output.to_vec();
    let (root, cx) = cx.add_window_view(move |_, cx| {
        Root(cx.new(|cx| {
            let terminal = TerminalView::attach(crate::hc::offline(), "t1".into(), (40, 5), cx);
            terminal.grid.borrow_mut().vt.write(&output);
            terminal
        }))
    });
    cx.run_until_parked();
    (root, cx)
}

fn focus(root: &Entity<Root>, cx: &mut VisualTestContext) {
    root.update_in(cx, |root, window, cx| {
        let handle = root.0.read(cx).focus.clone();
        handle.focus(window, cx);
    });
    cx.run_until_parked();
}

fn report(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<CursorReport> {
    root.read_with(cx, |root, cx| root.0.read(cx).painted_cursor())
}

/// Where cell (col, row) starts, and one cell's size, from the painted grid.
fn cell_at(root: &Entity<Root>, cx: &mut VisualTestContext, col: f32, row: f32) -> (Point<Pixels>, Size<Pixels>) {
    root.read_with(cx, |root, cx| {
        let g = root.0.read(cx).grid.borrow();
        (point(g.origin.x + g.cell.width * col, g.origin.y + g.cell.height * row), g.cell)
    })
}

#[gpui::test]
fn the_focused_cursor_reports_its_cell_shape_and_color(cx: &mut TestAppContext) {
    // Red cursor (OSC 12), steady bar (DECSCUSR 6), after "abc" on the second row.
    let (root, cx) = painted(b"\x1b]12;#ff0000\x07\x1b[6 q\r\nabc", cx);
    focus(&root, cx);
    let (at, cell) = cell_at(&root, cx, 3., 1.);
    let report = report(&root, cx).expect("a painted cursor");
    assert_eq!(report.cell, Bounds::new(at, cell));
    assert!(report.shape == CursorShape::Bar);
    assert_eq!(report.color, Hsla::from(rgb(0xff0000)));
    assert!(report.focused);
}

#[gpui::test]
fn the_report_carries_the_grid_geometry(cx: &mut TestAppContext) {
    let (root, cx) = painted(b"", cx);
    let (origin, cell) = cell_at(&root, cx, 0., 0.);
    assert_eq!(report(&root, cx).expect("a painted cursor").grid, (origin, cell));
}

#[gpui::test]
fn an_underline_cursor_reports_its_shape(cx: &mut TestAppContext) {
    let (root, cx) = painted(b"\x1b[4 q", cx);
    focus(&root, cx);
    assert!(report(&root, cx).expect("a painted cursor").shape == CursorShape::Underline);
}

#[gpui::test]
fn a_cursor_on_a_wide_character_covers_both_cells(cx: &mut TestAppContext) {
    // A wide character at the start of the row, then the cursor back onto it.
    let (root, cx) = painted("\u{4e2d}\x1b[H".as_bytes(), cx);
    let (at, cell) = cell_at(&root, cx, 0., 0.);
    let report = report(&root, cx).expect("a painted cursor");
    assert_eq!(report.cell, Bounds::new(at, size(cell.width * 2.0, cell.height)));
}

#[gpui::test]
fn an_unfocused_terminal_reports_it_is_not_focused(cx: &mut TestAppContext) {
    let (root, cx) = painted(b"abc", cx);
    assert!(!report(&root, cx).expect("a painted cursor").focused);
}

#[gpui::test]
fn a_hidden_cursor_reports_nothing(cx: &mut TestAppContext) {
    let (root, cx) = painted(b"abc", cx);
    assert!(report(&root, cx).is_some(), "shown first");
    root.update(cx, |root, cx| root.0.update(cx, |t, cx| {
        t.grid.borrow_mut().vt.write(b"\x1b[?25l");
        cx.notify();
    }));
    cx.run_until_parked();
    assert!(report(&root, cx).is_none(), "DECTCEM off hides it");
}
