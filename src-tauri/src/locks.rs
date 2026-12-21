//! Mutex access that survives a panic elsewhere.
//!
//! With `lock().unwrap()`, one panic while a lock is held poisons it, and every
//! later command that touches the same state panics too. The state guarded here
//! (preferences, one popup session) stays usable after a panic, so the lock is
//! recovered and the event logged instead.

use std::sync::{Mutex, MutexGuard};

pub trait Lock<T> {
    fn guard(&self) -> MutexGuard<'_, T>;
}

impl<T> Lock<T> for Mutex<T> {
    fn guard(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| {
            log::warn!("Recovered a lock after a panic");
            poisoned.into_inner()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_lock_stays_usable() {
        let m = std::sync::Arc::new(Mutex::new(1));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _held = m2.lock().unwrap();
            panic!("boom");
        })
        .join();
        assert!(m.is_poisoned());
        *m.guard() += 1;
        assert_eq!(*m.guard(), 2);
    }
}
