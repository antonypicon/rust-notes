//! Operaciones de archivo que se ejecutan en segundo plano.

use std::path::PathBuf;

use super::relocate::OpenEdits;
use crate::core::{NoteStore, StoreError, VaultPath};
use crate::workspace::DocId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOp {
    CreateNote {
        parent: VaultPath,
        name: Option<String>,
    },
    /// Nota en una ruta concreta, creando las carpetas que falten.
    CreateNoteAt(VaultPath),
    CreateFolder {
        parent: VaultPath,
        name: String,
    },
    Rename {
        path: VaultPath,
        new_name: String,
    },
    Move {
        path: VaultPath,
        to_folder: VaultPath,
    },
    Delete {
        path: VaultPath,
    },
    /// Copia archivos externos a `folder` y, si `into` sigue abierto,
    /// inserta en él los enlaces.
    Import {
        sources: Vec<PathBuf>,
        folder: VaultPath,
        into: Option<DocId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOpOutcome {
    Created(VaultPath),
    /// Renombrado o movido.
    Renamed {
        from: VaultPath,
        to: VaultPath,
        /// Notas cuyos enlaces se actualizaron en disco.
        updated: Vec<VaultPath>,
        /// Ediciones pendientes para las notas abiertas.
        open_edits: Vec<OpenEdits>,
    },
    Deleted(VaultPath),
    /// Rutas importadas y los errores de las que fallaron.
    Imported {
        paths: Vec<VaultPath>,
        failed: Vec<String>,
    },
}

impl FileOp {
    pub(super) fn run(&self, store: &NoteStore) -> Result<FileOpOutcome, StoreError> {
        Ok(match self {
            Self::CreateNote { parent, name } => {
                FileOpOutcome::Created(store.create_note(parent, name.as_deref())?)
            }
            Self::CreateNoteAt(path) => FileOpOutcome::Created(store.create_note_at(path)?),
            Self::CreateFolder { parent, name } => {
                FileOpOutcome::Created(store.create_folder(parent, name)?)
            }
            Self::Rename { path, new_name } => FileOpOutcome::Renamed {
                from: path.clone(),
                to: store.rename(path, new_name)?,
                updated: Vec::new(),
                open_edits: Vec::new(),
            },
            Self::Move { path, to_folder } => FileOpOutcome::Renamed {
                from: path.clone(),
                to: store.move_to(path, to_folder)?,
                updated: Vec::new(),
                open_edits: Vec::new(),
            },
            Self::Delete { path } => {
                store.delete(path)?;
                FileOpOutcome::Deleted(path.clone())
            }
            Self::Import {
                sources, folder, ..
            } => {
                let mut paths = Vec::new();
                let mut failed = Vec::new();
                for source in sources {
                    match store.import(source, folder) {
                        Ok(path) => paths.push(path),
                        Err(err) => failed.push(err.to_string()),
                    }
                }
                FileOpOutcome::Imported { paths, failed }
            }
        })
    }
}
