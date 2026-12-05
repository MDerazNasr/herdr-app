//! A module export the host calls while a window paints.
//!
//! Each test writes a real module to disk and calls it from a real window, so
//! success means the module loaded through the same resolver an application's
//! does, and the call ran inside a host scope the way a paint would make it.

use std::{cell::RefCell, ops::Deref, rc::Rc};

use gpui::{IntoElement as _, TestAppContext, VisualTestContext};
use serde_json::json;

use crate::{HostModule, HostValue, PaintFunction, ShellRuntime};

#[gpui::test]
fn a_paint_function_answers_synchronously_with_data(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(
        cx,
        "export function frame(input) { return { doubled: input.n * 2, label: 'x' }; }",
    );
    let frame = load(&mut context, &dir).expect("load");

    let answer = call(&mut context, &frame, json!({ "n": 21 }));

    assert_eq!(
        answer.expect("call"),
        json!({ "doubled": 42, "label": "x" })
    );
}

#[gpui::test]
fn module_state_survives_between_calls(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(
        cx,
        "let calls = 0; export function frame() { calls += 1; return calls; }",
    );
    let frame = load(&mut context, &dir).expect("load");

    let first = call(&mut context, &frame, json!(null)).expect("first");
    let second = call(&mut context, &frame, json!(null)).expect("second");

    assert_eq!((first, second), (json!(1), json!(2)));
}

#[gpui::test]
fn a_throw_is_an_error_and_the_next_call_still_answers(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(
        cx,
        "let n = 0; export function frame() { n += 1; if (n === 1) throw new Error('boom'); return n; }",
    );
    let frame = load(&mut context, &dir).expect("load");

    let first = call(&mut context, &frame, json!(null));
    let second = call(&mut context, &frame, json!(null));

    let error = format!("{:#}", first.expect_err("the throw was swallowed"));
    assert!(
        error.contains("boom"),
        "the error lost the script's message: {error}"
    );
    assert_eq!(
        second.expect("the function stayed broken after a throw"),
        json!(2)
    );
}

#[gpui::test]
fn a_promise_is_refused(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(cx, "export async function frame() { return 1; }");
    let frame = load(&mut context, &dir).expect("load");

    let answer = call(&mut context, &frame, json!(null));

    let error = format!(
        "{:#}",
        answer.expect_err("a promise was accepted as an answer")
    );
    assert!(
        error.contains("promise"),
        "the error does not say why: {error}"
    );
}

#[gpui::test]
fn undefined_answers_null(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(cx, "export function frame() {}");
    let frame = load(&mut context, &dir).expect("load");

    assert_eq!(
        call(&mut context, &frame, json!(null)).expect("call"),
        json!(null)
    );
}

#[gpui::test]
fn a_missing_export_fails_to_load(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(cx, "export function other() {}");

    let loaded = load(&mut context, &dir);

    let error = format!("{:#}", loaded.err().expect("a module without frame loaded"));
    assert!(
        error.contains("frame"),
        "the error does not name the export: {error}"
    );
}

#[gpui::test]
fn a_non_function_export_fails_to_load(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(cx, "export const frame = 3;");

    let loaded = load(&mut context, &dir);

    let error = format!("{:#}", loaded.err().expect("a number loaded as a function"));
    assert!(
        error.contains("function"),
        "the error does not say what was expected: {error}"
    );
}

/// The paint call has the powers of a frame call, not an event's: it may not
/// notify, spawn or keep state outside the module.
#[gpui::test]
fn the_call_runs_with_frame_powers_not_event_powers(cx: &mut TestAppContext) {
    cx.update(crate::init);
    crate::export_module(HostModule::new("paint_probe_phase").function("phase", |_| {
        Ok(HostValue::Str(
            crate::scope::current_phase()
                .map_or("none", |phase| phase.as_str())
                .to_owned(),
        ))
    }))
    .expect("register probe");
    let (dir, mut context) = setup(
        cx,
        "import { phase } from 'paint_probe_phase'; export function frame() { return phase(); }",
    );
    let frame = load(&mut context, &dir).expect("load");

    let answer = call(&mut context, &frame, json!(null));

    assert_eq!(answer.expect("call"), json!("layout"));
    crate::clear_exported_modules();
}

/// Painting never runs script, so a paint function can only be reached again
/// from inside itself through a host call. That must be refused, not run, and
/// the outer call must finish normally.
#[gpui::test]
fn a_reentrant_call_is_refused_and_the_outer_call_finishes(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let slot: Rc<RefCell<Option<Rc<PaintFunction>>>> = Rc::default();
    let inner = slot.clone();
    crate::export_module(
        HostModule::new("paint_probe_reenter").function("reenter", move |_| {
            let frame = inner
                .borrow()
                .clone()
                .expect("the function is loaded before it is called");
            let answer =
                crate::with_current(|window, cx| frame.call(&serde_json::Value::Null, window, cx))
                    .expect("a host call runs inside a scope");
            Ok(HostValue::Str(match answer {
                Ok(value) => format!("ran: {value}"),
                Err(error) => format!("refused: {error:#}"),
            }))
        }),
    )
    .expect("register probe");
    let (dir, mut context) = setup(
        cx,
        "import { reenter } from 'paint_probe_reenter';\n\
         let depth = 0;\n\
         export function frame() { depth += 1; const inner = reenter(); depth -= 1; return { inner, depth }; }",
    );
    let frame = Rc::new(load(&mut context, &dir).expect("load"));
    *slot.borrow_mut() = Some(frame.clone());

    let answer = call(&mut context, &frame, json!(null)).expect("the outer call failed");

    let inner = answer["inner"].as_str().expect("inner answer").to_owned();
    assert!(
        inner.starts_with("refused:"),
        "the re-entrant call ran: {inner}"
    );
    assert!(
        inner.contains("already running"),
        "the refusal does not say why: {inner}"
    );
    assert_eq!(answer["depth"], json!(0));
    slot.borrow_mut().take();
    crate::clear_exported_modules();
}

#[gpui::test]
fn each_call_is_counted_as_frame_script_time(cx: &mut TestAppContext) {
    let (dir, mut context) = setup(cx, "export function frame() { return 1; }");
    let frame = load(&mut context, &dir).expect("load");
    let before = frame.runtime().read_metrics().frame_script_calls();

    call(&mut context, &frame, json!(null)).expect("first");
    call(&mut context, &frame, json!(null)).expect("second");

    assert_eq!(
        frame.runtime().read_metrics().frame_script_calls() - before,
        2
    );
}

/// A host module can refuse calls made while a frame paints, so drawing can't
/// act on the app; the same function still works outside painting.
#[gpui::test]
fn a_module_refused_while_painting_does_nothing_from_a_paint_call(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let pokes: Rc<std::cell::Cell<u32>> = Rc::default();
    let counted = pokes.clone();
    crate::export_module(
        HostModule::new("paint_probe_effectful")
            .function("poke", move |_| {
                counted.set(counted.get() + 1);
                Ok(HostValue::Null)
            })
            .refused_while_painting(),
    )
    .expect("register probe");
    let (dir, mut context) = setup(
        cx,
        "import { poke } from 'paint_probe_effectful';\n\
         poke();\n\
         export function frame() { try { poke(); return 'ran'; } catch (error) { return String(error.message ?? error); } }",
    );
    let frame = load(&mut context, &dir).expect("load");
    assert_eq!(pokes.get(), 1, "the module's top level may call it");

    let answer = call(&mut context, &frame, json!(null)).expect("call");

    let answer = answer.as_str().expect("a message").to_owned();
    assert!(
        answer.contains("while a frame paints"),
        "the paint call reached the host: {answer}"
    );
    assert_eq!(pokes.get(), 1, "the refused call did nothing");
    crate::clear_exported_modules();
}

/// Preparing fetches dependencies, so it runs on a background thread.
#[test]
fn a_prepared_module_can_be_made_on_another_thread() {
    fn send<T: Send + 'static>() {}
    send::<crate::PreparedModule>();
}

fn setup(cx: &mut TestAppContext, source: &str) -> (tempfile::TempDir, VisualTestContext) {
    cx.update(crate::init);
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("effect.js"), source).expect("write module");
    let window = cx.add_window(|_, _| Empty);
    let context = VisualTestContext::from_window(*window.deref(), cx);
    (dir, context)
}

fn load(context: &mut VisualTestContext, dir: &tempfile::TempDir) -> anyhow::Result<PaintFunction> {
    let module = crate::prepare_paint_module(dir.path(), "effect.js")?;
    context.update(|window, cx| {
        ShellRuntime::load_paint_function(module, "frame", crate::policy::default(), window, cx)
    })
}

fn call(
    context: &mut VisualTestContext,
    frame: &PaintFunction,
    argument: serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    context.update(|window, cx| frame.call(&argument, window, cx))
}

struct Empty;

impl gpui::Render for Empty {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::Empty.into_any_element()
    }
}
