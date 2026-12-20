//! Criterio de aceptación de la Fase 2 (sin ventana):
//!
//! * Editar externamente una nota abierta **sin** cambios locales la recarga.
//! * Con cambios locales produce un conflicto y **nunca** se sobrescribe en
//!   silencio: ni el autoguardado ni un guardado explícito pisan el disco
//!   hasta que el usuario decide.
//!
//! Se usa la misma cadena que la aplicación: observador real (`notify`) →
//! `FsChanged` → comprobación en segundo plano → reconciliación del documento.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use rust_notes::core::{NoteStore, SaveMode, StoreError, Vault, VaultPath};
use rust_notes::editor::{EditorCommand, Motion};
use rust_notes::services::{BackgroundTasks, ServiceEvent};
use rust_notes::workspace::{DiskOutcome, DiskState, DocKind, Document, Workspace};

/// Escribe al final de la nota como lo haría el usuario.
fn append(doc: &mut Document, text: &str) {
    let now = Instant::now();
    let editor = doc.editor_mut();
    editor.apply(
        EditorCommand::Move {
            motion: Motion::DocEnd,
            extend: false,
        },
        now,
    );
    editor.apply(EditorCommand::Paste(text.to_owned()), now);
}

const TIMEOUT: Duration = Duration::from_secs(10);

struct Harness {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    store: NoteStore,
    tasks: BackgroundTasks,
    wake: Receiver<()>,
    workspace: Workspace,
}

impl Harness {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            std::fs::write(dir.path().join(name), body).unwrap();
        }
        let vault = Vault::open(dir.path()).unwrap();
        let root = vault.root().to_path_buf();
        let (wake_tx, wake) = mpsc::channel();
        let tasks = BackgroundTasks::new(Arc::new(move || {
            let _ = wake_tx.send(());
        }));
        Self {
            store: NoteStore::new(&root),
            root,
            _dir: dir,
            tasks,
            wake,
            workspace: Workspace::default(),
        }
    }

    /// Espera al siguiente evento que cumpla `pred`.
    fn wait_for(&self, pred: impl Fn(&ServiceEvent) -> bool) -> ServiceEvent {
        let deadline = Instant::now() + TIMEOUT;
        while Instant::now() < deadline {
            let _ = self.wake.recv_timeout(Duration::from_millis(100));
            if let Some(event) = self.tasks.poll().find(|e| pred(e)) {
                return event;
            }
        }
        panic!("no llegó el evento esperado");
    }

    fn open(&mut self, name: &str) -> rust_notes::workspace::DocId {
        let path = VaultPath::parse(name).unwrap();
        let opened = self.workspace.open(path.clone(), DocKind::Note);
        self.tasks.load_note(self.store.clone(), opened.id, path);
        let ServiceEvent::NoteLoaded { result, .. } =
            self.wait_for(|e| matches!(e, ServiceEvent::NoteLoaded { .. }))
        else {
            unreachable!()
        };
        self.workspace
            .get_mut(opened.id)
            .unwrap()
            .finish_load(result.map_err(|e| e.to_string()));
        opened.id
    }

    /// Cambio externo → watcher → comprobación → reconciliación.
    fn external_write_and_reconcile(&mut self, name: &str, body: &str) -> DiskOutcome {
        std::fs::write(self.root.join(name), body).unwrap();
        let ServiceEvent::FsChanged { changes, .. } = self.wait_for(|e| {
            matches!(e, ServiceEvent::FsChanged { changes, .. } if changes.iter().any(|c| c.path.as_str() == name))
        }) else {
            unreachable!()
        };
        let notes = self
            .workspace
            .docs()
            .iter()
            .filter(|d| changes.iter().any(|c| c.path == d.path))
            .map(|d| (d.id, d.path.clone(), *d.fingerprint().unwrap()))
            .collect();
        self.tasks.check_notes(self.store.clone(), notes);
        let ServiceEvent::NotesChecked { results } =
            self.wait_for(|e| matches!(e, ServiceEvent::NotesChecked { .. }))
        else {
            unreachable!()
        };
        let mut outcome = DiskOutcome::Nothing;
        for (id, check) in results {
            outcome = self
                .workspace
                .get_mut(id)
                .unwrap()
                .apply_disk_check(check.unwrap());
        }
        outcome
    }
}

#[test]
fn clean_note_is_reloaded_after_external_edit() {
    let mut h = Harness::new(&[("a.md", "original")]);
    let _watcher = h.tasks.watch(h.root.clone()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let id = h.open("a.md");

    let outcome = h.external_write_and_reconcile("a.md", "editado fuera");
    assert_eq!(outcome, DiskOutcome::Reloaded);
    let doc = h.workspace.get(id).unwrap();
    assert_eq!(doc.text(), "editado fuera");
    assert!(!doc.is_dirty());
}

#[test]
fn dirty_note_becomes_conflict_and_disk_is_never_overwritten() {
    let mut h = Harness::new(&[("a.md", "original")]);
    let _watcher = h.tasks.watch(h.root.clone()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let id = h.open("a.md");

    let doc = h.workspace.get_mut(id).unwrap();
    append(doc, " + mis cambios");

    let outcome = h.external_write_and_reconcile("a.md", "versión externa");
    assert_eq!(outcome, DiskOutcome::Conflict);
    let doc = h.workspace.get_mut(id).unwrap();
    assert_eq!(doc.disk, DiskState::Conflict);
    assert_eq!(
        doc.text(),
        "original + mis cambios",
        "los cambios locales se conservan"
    );
    assert!(
        doc.begin_save().is_none(),
        "no se guarda mientras haya conflicto"
    );
    assert!(!doc.needs_autosave(Instant::now() + Duration::from_secs(3600), Duration::ZERO));
    assert_eq!(
        std::fs::read_to_string(h.root.join("a.md")).unwrap(),
        "versión externa"
    );

    // El usuario elige conservar su versión: ahora sí se sobrescribe.
    doc.keep_mine();
    let request = doc.begin_save().unwrap();
    assert_eq!(request.mode, SaveMode::Overwrite);
    let fp = h
        .store
        .save(
            &VaultPath::parse("a.md").unwrap(),
            &request.text.to_string(),
            request.format,
            request.mode,
        )
        .unwrap();
    doc.finish_save(request.revision, Ok(fp));
    assert!(!doc.is_dirty());
    assert_eq!(
        std::fs::read_to_string(h.root.join("a.md")).unwrap(),
        "original + mis cambios"
    );
}

#[test]
fn save_racing_an_unnoticed_external_edit_is_refused() {
    // El cambio externo ocurre antes de que el observador lo notifique:
    // el guardado condicional lo detecta igualmente.
    let mut h = Harness::new(&[("a.md", "original")]);
    let id = h.open("a.md");
    let doc = h.workspace.get_mut(id).unwrap();
    append(doc, " local");
    std::fs::write(h.root.join("a.md"), "externo").unwrap();

    let request = doc.begin_save().unwrap();
    let err = h
        .store
        .save(
            &VaultPath::parse("a.md").unwrap(),
            &request.text.to_string(),
            request.format,
            request.mode,
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)));
    assert_eq!(
        std::fs::read_to_string(h.root.join("a.md")).unwrap(),
        "externo"
    );
}
