//! A window-wide layer for decorative effects such as the cursor trail.
//! The window paints it after the layout (above every pane and divider) and
//! before overlays and popups. It has no hitbox, so presses, drags and text
//! selection reach whatever is under it.

use gpui::{AnyElement, App, IntoElement as _, Styled as _, Window, canvas};

/// `paint` draws one frame of the effect and answers whether it is still
/// moving; only then is another frame requested, so a settled effect costs
/// nothing. With reduced motion the effect isn't drawn at all.
pub(super) fn effect_layer(paint: impl FnOnce(&mut Window, &mut App) -> bool + 'static) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            if !cx.reduce_motion() && paint(window, cx) {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::effect_layer;
    use gpui::{
        Context, InteractiveElement as _, IntoElement, MouseButton, Modifiers, ParentElement as _, Render, Styled as _,
        TestAppContext, VisualTestContext, Window, div, point, px,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    /// A pressable area with the layer over it. The layer's effect keeps
    /// moving for `moving_frames` paints, then settles.
    struct Root {
        presses: Rc<Cell<usize>>,
        paints: Rc<Cell<usize>>,
        moving_frames: usize,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (presses, paints, moving_frames) = (self.presses.clone(), self.paints.clone(), self.moving_frames);
            div()
                .size_full()
                .relative()
                .child(div().id("under").size_full().on_mouse_down(MouseButton::Left, move |_, _, _| presses.set(presses.get() + 1)))
                .child(effect_layer(move |_, _| {
                    paints.set(paints.get() + 1);
                    paints.get() <= moving_frames
                }))
        }
    }

    fn open(moving_frames: usize, cx: &mut TestAppContext) -> (Rc<Cell<usize>>, Rc<Cell<usize>>, &mut VisualTestContext) {
        let (presses, paints) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let root = Root { presses: presses.clone(), paints: paints.clone(), moving_frames };
        let (_, cx) = cx.add_window_view(move |_, _| root);
        cx.run_until_parked();
        (presses, paints, cx)
    }

    /// Delivers the next frame as the platform would; the test platform
    /// redraws what that frame invalidated. Answers how many requests were waiting.
    fn next_frame(cx: &mut VisualTestContext) -> usize {
        let requests = cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        requests
    }

    #[gpui::test]
    fn a_press_reaches_what_is_under_the_layer(cx: &mut TestAppContext) {
        let (presses, paints, cx) = open(0, cx);
        assert_eq!(paints.get(), 1, "the layer drew");
        cx.simulate_mouse_down(point(px(50.), px(50.)), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(point(px(50.), px(50.)), MouseButton::Left, Modifiers::default());
        assert_eq!(presses.get(), 1);
    }

    #[gpui::test]
    fn a_settled_effect_requests_no_frames(cx: &mut TestAppContext) {
        let (_, paints, cx) = open(0, cx);
        assert_eq!(next_frame(cx), 0);
        assert_eq!(paints.get(), 1, "nothing drew again");
    }

    #[gpui::test]
    fn a_moving_effect_draws_until_it_settles(cx: &mut TestAppContext) {
        let (_, paints, cx) = open(2, cx);
        assert_eq!(next_frame(cx), 1, "moving after the first paint");
        assert_eq!(next_frame(cx), 1, "still moving after the second");
        assert_eq!(next_frame(cx), 0, "settled on the third");
        assert_eq!(paints.get(), 3);
    }

    #[gpui::test]
    fn reduced_motion_draws_nothing(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, paints, cx) = open(5, cx);
        assert_eq!(next_frame(cx), 0);
        assert_eq!(paints.get(), 0);
    }
}
