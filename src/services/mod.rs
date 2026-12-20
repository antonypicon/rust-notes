//! Servicios en segundo plano. Nada de aquí se ejecuta en el hilo de la UI.
//!
//! Modelo: cada trabajo corre en su propio hilo y publica un [`ServiceEvent`]
//! en un canal. La aplicación drena el canal al inicio de cada frame
//! ([`BackgroundTasks::poll`]) y el [`Notifier`] despierta a la UI cuando hay
//! novedades, así que no se repinta en bucle esperando resultados.
//!
//! Los servicios no conocen egui: reciben un `Notifier` genérico.
//! Dependen de `core` (operaciones) y de `workspace` (solo [`DocId`]).

mod images;
mod indexer;
mod layout;
mod notes;
mod recovery;
mod relocate;
mod scanner;
mod search;
mod watcher;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use crate::core::analysis::{NoteAnalysis, analyze};
use crate::core::graph::KnowledgeGraph;
use crate::core::links::LinkResolver;
use crate::core::{DiskCheck, FileTree, Fingerprint, NoteStore, StoreError, VaultError, VaultPath};
use crate::markdown::{self, Markdown};
use crate::workspace::{DocId, LoadedDoc, SaveRequest};
use ropey::Rope;

pub use images::DecodedImage;
pub use indexer::{FileEntry, IndexReport, IndexRequest, Indexer};
pub use layout::{GraphLayouter, LayoutRequest};
pub use notes::{FileOp, FileOpOutcome};
pub use recovery::RecoveryDir;
pub use relocate::{LinkPlan, OpenEdits, OpenNote};
pub use search::SEARCH_LIMIT;
pub use watcher::{FsChange, FsChangeKind, VaultWatcher};

/// Función que despierta al consumidor de eventos (en la app: `request_repaint`).
pub type Notifier = Arc<dyn Fn() + Send + Sync>;

/// Identificador monotónico de un escaneo; permite descartar resultados obsoletos.
pub type Generation = u64;

#[derive(Debug)]
pub enum ServiceEvent {
    VaultScanned {
        generation: Generation,
        root: PathBuf,
        result: Result<FileTree, VaultError>,
        /// Nombres de los archivos escaneados, para resolver enlaces.
        resolver: Arc<LinkResolver>,
        elapsed: Duration,
    },
    NoteLoaded {
        doc: DocId,
        result: Result<LoadedDoc, StoreError>,
    },
    NoteSaved {
        doc: DocId,
        revision: u64,
        result: Result<Fingerprint, StoreError>,
    },
    NotesChecked {
        results: Vec<(DocId, Result<DiskCheck<LoadedDoc>, StoreError>)>,
    },
    FileOpFinished {
        root: PathBuf,
        op: FileOp,
        result: Result<FileOpOutcome, StoreError>,
    },
    /// Lote de cambios del sistema de archivos (ya agrupados con *debounce*).
    FsChanged {
        root: PathBuf,
        changes: Vec<FsChange>,
    },
    WatcherFailed {
        root: PathBuf,
        error: String,
    },
    PreviewParsed {
        doc: DocId,
        version: u64,
        markdown: Arc<Markdown>,
    },
    ImageDecoded {
        root: PathBuf,
        path: VaultPath,
        result: Result<DecodedImage, String>,
    },
    /// Nueva instantánea del grafo de conocimiento.
    IndexUpdated {
        root: PathBuf,
        graph: Arc<KnowledgeGraph>,
        report: IndexReport,
    },
    /// El indexador no pudo arrancar (ni siquiera en memoria).
    IndexFailed {
        root: PathBuf,
        error: String,
    },
    /// Resultado de la búsqueda global `id` (puede repetirse al cambiar el índice).
    SearchFinished {
        root: PathBuf,
        id: u64,
        text: String,
        /// Partes de la consulta que no se entendieron.
        errors: Vec<String>,
        result: Result<crate::search::SearchResults, String>,
    },
    /// Posiciones del grafo (se repite mientras el layout se mueve).
    GraphLayout {
        generation: u64,
        model: Arc<crate::graph::GraphModel>,
        positions: Arc<Vec<crate::graph::Point>>,
        settled: bool,
    },
    /// Texto de una copia de seguridad pedida para restaurar.
    BackupRead {
        doc: DocId,
        result: Result<String, StoreError>,
    },
    /// Análisis de conocimiento del documento abierto (panel derecho).
    NoteAnalyzed {
        doc: DocId,
        version: u64,
        analysis: Arc<NoteAnalysis>,
    },
}

pub struct BackgroundTasks {
    tx: Sender<ServiceEvent>,
    rx: Receiver<ServiceEvent>,
    notifier: Notifier,
    next_generation: Generation,
}

impl BackgroundTasks {
    pub fn new(notifier: Notifier) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            notifier,
            next_generation: 1,
        }
    }

    /// Eventos pendientes, sin bloquear.
    pub fn poll(&self) -> impl Iterator<Item = ServiceEvent> + '_ {
        self.rx.try_iter()
    }

    /// Ejecuta `job` en un hilo con nombre y publica su resultado.
    fn spawn(&self, name: &str, job: impl FnOnce() -> ServiceEvent + Send + 'static) {
        let tx = self.tx.clone();
        let notifier = self.notifier.clone();
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Si el receptor ya no existe (app cerrada) el resultado se descarta.
                if tx.send(job()).is_ok() {
                    notifier();
                }
            });
        if let Err(err) = spawned {
            tracing::error!(%err, name, "no se pudo crear el hilo de trabajo");
        }
    }

    /// Escaneo completo del vault.
    pub fn scan_vault(&mut self, root: PathBuf) -> Generation {
        let generation = self.next_generation;
        self.next_generation += 1;
        self.spawn("vault-scan", move || scanner::scan(generation, root));
        generation
    }

    pub fn load_note(&self, store: NoteStore, doc: DocId, path: VaultPath) {
        self.spawn("note-load", move || ServiceEvent::NoteLoaded {
            doc,
            // Construir el rope y contar palabras también es O(n): aquí.
            result: store.read(&path).map(LoadedDoc::from),
        });
    }

    /// Con `backup`, antes se copia la versión anterior (ver [`NoteStore::backup`]);
    /// si la copia falla se registra y se guarda igualmente.
    pub fn save_note(
        &self,
        store: NoteStore,
        doc: DocId,
        path: VaultPath,
        request: SaveRequest,
        backup: bool,
    ) {
        self.spawn("note-save", move || {
            if backup && let Err(err) = store.backup(&path) {
                tracing::warn!(%err, "no se pudo hacer la copia de seguridad");
            }
            // La conversión del rope a texto (O(n)) ocurre aquí, fuera del hilo de UI.
            let text = request.text.to_string();
            ServiceEvent::NoteSaved {
                doc,
                revision: request.revision,
                result: store.save(&path, &text, request.format, request.mode),
            }
        });
    }

    pub fn read_backup(&self, store: NoteStore, doc: DocId, path: VaultPath, stamp: u128) {
        self.spawn("backup-read", move || ServiceEvent::BackupRead {
            doc,
            result: store.read_backup(&path, stamp),
        });
    }

    /// Compara varias notas abiertas con su versión en disco.
    pub fn check_notes(&self, store: NoteStore, notes: Vec<(DocId, VaultPath, Fingerprint)>) {
        if notes.is_empty() {
            return;
        }
        self.spawn("note-check", move || ServiceEvent::NotesChecked {
            results: notes
                .into_iter()
                .map(|(doc, path, fp)| {
                    let check = store.check(&path, &fp).map(|c| c.map(LoadedDoc::from));
                    (doc, check)
                })
                .collect(),
        });
    }

    /// Analiza el Markdown de un documento para la vista previa.
    pub fn parse_markdown(&self, doc: DocId, version: u64, text: Rope) {
        self.spawn("markdown", move || ServiceEvent::PreviewParsed {
            doc,
            version,
            markdown: Arc::new(markdown::parse(&text.to_string())),
        });
    }

    /// Analiza enlaces, etiquetas, encabezados y propiedades de un documento.
    pub fn analyze_note(&self, doc: DocId, version: u64, text: Rope) {
        self.spawn("analysis", move || ServiceEvent::NoteAnalyzed {
            doc,
            version,
            analysis: Arc::new(analyze(&text.to_string())),
        });
    }

    /// Arranca el indexador del vault. Se detiene al soltar el [`Indexer`].
    pub fn start_indexer(&self, store: NoteStore) -> std::io::Result<Indexer> {
        indexer::start(store, self.tx.clone(), self.notifier.clone())
    }

    /// Arranca el hilo del layout del grafo. Se detiene al soltarlo.
    pub fn start_graph_layout(&self) -> std::io::Result<GraphLayouter> {
        layout::start(self.tx.clone(), self.notifier.clone())
    }

    /// Decodifica una imagen del vault para mostrarla.
    pub fn decode_image(&self, store: NoteStore, path: VaultPath) {
        self.spawn("image", move || ServiceEvent::ImageDecoded {
            root: store.root().to_path_buf(),
            result: images::decode(&path.to_fs(store.root())),
            path,
        });
    }

    pub fn file_op(&self, store: NoteStore, op: FileOp) {
        self.spawn("file-op", move || {
            let result = op.run(&store);
            ServiceEvent::FileOpFinished {
                root: store.root().to_path_buf(),
                op,
                result,
            }
        });
    }

    /// Renombra o mueve actualizando los enlaces afectados (ver [`relocate`]).
    pub fn relocate(&self, store: NoteStore, op: FileOp, plan: LinkPlan) {
        self.spawn("relocate", move || {
            let result = relocate::run(&store, &op, plan);
            ServiceEvent::FileOpFinished {
                root: store.root().to_path_buf(),
                op,
                result,
            }
        });
    }

    /// Observa cambios en el vault. Se deja de observar al soltar el valor.
    pub fn watch(&self, root: PathBuf) -> Result<VaultWatcher, notify::Error> {
        watcher::start(root, self.tx.clone(), self.notifier.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks() -> (BackgroundTasks, Receiver<()>) {
        let (wake_tx, wake_rx) = mpsc::channel();
        let notifier: Notifier = Arc::new(move || {
            let _ = wake_tx.send(());
        });
        (BackgroundTasks::new(notifier), wake_rx)
    }

    #[test]
    fn scan_reports_through_channel_and_notifies() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.md"), "a").unwrap();
        let (mut tasks, wake) = tasks();
        let g1 = tasks.scan_vault(dir.path().to_path_buf());
        let g2 = tasks.scan_vault(dir.path().to_path_buf());
        assert!(g2 > g1);
        for _ in 0..2 {
            wake.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let events: Vec<_> = tasks.poll().collect();
        assert_eq!(events.len(), 2);
        for event in events {
            let ServiceEvent::VaultScanned { result, .. } = event else {
                panic!("{event:?}")
            };
            assert_eq!(result.unwrap().stats.notes, 1);
        }
    }

    #[test]
    fn file_op_runs_in_background() {
        let dir = tempfile::tempdir().unwrap();
        let (tasks, wake) = tasks();
        tasks.file_op(
            NoteStore::new(dir.path()),
            FileOp::CreateNote {
                parent: VaultPath::root(),
                name: Some("x".into()),
            },
        );
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        let event = tasks.poll().next().unwrap();
        let ServiceEvent::FileOpFinished { result, .. } = event else {
            panic!("{event:?}")
        };
        assert!(matches!(result.unwrap(), FileOpOutcome::Created(p) if p.as_str() == "x.md"));
    }
}
