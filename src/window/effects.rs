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
}

/// The window's effect mods, in layout order.
#[derive(Default)]
pub(super) struct Effects {
    slots: Vec<Slot>,
    loads: u64,
}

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
            let mut slot = kept.unwrap_or_else(|| Slot { name: name.clone(), stamp: None, load: 0, state: State::Failed, error: None, answer: None });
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
            }
            Err(error) => slot.fail(format!("{error:#}")),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Asks every loaded effect for this frame. A throw is that effect's
    /// error until it answers again; the others still run.
    pub fn paint(&mut self, input: &Value, window: &mut gpui::Window, cx: &mut gpui::App) {
        for slot in &mut self.slots {
            let State::Ready(function) = &slot.state else { continue };
            match function.call(input, window, cx) {
                Ok(answer) => {
                    slot.answer = Some(answer);
                    slot.error = None;
                }
                Err(error) => {
                    let error = format!("{error:#}");
                    if slot.error.as_ref() != Some(&error) {
                        tracing::warn!(mod_name = %slot.name, "effect.js: {error}");
                    }
                    slot.answer = None;
                    slot.error = Some(error);
                }
            }
        }
    }

    /// `(mod, error)` for each effect that failed to load or to answer.
    pub fn errors(&self) -> impl Iterator<Item = (&str, &str)> {
        self.slots.iter().filter_map(|slot| Some((slot.name.as_str(), slot.error.as_deref()?)))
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
        self.error = Some(error);
    }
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

    fn wanted(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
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
        assert_eq!(effects.errors().collect::<Vec<_>>(), [("glow", "current")]);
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
        let errors: Vec<_> = effects.errors().collect();
        assert_eq!(errors, [("gone", "no mod folder named \"gone\""), ("plain", "the mod has no effect.js")]);
    }

    #[test]
    fn a_failed_load_waits_for_an_edit_then_retries() {
        let mut effects = Effects::default();
        effects.plan(&wanted(&["glow"]), |name| folder(name, 1));
        effects.finish("glow", 1, Err(anyhow::anyhow!("syntax error")));

        assert!(effects.plan(&wanted(&["glow"]), |name| folder(name, 1)).is_empty(), "no retry until the folder changes");
        assert_eq!(effects.errors().collect::<Vec<_>>(), [("glow", "syntax error")]);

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
