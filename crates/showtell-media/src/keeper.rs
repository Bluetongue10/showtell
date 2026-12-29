//! The speech model in memory only while it works. The first that asks loads it, everyone who asks meanwhile gets
//! the same copy, and the copy goes once nothing has used it for a while.

use anyhow::Result;
use serde::Serialize;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// A loaded model. Every clone is a handle to the same copy in memory.
pub trait Shared: Clone {
    /// The model it was loaded from.
    fn id(&self) -> &str;
    /// How many handles to this copy exist, this one included.
    fn handles(&self) -> usize;
}

/// Whether the model that is wanted is in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Unloaded,
    Loading,
    Loaded,
}

enum Slot<E> {
    Empty,
    /// One caller loads, without the lock. The others wait for it.
    Loading,
    /// `idle_since` is when `sweep` first saw no handle but this one.
    Ready { model: E, idle_since: Option<Instant> },
}

pub struct Keeper<E> {
    slot: Mutex<Slot<E>>,
    changed: Condvar,
    idle_for: Duration,
}

impl<E: Shared> Keeper<E> {
    pub const fn new(idle_for: Duration) -> Self {
        Keeper { slot: Mutex::new(Slot::Empty), changed: Condvar::new(), idle_for }
    }

    /// The model `want`, from memory, or else from `load`. A caller that comes during a load waits for it rather
    /// than load a second copy. Asking for another model replaces the one kept here, and whoever holds that one
    /// keeps it until they are done.
    pub fn get(&self, want: &str, load: impl FnOnce() -> Result<E>) -> Result<E> {
        let mut slot = self.slot.lock().unwrap();
        loop {
            match &mut *slot {
                Slot::Ready { model, idle_since } if model.id() == want => {
                    *idle_since = None;
                    return Ok(model.clone());
                }
                Slot::Loading => slot = self.changed.wait(slot).unwrap(),
                _ => break,
            }
        }
        *slot = Slot::Loading;
        drop(slot);
        let unfinished = Unfinished(self);
        let loaded = load();
        std::mem::forget(unfinished);
        let mut slot = self.slot.lock().unwrap();
        *slot = match &loaded {
            Ok(model) => Slot::Ready { model: model.clone(), idle_since: None },
            Err(_) => Slot::Empty,
        };
        self.changed.notify_all();
        loaded
    }

    pub fn status(&self, want: &str) -> Status {
        match &*self.slot.lock().unwrap() {
            Slot::Loading => Status::Loading,
            Slot::Ready { model, .. } if model.id() == want => Status::Loaded,
            _ => Status::Unloaded,
        }
    }

    /// Let the model go once nothing but this keeper has held it for the idle time. Call it every few seconds with
    /// the time. Returns whether it let go.
    pub fn sweep(&self, now: Instant) -> bool {
        let mut slot = self.slot.lock().unwrap();
        let Slot::Ready { model, idle_since } = &mut *slot else { return false };
        // A handle is only made under the lock, so with none outside it none can appear until this returns.
        if model.handles() > 1 {
            *idle_since = None;
            return false;
        }
        if now.saturating_duration_since(*idle_since.get_or_insert(now)) < self.idle_for {
            return false;
        }
        *slot = Slot::Empty;
        true
    }
}

/// A load that panicked leaves the slot empty, so the callers waiting for it load again instead of waiting forever.
struct Unfinished<'a, E>(&'a Keeper<E>);

impl<E> Drop for Unfinished<'_, E> {
    fn drop(&mut self) {
        let mut slot = self.0.slot.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Slot::Empty;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A model that costs nothing to load. Its clones share one copy, as the real model's do.
    #[derive(Clone)]
    struct Fake {
        id: String,
        copy: Arc<()>,
    }

    impl Shared for Fake {
        fn id(&self) -> &str {
            &self.id
        }
        fn handles(&self) -> usize {
            Arc::strong_count(&self.copy)
        }
    }

    const IDLE: Duration = Duration::from_secs(120);

    /// Loads `id` and counts the loads.
    fn loader<'a>(id: &'a str, loads: &'a AtomicUsize) -> impl FnOnce() -> Result<Fake> + 'a {
        move || {
            loads.fetch_add(1, Ordering::SeqCst);
            Ok(Fake { id: id.into(), copy: Arc::new(()) })
        }
    }

    #[test]
    fn nothing_is_in_memory_until_asked_and_the_model_goes_after_the_idle_time() {
        let keeper = Keeper::new(IDLE);
        let loads = AtomicUsize::new(0);
        assert_eq!(keeper.status("v3"), Status::Unloaded);
        let t0 = Instant::now();
        let model = keeper.get("v3", loader("v3", &loads)).unwrap();
        assert_eq!((keeper.status("v3"), loads.load(Ordering::SeqCst)), (Status::Loaded, 1));
        drop(model);

        assert!(!keeper.sweep(t0));
        assert!(!keeper.sweep(t0 + IDLE - Duration::from_millis(1)));
        assert_eq!(keeper.status("v3"), Status::Loaded);
        assert!(keeper.sweep(t0 + IDLE));
        assert_eq!(keeper.status("v3"), Status::Unloaded);

        // The next user loads it again.
        let _again = keeper.get("v3", loader("v3", &loads)).unwrap();
        assert_eq!((keeper.status("v3"), loads.load(Ordering::SeqCst)), (Status::Loaded, 2));
    }

    #[test]
    fn a_model_in_use_stays_however_long_and_its_users_share_one_copy() {
        let keeper = Keeper::new(IDLE);
        let loads = AtomicUsize::new(0);
        let t0 = Instant::now();
        // The live pass holds it through a long recording.
        let live = keeper.get("v3", loader("v3", &loads)).unwrap();
        for minutes in [0, 5, 60] {
            assert!(!keeper.sweep(t0 + Duration::from_secs(60 * minutes)));
        }
        // Processing starts while the live pass still runs.
        let processing = keeper.get("v3", loader("v3", &loads)).unwrap();
        assert_eq!((loads.load(Ordering::SeqCst), processing.handles()), (1, 3));
        drop(live);
        assert!(!keeper.sweep(t0 + Duration::from_secs(3600 + 2 * 120)));
        drop(processing);

        // The idle time counts from when nothing held it any more, not from the load.
        let done = t0 + Duration::from_secs(4000);
        assert!(!keeper.sweep(done));
        assert!(!keeper.sweep(done + IDLE / 2));
        // A use between two sweeps starts the idle time again.
        drop(keeper.get("v3", loader("v3", &loads)).unwrap());
        assert!(!keeper.sweep(done + IDLE));
        assert!(keeper.sweep(done + IDLE * 2));
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn callers_who_ask_at_once_get_one_load() {
        let keeper = Keeper::new(IDLE);
        let loads = AtomicUsize::new(0);
        let asking = AtomicUsize::new(0);
        const CALLERS: usize = 8;
        let models: Vec<Fake> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..CALLERS)
                .map(|_| {
                    s.spawn(|| {
                        asking.fetch_add(1, Ordering::SeqCst);
                        keeper
                            .get("v3", || {
                                // The load lasts until every caller has asked.
                                while asking.load(Ordering::SeqCst) < CALLERS {
                                    std::thread::yield_now();
                                }
                                loader("v3", &loads)()
                            })
                            .unwrap()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!((loads.load(Ordering::SeqCst), models[0].handles()), (1, CALLERS + 1));
    }

    #[test]
    fn a_failed_load_keeps_nothing_and_the_next_caller_tries_again() {
        let keeper: Keeper<Fake> = Keeper::new(IDLE);
        let loads = AtomicUsize::new(0);
        let failed = keeper.get("v3", || anyhow::bail!("the model file is missing"));
        assert_eq!(failed.err().map(|e| e.to_string()).as_deref(), Some("the model file is missing"));
        assert_eq!(keeper.status("v3"), Status::Unloaded);
        // One that panics too, so nobody waits for it forever.
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| keeper.get("v3", || panic!("load panicked"))));
        assert!(panicked.is_err());
        assert_eq!(keeper.status("v3"), Status::Unloaded);
        keeper.get("v3", loader("v3", &loads)).unwrap();
        assert_eq!((keeper.status("v3"), loads.load(Ordering::SeqCst)), (Status::Loaded, 1));
    }

    #[test]
    fn choosing_another_model_loads_it_and_a_user_of_the_old_one_keeps_it() {
        let keeper = Keeper::new(IDLE);
        let loads = AtomicUsize::new(0);
        let old = keeper.get("v2", loader("v2", &loads)).unwrap();
        let new = keeper.get("v3", loader("v3", &loads)).unwrap();
        assert_eq!((old.id(), new.id(), loads.load(Ordering::SeqCst)), ("v2", "v3", 2));
        assert_eq!((keeper.status("v2"), keeper.status("v3")), (Status::Unloaded, Status::Loaded));
        // The keeper let go of the old copy, so only its user holds it.
        assert_eq!(old.handles(), 1);
    }
}
