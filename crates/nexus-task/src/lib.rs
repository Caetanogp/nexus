//! Starting tokio tasks. Every task the app starts goes through [`spawn`], [`spawn_blocking`] or the [`SpawnBoxed`] methods,
//! which box the task first. clippy.toml refuses tokio's own spawn functions elsewhere.
//!
//! tokio compiles its task machinery (the harness that polls, cancels and completes a task) again for each type of
//! future it spawns, about 3,000 lines of LLVM IR per type. The app spawns hundreds of types, and this machinery was a
//! quarter of the code in nexus-desktop-sessions. A boxed task has one type per output type, so the machinery compiles
//! a few times instead. The cost at run time is one allocation per spawn, next to the one tokio already makes.

use std::future::Future;
use std::pin::Pin;

use tokio::runtime::{Handle, Runtime};
use tokio::task::JoinHandle;

/// A future boxed for spawning.
pub type Task<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A blocking closure boxed for spawning.
pub type BlockingTask<T> = Box<dyn FnOnce() -> T + Send + 'static>;

/// `tokio::spawn`, boxed. Panics outside a tokio runtime, as `tokio::spawn` does.
pub fn spawn<T: Send + 'static>(future: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
    Handle::current().spawn_boxed(future)
}

/// `tokio::task::spawn_blocking`, boxed. Panics outside a tokio runtime, as tokio's does.
pub fn spawn_blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    Handle::current().spawn_blocking_boxed(work)
}

/// `spawn` and `spawn_blocking` on a given runtime, boxed.
pub trait SpawnBoxed {
    fn spawn_boxed<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> JoinHandle<T>;
    fn spawn_blocking_boxed<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T>;
}

impl SpawnBoxed for Handle {
    fn spawn_boxed<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
        let task: Task<T> = Box::pin(future);
        #[allow(clippy::disallowed_methods)]
        self.spawn(task)
    }

    fn spawn_blocking_boxed<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
        let work: BlockingTask<T> = Box::new(work);
        #[allow(clippy::disallowed_methods)]
        self.spawn_blocking(work)
    }
}

impl SpawnBoxed for Runtime {
    fn spawn_boxed<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
        self.handle().spawn_boxed(future)
    }

    fn spawn_blocking_boxed<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
        self.handle().spawn_blocking_boxed(work)
    }
}
