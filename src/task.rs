use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use flecs_ecs::macros::Component;
use parking_lot::Mutex;

#[derive(Clone, Copy)]
pub struct TaskContext<'a> {
    cancelled: &'a AtomicBool,
    progress: &'a AtomicU32,
}

impl TaskContext<'_> {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn report(&self, fraction: f32) {
        self.progress.store(fraction.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

#[derive(Component)]
pub struct Task<T: Send + 'static> {
    shared: Arc<Shared<T>>,
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn<F>(work: F) -> Task<T>
    where
        F: FnOnce(&TaskContext<'_>) -> Option<T> + Send + 'static,
    {
        let shared = Arc::new(Shared {
            cancelled: AtomicBool::new(false),
            progress:  AtomicU32::new(0),
            result:    Mutex::new(None),
        });

        let worker = shared.clone();
        rayon::spawn(move || {
            let context = worker.context();
            if context.is_cancelled() {
                return;
            }
            if let Some(value) = work(&context)
                && !context.is_cancelled()
            {
                context.report(1.0);
                *worker.result.lock() = Some(value);
            }
        });

        Task { shared }
    }

    pub fn take(&self) -> Option<T> {
        self.shared.result.lock().take()
    }

    pub fn progress(&self) -> f32 {
        f32::from_bits(self.shared.progress.load(Ordering::Relaxed))
    }
}

impl<T: Send + 'static> Drop for Task<T> {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }
}

struct Shared<T> {
    cancelled: AtomicBool,
    progress: AtomicU32,
    result: Mutex<Option<T>>,
}

impl<T> Shared<T> {
    fn context(&self) -> TaskContext<'_> {
        TaskContext { cancelled: &self.cancelled, progress: &self.progress }
    }
}
