//! Observación del vault con `notify` y agrupación (*debounce*) de eventos.
//!
//! Los eventos crudos llegan a un hilo que espera a que haya [`QUIET`] sin
//! novedades (o como mucho [`MAX_WAIT`]) y publica un único
//! [`ServiceEvent::FsChanged`] con los cambios traducidos a [`VaultPath`].
//! Se ignoran rutas ocultas: `.rust-notes/`, `.git/` y los temporales de
//! nuestras propias escrituras atómicas (`.nombre.rn-tmp-…`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::{Notifier, ServiceEvent};
use crate::core::VaultPath;

const QUIET: Duration = Duration::from_millis(250);
const MAX_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsChangeKind {
    Created,
    Modified,
    Removed,
    /// El sistema perdió eventos: hay que re-escanear todo.
    Rescan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsChange {
    pub kind: FsChangeKind,
    pub path: VaultPath,
}

/// Mantiene viva la observación. Al soltarlo se detiene y su hilo termina.
pub struct VaultWatcher {
    _inner: RecommendedWatcher,
}

pub(super) fn start(
    root: PathBuf,
    tx: Sender<ServiceEvent>,
    notifier: Notifier,
) -> Result<VaultWatcher, notify::Error> {
    let (raw_tx, raw_rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut inner = notify::recommended_watcher(raw_tx)?;
    inner.watch(&root, RecursiveMode::Recursive)?;

    let thread_root = root.clone();
    let thread_tx = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("vault-watcher".into())
        .spawn(move || {
            // Termina cuando se suelta el watcher (el emisor desaparece).
            while let Ok(first) = raw_rx.recv() {
                let mut batch = vec![first];
                let started = Instant::now();
                let mut disconnected = false;
                while started.elapsed() < MAX_WAIT {
                    match raw_rx.recv_timeout(QUIET) {
                        Ok(event) => batch.push(event),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                let changes = translate(&thread_root, batch);
                if !changes.is_empty() {
                    let event = ServiceEvent::FsChanged {
                        root: thread_root.clone(),
                        changes,
                    };
                    if thread_tx.send(event).is_err() {
                        return;
                    }
                    notifier();
                }
                if disconnected {
                    return;
                }
            }
        });
    if let Err(err) = spawned {
        let _ = tx.send(ServiceEvent::WatcherFailed {
            root,
            error: err.to_string(),
        });
    }
    Ok(VaultWatcher { _inner: inner })
}

/// Traduce eventos de `notify` a cambios del vault, sin duplicados.
fn translate(root: &Path, batch: Vec<notify::Result<notify::Event>>) -> Vec<FsChange> {
    let mut out: Vec<FsChange> = Vec::new();
    let mut push = |kind, path: &Path| {
        let change = if kind == FsChangeKind::Rescan {
            Some(FsChange {
                kind,
                path: VaultPath::root(),
            })
        } else {
            VaultPath::from_fs(root, path)
                .ok()
                .filter(|p| !p.is_root() && !p.components().any(|c| c.starts_with('.')))
                .map(|path| FsChange { kind, path })
        };
        if let Some(change) = change
            && !out.contains(&change)
        {
            out.push(change);
        }
    };
    for event in batch {
        let event = match event {
            Ok(e) => e,
            Err(err) => {
                tracing::warn!(%err, "error del observador de archivos");
                push(FsChangeKind::Rescan, root);
                continue;
            }
        };
        if event.need_rescan() {
            push(FsChangeKind::Rescan, root);
            continue;
        }
        use FsChangeKind::*;
        match event.kind {
            EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => {}
            EventKind::Create(_) => event.paths.iter().for_each(|p| push(Created, p)),
            EventKind::Remove(_) => event.paths.iter().for_each(|p| push(Removed, p)),
            EventKind::Modify(ModifyKind::Name(mode)) => match (mode, event.paths.as_slice()) {
                (RenameMode::From, paths) => paths.iter().for_each(|p| push(Removed, p)),
                (RenameMode::To, paths) => paths.iter().for_each(|p| push(Created, p)),
                (RenameMode::Both, [from, to, ..]) => {
                    push(Removed, from);
                    push(Created, to);
                }
                // Sin información fiable: tratar como creación (fuerza re-escaneo).
                (_, paths) => paths.iter().for_each(|p| push(Created, p)),
            },
            EventKind::Modify(_) => event.paths.iter().for_each(|p| push(Modified, p)),
            EventKind::Any | EventKind::Other => event.paths.iter().for_each(|p| push(Created, p)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn reports_external_changes_and_ignores_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".rust-notes")).unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = start(root.clone(), tx, Arc::new(|| {})).unwrap();
        // Dar tiempo a que el observador quede activo.
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(root.join(".rust-notes/x"), "oculto").unwrap();
        std::fs::write(root.join("nota.md"), "hola").unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while Instant::now() < deadline
            && !seen.iter().any(|c: &FsChange| c.path.as_str() == "nota.md")
        {
            if let Ok(ServiceEvent::FsChanged { changes, .. }) =
                rx.recv_timeout(Duration::from_millis(200))
            {
                seen.extend(changes);
            }
        }
        assert!(
            seen.iter().any(|c| c.path.as_str() == "nota.md"),
            "cambios vistos: {seen:?}"
        );
        assert!(seen.iter().all(|c| !c.path.as_str().starts_with('.')));
        drop(watcher);
    }

    #[test]
    fn translate_maps_renames() {
        let root = Path::new("/v");
        let event = notify::Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(root.join("a.md"))
            .add_path(root.join("b.md"));
        let changes = translate(root, vec![Ok(event)]);
        assert_eq!(
            changes,
            vec![
                FsChange {
                    kind: FsChangeKind::Removed,
                    path: VaultPath::parse("a.md").unwrap()
                },
                FsChange {
                    kind: FsChangeKind::Created,
                    path: VaultPath::parse("b.md").unwrap()
                },
            ]
        );
    }
}
