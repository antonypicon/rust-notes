//! Escaneo del vault fuera del hilo de la UI.

use std::path::PathBuf;
use std::time::Instant;

use super::{Generation, ServiceEvent};
use std::sync::Arc;

use crate::core::FileTree;
use crate::core::links::LinkResolver;

pub(super) fn scan(generation: Generation, root: PathBuf) -> ServiceEvent {
    let started = Instant::now();
    let result = FileTree::scan(&root);
    // El índice de nombres se construye aquí, no en el hilo de la UI.
    let resolver = Arc::new(
        result
            .as_ref()
            .map(LinkResolver::from_tree)
            .unwrap_or_default(),
    );
    let elapsed = started.elapsed();
    match &result {
        Ok(tree) => tracing::debug!(
            root = %root.display(),
            notes = tree.stats.notes,
            ?elapsed,
            "vault escaneado"
        ),
        Err(err) => tracing::error!(root = %root.display(), %err, "fallo al escanear"),
    }
    ServiceEvent::VaultScanned {
        generation,
        root,
        result,
        resolver,
        elapsed,
    }
}
