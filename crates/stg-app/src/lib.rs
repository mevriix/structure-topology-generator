//! Desktop app for the structure topology generator. The binary is in
//! `main.rs`; the modules are public so examples (like the headless
//! snapshot) can reuse the renderer.

pub mod app;
pub mod drawable;
mod panel;
pub mod presets;
mod simple;
pub mod viewport;
pub mod worker;
