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
    let found = HOOKS.with(|hooks| {
        let mut hooks = hooks.borrow_mut();
        let at = hooks.iter().position(|(name, _)| *name == point)?;
        Some(hooks.remove(at).1)
    });
    if let Some(act) = found {
        act();
    }
}
