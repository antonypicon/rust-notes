//! Integración sin ventana: abrir un vault de ejemplo, escanearlo en segundo
//! plano y navegar el modelo resultante, tal como lo hace la aplicación.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use rust_notes::core::{EntryKind, Vault, VaultPath};
use rust_notes::services::{BackgroundTasks, ServiceEvent};
use rust_notes::state::VaultState;

fn sample_vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let r = dir.path();
    for d in ["Proyectos", "Personal", "Recursos", ".rust-notes/indexes"] {
        std::fs::create_dir_all(r.join(d)).unwrap();
    }
    for (f, body) in [
        ("Inicio.md", "# Inicio\n[[Ideas]]"),
        ("Proyectos/Proyecto A.md", "# A"),
        ("Proyectos/Proyecto B.md", "# B"),
        ("Personal/Ideas.md", "#ideas"),
        ("Recursos/imagen.png", "png"),
        (".rust-notes/config.toml", ""),
    ] {
        std::fs::write(r.join(f), body).unwrap();
    }
    dir
}

#[test]
fn open_scan_and_select() {
    let dir = sample_vault();
    let vault = Vault::open(dir.path()).unwrap();

    let (wake_tx, wake_rx) = mpsc::channel();
    let mut tasks = BackgroundTasks::new(Arc::new(move || {
        let _ = wake_tx.send(());
    }));
    tasks.scan_vault(vault.root().to_path_buf());
    wake_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("el escaneo debe notificar");

    let mut state = VaultState::new(vault, []);
    for event in tasks.poll() {
        let ServiceEvent::VaultScanned { result, .. } = event else {
            panic!("evento inesperado: {event:?}");
        };
        state.tree = Some(result.unwrap());
    }
    let tree = state.tree.as_ref().unwrap();
    assert_eq!(tree.stats.notes, 4);
    assert_eq!(tree.stats.attachments, 1);
    assert_eq!(tree.stats.folders, 3);

    let ideas = VaultPath::parse("Personal/Ideas.md").unwrap();
    state.select(ideas.clone());
    let node = state.selected_node().unwrap();
    assert_eq!(node.kind, EntryKind::Note);
    assert_eq!(node.display_name(), "Ideas");
    assert!(
        state
            .expanded
            .contains(&VaultPath::parse("Personal").unwrap())
    );

    // La ruta resuelta queda siempre dentro del vault.
    let full = state.vault.resolve(&ideas);
    assert!(full.starts_with(state.vault.root()));
    assert!(full.is_file());
}
