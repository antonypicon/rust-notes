//! Renombrar o mover actualizando los enlaces que apuntan a lo movido.
//!
//! Se hace todo o nada, en este orden:
//!
//! 1. Renombrar/mover la entrada.
//! 2. Leer cada nota afectada y calcular su texto nuevo
//!    ([`crate::core::refactor::update_links`]). Si alguna no se puede leer,
//!    se deshace el renombrado y no se ha escrito nada.
//! 3. Escribir cada nota (escritura atómica por archivo y solo si no cambió
//!    desde que se leyó). Si alguna escritura falla, se restauran las ya
//!    escritas y se deshace el renombrado.
//!
//! Un sistema de archivos no ofrece transacciones entre varios archivos: la
//! reversión es la garantía posible (si fallara también, queda en el log).
//! Las notas abiertas en pestañas no se escriben en disco: se devuelven sus
//! ediciones para aplicarlas en el editor (deshacer funciona y el guardado
//! normal las persiste), calculadas aquí para no bloquear la UI.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use ropey::Rope;

use super::notes::{FileOp, FileOpOutcome};
use crate::core::graph::KnowledgeGraph;
use crate::core::refactor::{Relocation, affected_notes, update_links};
use crate::core::text::{apply_edits, to_char_ranges};
use crate::core::{Fingerprint, NoteStore, SaveMode, StoreError, TextFormat, VaultPath};
use crate::workspace::DocId;

/// Datos para actualizar enlaces. Las notas afectadas se calculan en el
/// hilo de trabajo a partir del índice.
#[derive(Debug, Clone)]
pub struct LinkPlan {
    /// Índice del vault antes del cambio.
    pub graph: Arc<KnowledgeGraph>,
    /// Notas abiertas: se calculan sus ediciones, pero no se escriben.
    pub open: Vec<OpenNote>,
}

#[derive(Debug, Clone)]
pub struct OpenNote {
    pub doc: DocId,
    pub path: VaultPath,
    pub version: u64,
    pub text: Rope,
}

/// Ediciones (en caracteres) para una nota abierta en su versión `version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenEdits {
    pub doc: DocId,
    pub version: u64,
    pub edits: Vec<(Range<usize>, String)>,
}

/// Escritura de una nota; se inyecta en las pruebas para simular fallos.
pub(super) type Writer<'a> =
    dyn FnMut(&VaultPath, &str, TextFormat, SaveMode) -> Result<Fingerprint, StoreError> + 'a;

struct Prepared {
    path: VaultPath,
    original: String,
    updated: String,
    format: TextFormat,
    fingerprint: Fingerprint,
}

pub(super) fn run(
    store: &NoteStore,
    op: &FileOp,
    plan: LinkPlan,
) -> Result<FileOpOutcome, StoreError> {
    run_with(store, op, plan, &mut |path, text, format, mode| {
        store.save(path, text, format, mode)
    })
}

pub(super) fn run_with(
    store: &NoteStore,
    op: &FileOp,
    plan: LinkPlan,
    write: &mut Writer<'_>,
) -> Result<FileOpOutcome, StoreError> {
    let outcome = op.run(store)?;
    let FileOpOutcome::Renamed { from, to, .. } = &outcome else {
        return Ok(outcome);
    };
    let (from, to) = (from.clone(), to.clone());
    let relocation = Relocation::new(from.clone(), to.clone());
    let before = plan.graph.resolver();
    let after = relocation.resolver_after(before);
    let candidates = affected_notes(&plan.graph, &relocation);
    let undo_move = |err: StoreError| {
        if let Err(undo) = store.relocate(&to, &from) {
            tracing::error!(%undo, %from, %to, "no se pudo deshacer el renombrado");
        }
        err
    };

    // 2. Preparar sin escribir nada.
    let open: HashSet<&VaultPath> = plan.open.iter().map(|n| &n.path).collect();
    let mut prepared = Vec::new();
    for source in candidates.iter().filter(|p| !open.contains(p)) {
        let path = relocation.apply(source);
        let note = match store.read(&path) {
            Ok(note) => note,
            // Borrada mientras tanto: no hay nada que actualizar.
            Err(StoreError::NotFound(_)) => continue,
            Err(err) => return Err(undo_move(err)),
        };
        let edits = update_links(&note.text, source, &relocation, before, &after);
        if edits.is_empty() {
            continue;
        }
        prepared.push(Prepared {
            path,
            updated: apply_edits(&note.text, &edits),
            original: note.text,
            format: note.format,
            fingerprint: note.fingerprint,
        });
    }

    // 3. Escribir; ante un fallo, restaurar lo escrito.
    for (i, p) in prepared.iter().enumerate() {
        if let Err(err) = write(
            &p.path,
            &p.updated,
            p.format,
            SaveMode::IfUnchanged(p.fingerprint),
        ) {
            for done in &prepared[..i] {
                if let Err(restore) =
                    store.save(&done.path, &done.original, done.format, SaveMode::Overwrite)
                {
                    tracing::error!(%restore, path = %done.path, "no se pudo restaurar la nota");
                }
            }
            return Err(undo_move(err));
        }
    }

    let affected: HashSet<&VaultPath> = candidates.iter().collect();
    let open_edits = plan
        .open
        .iter()
        .filter(|note| affected.contains(&note.path))
        .filter_map(|note| {
            let text = note.text.to_string();
            let edits = update_links(&text, &note.path, &relocation, before, &after);
            (!edits.is_empty()).then(|| OpenEdits {
                doc: note.doc,
                version: note.version,
                edits: to_char_ranges(&text, &edits),
            })
        })
        .collect();

    Ok(FileOpOutcome::Renamed {
        from,
        to,
        updated: prepared.into_iter().map(|p| p.path).collect(),
        open_edits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::FileTree;
    use crate::core::analysis::analyze;
    use crate::core::graph::NoteSummary;
    use crate::core::links::LinkResolver;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    fn vault() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("Inicio.md", "Ver [[Vieja]] y [[Vieja#Parte|aquí]].\n"),
            ("A/Vieja.md", "[i](../Inicio.md)\n"),
            ("A/ref.md", "[x](Vieja.md)\r\n"),
            ("B/otra.md", "[[Inicio]]\n"),
        ] {
            let full = dir.path().join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }
        dir
    }

    /// Índice del vault tal como lo construiría el indexador.
    fn plan(root: &std::path::Path, open: Vec<OpenNote>) -> LinkPlan {
        let tree = FileTree::scan(root).unwrap();
        let store = NoteStore::new(root);
        let notes = tree
            .notes()
            .into_iter()
            .filter_map(|n| {
                let text = store.read(&n.path).ok()?.text;
                Some((n.path.clone(), NoteSummary::from(&analyze(&text))))
            })
            .collect();
        LinkPlan {
            graph: Arc::new(KnowledgeGraph::build(notes, LinkResolver::from_tree(&tree))),
            open,
        }
    }

    fn read(root: &std::path::Path, path: &str) -> String {
        std::fs::read_to_string(root.join(path)).unwrap()
    }

    #[test]
    fn rename_updates_all_references() {
        let dir = vault();
        let store = NoteStore::new(dir.path());
        let op = FileOp::Rename {
            path: p("A/Vieja.md"),
            new_name: "Nueva idea".into(),
        };
        let outcome = run(&store, &op, plan(dir.path(), Vec::new())).unwrap();
        let FileOpOutcome::Renamed { to, updated, .. } = outcome else {
            panic!()
        };
        assert_eq!(to, p("A/Nueva idea.md"));
        assert_eq!(
            updated,
            [p("A/ref.md"), p("Inicio.md")],
            "solo las que cambian"
        );
        assert_eq!(
            read(dir.path(), "Inicio.md"),
            "Ver [[Nueva idea]] y [[Nueva idea#Parte|aquí]].\n"
        );
        assert_eq!(
            read(dir.path(), "A/ref.md"),
            "[x](Nueva%20idea.md)\r\n",
            "conserva CRLF"
        );
        assert_eq!(read(dir.path(), "A/Nueva idea.md"), "[i](../Inicio.md)\n");
    }

    #[test]
    fn move_updates_relative_links_of_the_moved_note() {
        let dir = vault();
        let store = NoteStore::new(dir.path());
        std::fs::create_dir(dir.path().join("B/sub")).unwrap();
        let op = FileOp::Move {
            path: p("A/Vieja.md"),
            to_folder: p("B/sub"),
        };
        run(&store, &op, plan(dir.path(), Vec::new())).unwrap();
        assert_eq!(read(dir.path(), "B/sub/Vieja.md"), "[i](../../Inicio.md)\n");
        assert_eq!(read(dir.path(), "A/ref.md"), "[x](../B/sub/Vieja.md)\r\n");
        assert_eq!(
            read(dir.path(), "Inicio.md"),
            "Ver [[Vieja]] y [[Vieja#Parte|aquí]].\n",
            "sigue siendo único"
        );
    }

    #[test]
    fn open_notes_get_edits_instead_of_writes() {
        let dir = vault();
        let store = NoteStore::new(dir.path());
        let open = vec![OpenNote {
            doc: DocId(7),
            path: p("Inicio.md"),
            version: 3,
            text: Rope::from_str("Año [[Vieja]]"),
        }];
        let op = FileOp::Rename {
            path: p("A/Vieja.md"),
            new_name: "Nueva".into(),
        };
        let FileOpOutcome::Renamed {
            open_edits,
            updated,
            ..
        } = run(&store, &op, plan(dir.path(), open)).unwrap()
        else {
            panic!()
        };
        assert_eq!(updated, [p("A/ref.md")]);
        assert_eq!(
            read(dir.path(), "Inicio.md"),
            "Ver [[Vieja]] y [[Vieja#Parte|aquí]].\n",
            "no se toca en disco"
        );
        assert_eq!(
            open_edits,
            [OpenEdits {
                doc: DocId(7),
                version: 3,
                edits: vec![(6..11, "Nueva".into())]
            }]
        );
    }

    #[test]
    fn a_failed_write_rolls_everything_back() {
        let dir = vault();
        let store = NoteStore::new(dir.path());
        let before: Vec<_> = ["Inicio.md", "A/ref.md", "A/Vieja.md"]
            .iter()
            .map(|f| read(dir.path(), f))
            .collect();
        let op = FileOp::Rename {
            path: p("A/Vieja.md"),
            new_name: "Nueva".into(),
        };
        let mut writes = 0;
        let mut failing = |path: &VaultPath, text: &str, format, mode| {
            writes += 1;
            if writes == 2 {
                return Err(StoreError::Conflict(path.clone()));
            }
            store.save(path, text, format, mode)
        };
        let result = run_with(&store, &op, plan(dir.path(), Vec::new()), &mut failing);
        assert!(matches!(result, Err(StoreError::Conflict(_))));
        let after: Vec<_> = ["Inicio.md", "A/ref.md", "A/Vieja.md"]
            .iter()
            .map(|f| read(dir.path(), f))
            .collect();
        assert_eq!(before, after, "contenido y nombre restaurados");
        assert!(!dir.path().join("A/Nueva.md").exists());
    }

    #[test]
    fn unreadable_candidate_aborts_before_writing() {
        let dir = vault();
        let store = NoteStore::new(dir.path());
        let plan = plan(dir.path(), Vec::new());
        // Una nota afectada que deja de poder leerse (ahora es una carpeta).
        std::fs::remove_file(dir.path().join("A/ref.md")).unwrap();
        std::fs::create_dir(dir.path().join("A/ref.md")).unwrap();
        let op = FileOp::Rename {
            path: p("A/Vieja.md"),
            new_name: "Nueva".into(),
        };
        assert!(run(&store, &op, plan).is_err());
        assert!(dir.path().join("A/Vieja.md").exists());
        assert_eq!(
            read(dir.path(), "Inicio.md"),
            "Ver [[Vieja]] y [[Vieja#Parte|aquí]].\n"
        );
    }
}
