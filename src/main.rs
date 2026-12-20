//! Punto de entrada: configura el registro de eventos y lanza la ventana.
//!
//! Uso: `rust-notes [RUTA_DEL_VAULT]`

use std::path::PathBuf;

use anyhow::anyhow;
use eframe::egui;
use rust_notes::RustNotesApp;
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("warn,rust_notes=info")),
        )
        .init();

    let initial_vault = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rust Notes")
            .with_app_id("rust-notes")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([480.0, 320.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Rust Notes",
        options,
        Box::new(move |cc| Ok(Box::new(RustNotesApp::new(cc, initial_vault)))),
    )
    .map_err(|e| anyhow!("no se pudo iniciar la interfaz gráfica: {e}"))
}
