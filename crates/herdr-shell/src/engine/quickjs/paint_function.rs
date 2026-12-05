// HERDR: effect mods are asked what to draw while the window paints.
//! A module export the host calls synchronously while a frame paints.
//!
//! The host reads what the frame has just painted (where a terminal drew its
//! cursor, say) and asks a mod what to draw over it, in the same frame. That is
//! the only way an effect can sit exactly on something that moved this frame:
//! a view's `render` runs before layout and paint, so it can only ever see the
//! previous frame's positions.
//!
//! It is safe there for the reasons the other frame-path calls are
//! (`render_virtual_items`, `describe_dock_chrome`):
//! * The call runs under [`ScopePhase::Layout`], which forbids `cx.notify()`,
//!   creating retained state and registering callbacks.
//! * Nothing is drained afterwards: a promise continuation is unbounded
//!   application code, and a frame is the last place to run one. A promise is
//!   refused as an answer for the same reason.
//! * The module lives in a runtime of its own, so the call cannot be inside
//!   another script's call, and the only way back into it is from itself
//!   through a host call. That is refused rather than run.
//! * Arguments and answers cross as JSON: plain data, nothing retained.

use std::{cell::Cell, path::Path, rc::Rc};

use anyhow::{Result, anyhow};
use gpui::{App, Window};
use rquickjs::{Exception, Function, Module, Persistent, Value};

use super::{ApplicationModuleLease, ShellRuntime, module_name, prepare_module, scheduler};
use crate::{
    policy::Policy,
    scope::{self, ScopePhase},
};

/// One export of a module, evaluated once and then called while frames paint.
///
/// Module-scope state lives as long as this does, so an effect can keep what
/// it drew last frame between calls.
pub struct PaintFunction {
    // Dropped before the runtime that owns the value it points at.
    function: Persistent<Function<'static>>,
    policy: Rc<Policy>,
    running: Cell<bool>,
    _lease: ApplicationModuleLease,
    runtime: Rc<ShellRuntime>,
}

/// A module found and its dependencies fetched, ready to load.
///
/// Preparing may fetch Git dependencies, so it is done off the UI thread and
/// never while a frame paints; loading is then quick and runs on it.
pub struct PreparedModule {
    root: std::path::PathBuf,
    entry: String,
    dependencies: std::collections::BTreeMap<String, crate::dependencies::MaterializedDependency>,
}

/// Finds `entry` in `directory` and fetches what its manifest depends on.
/// Blocking: call it from a background task.
pub fn prepare_paint_module(directory: &Path, entry: &str) -> Result<PreparedModule> {
    let (root, dependencies) = prepare_module(
        &crate::dependencies::GitDependencyStore::for_user()?,
        directory,
        entry,
    )?;
    Ok(PreparedModule {
        root,
        entry: entry.to_owned(),
        dependencies,
    })
}

impl ShellRuntime {
    /// Loads a prepared module in a runtime of its own and keeps its `export`,
    /// which must be a function. The module's top level runs now, with an
    /// event's powers, as a view's module would when it loads.
    pub fn load_paint_function(
        module: PreparedModule,
        export: &str,
        policy: Rc<Policy>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<PaintFunction> {
        let PreparedModule {
            root,
            entry,
            dependencies,
        } = module;
        let runtime = Self::new_isolated()?;
        let lease = runtime
            .app_modules
            .register_with_dependencies(root.clone(), dependencies);
        let name = module_name(&root, ".herdr-paint.js", &lease);
        let specifier = serde_json::to_string(&format!("./{entry}"))?;
        let quoted = serde_json::to_string(export)?;
        let source =
            format!("import {{ {quoted} as entry }} from {specifier};\nexport {{ entry }};");
        let function = {
            let (_scope, _) = scope::enter_with_application(
                &runtime,
                window,
                cx,
                ScopePhase::Event,
                None,
                policy.clone(),
                None,
            );
            let function = runtime.with_jit_suspended(|| {
                runtime.with_js(|ctx| {
                    let (module, loaded) = Module::declare(ctx.clone(), name, source)?.eval()?;
                    loaded.finish::<()>()?;
                    let entry: Value = module.get("entry")?;
                    let Some(function) = entry.as_function() else {
                        return Err(Exception::throw_type(
                            ctx,
                            &format!(
                                "expected {quoted} to be a function, found {}",
                                entry.type_name()
                            ),
                        ));
                    };
                    Ok(Persistent::save(ctx, function.clone()))
                })
            })?;
            scheduler::drain_jobs_transactionally(&runtime, window, cx)?;
            function
        };
        Ok(PaintFunction {
            function,
            policy,
            running: Cell::new(false),
            _lease: lease,
            runtime,
        })
    }
}

impl PaintFunction {
    /// Calls the function with `argument` and returns what it returned, as
    /// JSON (`undefined` reads as `null`).
    ///
    /// # Errors
    /// A throw, a promise for an answer, an answer JSON cannot carry, or a
    /// call from inside this same call.
    pub fn call(
        &self,
        argument: &serde_json::Value,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<serde_json::Value> {
        if self.running.replace(true) {
            return Err(anyhow!(
                "this paint function is already running; a call from inside itself is refused"
            ));
        }
        let _running = Running(&self.running);
        let _painting = Painting::enter();
        let argument = serde_json::to_string(argument)?;
        let (_scope, _) = scope::enter_with_application(
            &self.runtime,
            window,
            cx,
            ScopePhase::Layout,
            None,
            self.policy.clone(),
            None,
        );
        let answer = self.runtime.metrics.time_frame_script(|| {
            self.runtime.with_js(|ctx| {
                let function = self.function.clone().restore(ctx)?;
                let produced: Value = function.call((ctx.json_parse(argument)?,))?;
                if produced.is_promise() {
                    return Err(Exception::throw_type(
                        ctx,
                        "a paint function must return its answer, not a promise: it runs while a frame paints and cannot wait",
                    ));
                }
                ctx.json_stringify(produced)?.map(|text| text.to_string()).transpose()
            })
        })?;
        Ok(match answer {
            Some(text) => serde_json::from_str(&text)?,
            None => serde_json::Value::Null,
        })
    }

    /// The runtime the module lives in.
    pub fn runtime(&self) -> &Rc<ShellRuntime> {
        &self.runtime
    }
}

thread_local! {
    static PAINTING: Cell<u32> = const { Cell::new(0) };
}

/// Whether a paint function is running on this thread: host modules that
/// act on the app refuse calls then (see `HostModule::refused_while_painting`).
pub(crate) fn painting() -> bool {
    PAINTING.with(|depth| depth.get() > 0)
}

/// Marks a paint call for as long as it lasts.
struct Painting;

impl Painting {
    fn enter() -> Self {
        PAINTING.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for Painting {
    fn drop(&mut self) {
        PAINTING.with(|depth| depth.set(depth.get() - 1));
    }
}

/// Clears the running flag however the call ends.
struct Running<'a>(&'a Cell<bool>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
