//! TorTray library: settings, torrc rendering, bridges, control client,
//! process supervision and the application core.
//!
//! The binary (`TorTray`) is a thin layer over [`app::AppCore`] and the
//! `tray`, `ui` and `main` modules.

pub mod app;
pub mod bridges;
pub mod control;
pub mod process;
pub mod settings;
pub mod startup;
pub mod torrc;
