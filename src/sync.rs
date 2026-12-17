//! Synchronization primitives and nonblocking cache access.
#[cfg(not(feature = "std"))]
pub(crate) use spin::{Lazy as LazyLock, Mutex};
#[cfg(feature = "std")]
pub(crate) use std::sync::{LazyLock, Mutex, OnceLock};

#[cfg(feature = "std")]
pub(crate) fn try_lock<T>(mutex: &Mutex<T>) -> Option<std::sync::MutexGuard<'_, T>> {
    mutex.try_lock().ok()
}

#[cfg(not(feature = "std"))]
pub(crate) fn try_lock<T>(mutex: &Mutex<T>) -> Option<spin::MutexGuard<'_, T>> {
    mutex.try_lock()
}

#[cfg(not(feature = "std"))]
#[derive(Debug, Default)]
pub(crate) struct OnceLock<T>(spin::Once<T>);

#[cfg(not(feature = "std"))]
impl<T> OnceLock<T> {
    pub(crate) fn new() -> Self {
        Self(spin::Once::new())
    }

    pub(crate) fn get(&self) -> Option<&T> {
        self.0.get()
    }

    pub(crate) fn get_or_init(&self, f: impl FnOnce() -> T) -> &T {
        self.0.call_once(f)
    }
}

#[cfg(not(feature = "std"))]
impl<T: Clone> Clone for OnceLock<T> {
    fn clone(&self) -> Self {
        let result = Self::new();
        if let Some(value) = self.get() {
            result.get_or_init(|| value.clone());
        }
        result
    }
}
