//! Background work for long tasks.
//!
//! Pumpkin admits one host call into a Wasm plugin at a time, so a generation loop inside a
//! command or scheduled callback would hold every other command until it finished. Work started
//! here runs as a spawned guest task instead: the callback returns at once and the loop keeps
//! running on the plugin's event loop. Server handles passed into callbacks are deleted when the
//! callback returns, so spawned work uses the one taken from the load context.

use std::future::Future;
use std::rc::Rc;
use std::sync::Mutex;

use pumpkin_plugin_api_v0_2::Server;

/// Thread-locals are per component task on wasip3, so the handle lives in a static.
struct Shared(Rc<Server>);

// SAFETY: the plugin runs on one Wasm thread; the handle never crosses an OS thread.
unsafe impl Send for Shared {}

static SERVER: Mutex<Option<Shared>> = Mutex::new(None);

fn slot() -> std::sync::MutexGuard<'static, Option<Shared>> {
    SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn set_server(server: Server) {
    *slot() = Some(Shared(Rc::new(server)));
}

pub fn clear_server() {
    slot().take();
}

/// Runs `work` in the background with the long-lived server handle.
pub fn spawn<F, Fut>(work: F)
where
    F: FnOnce(Rc<Server>) -> Fut,
    Fut: Future<Output = ()> + 'static,
{
    let Some(server) = slot().as_ref().map(|shared| shared.0.clone()) else {
        tracing::error!("No server handle for background work");
        return;
    };
    let future = work(server);
    #[cfg(target_family = "wasm")]
    drop(wit_bindgen::spawn_local(future));
    #[cfg(not(target_family = "wasm"))]
    drop(future);
}
