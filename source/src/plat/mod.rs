//! Windowing back-ends. Each one provides `Plat` (its state inside `App`), `Surf` (one
//! full-screen drawing surface), `Tx` (wakes the event loop from worker threads), `run()`
//! and the `App::plat_*` hooks used by the platform-neutral UI code.
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
pub use wayland::*;

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;
