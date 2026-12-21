//! A test's hand in the middle of an operation: what another writer does at one
//! named point, run on the thread that reaches it, once. A race is then tried
//! at the exact point it matters, with no sleeps. Nothing outside tests.

use std::cell::RefCell;

type Hook = (&'static str, Box<dyn FnOnce()>);

thread_local! {
    static HOOKS: RefCell<Vec<Hook>> = const { RefCell::new(Vec::new()) };
}

/// Run `act` when this thread next reaches `point`.
pub(crate) fn at(point: &'static str, act: impl FnOnce() + 'static) {
    HOOKS.with(|hooks| hooks.borrow_mut().push((point, Box::new(act))));
}

pub(crate) fn reach(point: &'static str) {
    if let Some(act) = take(point) {
        act();
    }
}

/// Whether this thread has a hook at `point`, used up by asking: for a place
/// that is made to fail rather than to run something.
pub(crate) fn taken(point: &'static str) -> bool {
    take(point).is_some()
}

fn take(point: &'static str) -> Option<Box<dyn FnOnce()>> {
    HOOKS.with(|hooks| {
        let mut hooks = hooks.borrow_mut();
        let at = hooks.iter().position(|(name, _)| *name == point)?;
        Some(hooks.remove(at).1)
    })
}
