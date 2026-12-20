//! Rust Notes — gestión del conocimiento basada en archivos Markdown.
//!
//! Capas (las dependencias solo apuntan hacia abajo):
//!
//! ```text
//! ui ──► app ──► actions / state / keymap / session
//!                    │
//!                    ▼
//!                services ──► core
//! ```
//!
//! `core` y `services` no dependen de egui y se prueban sin ventana.
//! Ver `docs/ARCHITECTURE.md`.

pub mod app;
pub mod commands;
pub mod core;
pub mod editor;
pub mod graph;
pub mod keymap;
pub mod markdown;
pub mod search;
pub mod services;
pub mod session;
pub mod state;
pub mod storage;
pub mod ui;
pub mod workspace;

pub use app::RustNotesApp;
