//! An engine that starts when it is needed, again after a crash, and stops
//! when nobody used it for a while.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use crate::{Error, Result};

pub(crate) struct Slot<T> {
    engine: Mutex<Option<Arc<T>>>,
    used: Mutex<Instant>,
    is_running: fn(&T) -> bool,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T> Slot<T> {
    pub(crate) fn new(is_running: fn(&T) -> bool) -> Self {
        Self {
            engine: Mutex::default(),
            used: Mutex::new(Instant::now()),
            is_running,
        }
    }

    /// Everybody who comes while it starts waits for the same one.
    pub(crate) fn get(&self, start: impl FnOnce() -> Result<Arc<T>>) -> Result<Arc<T>> {
        let mut engine = lock(&self.engine);
        *lock(&self.used) = Instant::now();
        if let Some(engine) = engine.as_ref().filter(|engine| (self.is_running)(engine)) {
            return Ok(engine.clone());
        }
        // The old process has to be gone before a new one uses its folder.
        *engine = None;
        let new = start()?;
        *engine = Some(new.clone());
        Ok(new)
    }

    /// Without starting it.
    pub(crate) fn running(&self) -> Option<Arc<T>> {
        let engine = lock(&self.engine);
        engine
            .as_ref()
            .filter(|engine| (self.is_running)(engine))
            .cloned()
    }

    pub(crate) fn stop(&self) {
        lock(&self.engine).take();
    }

    pub(crate) fn stop_idle(&self, after: Duration) -> bool {
        let mut engine = lock(&self.engine);
        // Who uses it holds it.
        let busy = engine
            .as_ref()
            .is_none_or(|engine| Arc::strong_count(engine) > 1);
        if busy || lock(&self.used).elapsed() < after {
            return false;
        }
        engine.take().is_some()
    }

    /// Does something with the engine, and once more when it crashed meanwhile.
    pub(crate) fn with<R>(
        &self,
        start: impl Fn() -> Result<Arc<T>>,
        run: impl Fn(&T) -> engines::Result<R>,
    ) -> Result<R> {
        let first = run(&*self.get(&start)?);
        let answer = match first {
            Err(engines::Error::Stopped(_)) => run(&*self.get(&start)?),
            answer => answer,
        };
        *lock(&self.used) = Instant::now();
        answer.map_err(Error::Engine)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn starts_again_after_a_crash_and_stops_when_idle() {
        let slot = Slot::<AtomicBool>::new(|engine| engine.load(Ordering::Relaxed));
        let starts = AtomicUsize::new(0);
        let start = || {
            starts.fetch_add(1, Ordering::Relaxed);
            Ok(Arc::new(AtomicBool::new(true)))
        };
        let crash_once = |engine: &AtomicBool| {
            if starts.load(Ordering::Relaxed) == 1 {
                engine.store(false, Ordering::Relaxed);
                return Err(engines::Error::Stopped("crash".into()));
            }
            Ok("answer")
        };
        assert!(slot.running().is_none());
        assert_eq!(slot.with(start, crash_once).unwrap(), "answer");
        assert_eq!(starts.load(Ordering::Relaxed), 2);
        let used = slot.get(start).unwrap();
        assert!(!slot.stop_idle(Duration::ZERO));
        drop(used);
        assert!(!slot.stop_idle(Duration::from_secs(60)));
        assert!(slot.stop_idle(Duration::ZERO));
        assert!(slot.running().is_none());
    }
}
