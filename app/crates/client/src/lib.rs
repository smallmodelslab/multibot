//! What the app says to the Multibots runtime, a program of its own that keeps
//! the user's bot and runs its threads. The runtime's side, which Multiwork's
//! apps and the phone speak too, is `packages/multibots-runtime`.

mod catalog;
pub mod connect;
pub mod install;
pub mod protocol;
pub mod single;
pub mod update;

use std::sync::OnceLock;

/// Where the connection and the installer work, off the window's thread. What
/// they answer is awaited anywhere.
pub fn io() -> &'static tokio::runtime::Runtime {
    static IO: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    IO.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("runtime")
            .enable_all()
            .build()
            .expect("the system can start threads")
    })
}
