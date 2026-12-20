//! Indexador del vault: mantiene al día el índice SQLite y el de búsqueda
//! y publica instantáneas del grafo de conocimiento.
//!
//! Un hilo por vault abierto posee la base de datos ([`Index`]), el escritor
//! del índice de búsqueda ([`SearchIndex`]) y una copia en memoria de los
//! resúmenes. Recibe peticiones por un canal:
//!
//! * [`IndexRequest::Sync`]: lista completa de archivos tras cada escaneo.
//!   Solo se leen las notas cuyo tamaño o fecha difieren de lo guardado; si
//!   el contenido (hash) no cambió, solo se actualiza la huella.
//! * [`IndexRequest::Refresh`]: notas concretas que cambiaron (guardado
//!   propio, modificación externa) sin cambiar la estructura del vault.
//! * [`IndexRequest::Rebuild`]: vuelve a leer y analizar todas las notas.
//!
//! Las peticiones acumuladas se procesan juntas y se publica un
//! [`KnowledgeGraph`] nuevo. Los cambios se escriben primero en el índice de
//! búsqueda y después en SQLite: si la aplicación se cierra entre medias, al
//! reabrir SQLite aún no conoce esas notas, se vuelven a leer y la búsqueda
//! las sustituye (actualizar es idempotente). Si el índice de búsqueda es
//! nuevo o se reconstruyó, se leen todas las notas aunque SQLite las conozca.
//!
//! Las consultas las atiende otro hilo ([`super::search`]) con un lector del
//! índice, para que una indexación larga no las retrase. Si se suelta el
//! [`Indexer`] (se cierra el vault), ambos hilos terminan.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use super::search::{self as search_thread, SearchMsg};
use super::{Notifier, ServiceEvent};
use crate::core::analysis::analyze;
use crate::core::date;
use crate::core::graph::{KnowledgeGraph, NoteSummary};
use crate::core::links::LinkResolver;
use crate::core::tags::tag_key;
use crate::core::vault::{META_DIR, is_note_name};
use crate::core::{FileTree, NoteStore, StoreError, VaultPath};
use crate::search::{SEARCH_DIR, SearchChange, SearchDoc, SearchIndex};
use crate::storage::{INDEX_FILE, Index, IndexChange, Stamp};

/// Archivo del vault según el último escaneo.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: VaultPath,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl FileEntry {
    pub fn from_tree(tree: &FileTree) -> Vec<Self> {
        tree.files()
            .map(|n| Self {
                path: n.path.clone(),
                size: n.size,
                modified: n.modified,
            })
            .collect()
    }
}

#[derive(Debug)]
pub enum IndexRequest {
    Sync(Vec<FileEntry>),
    Refresh(Vec<VaultPath>),
    /// Reconstruye ambos índices desde las notas (comando del usuario).
    Rebuild,
}

/// Resumen de una actualización del índice.
#[derive(Debug, Clone, Default)]
pub struct IndexReport {
    pub notes: usize,
    /// Notas leídas y analizadas en esta actualización.
    pub analyzed: usize,
    pub elapsed: Duration,
    /// El índice está en disco (si no, vive en memoria y no persiste).
    pub persistent: bool,
    /// Notas en el índice de búsqueda (`None`: búsqueda no disponible).
    pub searchable: Option<u64>,
    /// Problema no fatal (índice reconstruido, en memoria, error al escribir).
    pub warning: Option<String>,
}

/// Mantiene vivo el hilo del indexador.
#[derive(Debug)]
pub struct Indexer {
    tx: Sender<IndexRequest>,
    search: Sender<SearchMsg>,
}

impl Indexer {
    pub fn send(&self, request: IndexRequest) {
        if self.tx.send(request).is_err() {
            tracing::warn!("el indexador ya no está activo");
        }
    }

    /// Busca `text`; el resultado llega como [`ServiceEvent::SearchFinished`]
    /// con el mismo `id`. Solo se responde a la última consulta pendiente, y
    /// se vuelve a responder cuando cambia el índice.
    pub fn search(&self, id: u64, text: String) {
        if self.search.send(SearchMsg::Query { id, text }).is_err() {
            tracing::warn!("el buscador ya no está activo");
        }
    }
}

pub(super) fn start(
    store: NoteStore,
    events: Sender<ServiceEvent>,
    notifier: Notifier,
) -> std::io::Result<Indexer> {
    let (tx, rx) = mpsc::channel();
    let root = store.root().to_path_buf();
    let search = search_thread::start(root, events.clone(), notifier.clone())?;
    let searcher = search.clone();
    std::thread::Builder::new()
        .name("indexer".into())
        .spawn(move || run(store, rx, searcher, events, notifier))?;
    Ok(Indexer { tx, search })
}

fn run(
    store: NoteStore,
    rx: Receiver<IndexRequest>,
    searcher: Sender<SearchMsg>,
    events: Sender<ServiceEvent>,
    notifier: Notifier,
) {
    let root = store.root().to_path_buf();
    let db_path = root.join(META_DIR).join(INDEX_FILE);
    let (index, mut warning) = match Index::open_or_memory(&db_path) {
        Ok((index, err)) => (index, err.map(|e| format!("índice solo en memoria: {e}"))),
        Err(err) => {
            let _ = events.send(ServiceEvent::IndexFailed {
                root,
                error: err.to_string(),
            });
            notifier();
            return;
        }
    };
    let search = match SearchIndex::open_or_memory(&root.join(META_DIR).join(SEARCH_DIR)) {
        Ok(opened) => {
            warning = warning.or(opened.warning);
            let _ = searcher.send(SearchMsg::Reader(opened.index.reader()));
            Some((opened.index, opened.rebuild))
        }
        Err(err) => {
            warning = warning.or(Some(format!("búsqueda no disponible: {err}")));
            None
        }
    };
    let mut state = State::new(store, index, warning);
    if let Some((search, rebuild)) = search {
        state.attach_search(search, rebuild);
    }
    while let Ok(first) = rx.recv() {
        let started = Instant::now();
        let mut sync = None;
        let mut refresh = HashSet::new();
        let mut rebuild = false;
        for request in std::iter::once(first).chain(rx.try_iter()) {
            match request {
                // Solo cuenta el último escaneo.
                IndexRequest::Sync(files) => sync = Some(files),
                IndexRequest::Refresh(paths) => refresh.extend(paths),
                IndexRequest::Rebuild => rebuild = true,
            }
        }
        if rebuild {
            state.rebuild();
        }
        let analyzed = state.update(sync, refresh);
        // Las consultas abiertas se repiten con el índice nuevo.
        let _ = searcher.send(SearchMsg::Changed);
        let Some(graph) = state.graph() else {
            continue;
        };
        let report = IndexReport {
            notes: graph.note_count(),
            analyzed,
            elapsed: started.elapsed(),
            persistent: state.index.is_persistent(),
            searchable: state.search.as_ref().map(SearchIndex::len),
            warning: state.warning.take(),
        };
        tracing::debug!(?report, "índice actualizado");
        if events
            .send(ServiceEvent::IndexUpdated {
                root: root.clone(),
                graph: Arc::new(graph),
                report,
            })
            .is_err()
        {
            return;
        }
        notifier();
    }
}

/// Estado del hilo del indexador; separado de `run` para probarlo sin hilos.
struct State {
    store: NoteStore,
    index: Index,
    stamps: HashMap<VaultPath, Stamp>,
    notes: HashMap<VaultPath, NoteSummary>,
    /// Todos los archivos del último escaneo (`None` hasta el primero).
    files: Option<Vec<VaultPath>>,
    search: Option<SearchIndex>,
    /// Leer todas las notas en la próxima pasada: el índice de búsqueda está
    /// vacío o se pidió reconstruir.
    full_pass: bool,
    /// Además, volver a analizar aunque el contenido no haya cambiado.
    reanalyze: bool,
    warning: Option<String>,
}

impl State {
    fn new(store: NoteStore, index: Index, warning: Option<String>) -> Self {
        let (stamps, notes, warning) = match index.load() {
            Ok(s) => (s.stamps, s.notes, warning),
            Err(err) => (
                HashMap::new(),
                HashMap::new(),
                Some(format!("no se pudo leer el índice: {err}")),
            ),
        };
        Self {
            store,
            index,
            stamps,
            notes,
            files: None,
            search: None,
            full_pass: false,
            reanalyze: false,
            warning,
        }
    }

    fn attach_search(&mut self, search: SearchIndex, rebuild: bool) {
        self.search = Some(search);
        self.full_pass |= rebuild;
    }

    /// Reconstrucción completa en la próxima pasada.
    fn rebuild(&mut self) {
        if let Some(search) = &mut self.search
            && let Err(err) = search.apply(&[SearchChange::Clear])
        {
            self.warning = Some(err.to_string());
        }
        self.full_pass = true;
        self.reanalyze = true;
    }

    /// Aplica un escaneo y/o notas cambiadas. Devuelve cuántas se analizaron.
    fn update(&mut self, sync: Option<Vec<FileEntry>>, mut refresh: HashSet<VaultPath>) -> usize {
        let mut changes = Vec::new();
        let mut found = Vec::new();
        let mut analyzed = 0;
        let mut read = HashSet::new();
        // Una pasada completa necesita la lista de archivos: con el primer
        // escaneo o, si ya lo hubo, con la última lista conocida.
        let full = self.full_pass && (sync.is_some() || self.files.is_some());
        if full && sync.is_none() {
            let notes = self
                .files
                .iter()
                .flatten()
                .filter(|p| is_note_name(p.file_name()));
            refresh.extend(notes.cloned());
        }
        if let Some(files) = sync {
            let present: HashSet<&VaultPath> = files.iter().map(|f| &f.path).collect();
            for gone in self.stamps.keys().filter(|p| !present.contains(p)) {
                changes.push(IndexChange::Remove(gone.clone()));
            }
            for file in files.iter().filter(|f| is_note_name(f.path.file_name())) {
                let known = self.stamps.get(&file.path);
                if !full
                    && known.is_some_and(|s| s.same_metadata(file.size, file.modified))
                    && !refresh.contains(&file.path)
                {
                    continue;
                }
                analyzed += self.read(&file.path, &mut changes, &mut found);
                read.insert(file.path.clone());
            }
            self.files = Some(files.into_iter().map(|f| f.path).collect());
        }
        for path in refresh {
            if is_note_name(path.file_name()) && !read.contains(&path) {
                analyzed += self.read(&path, &mut changes, &mut found);
            }
        }
        if full {
            self.full_pass = false;
            self.reanalyze = false;
        }
        self.write_search(&changes, found);
        if let Err(err) = self.index.apply(&changes) {
            // La memoria sigue siendo correcta; el índice en disco se
            // rehará la próxima vez que se abra el vault.
            tracing::warn!(%err, "no se pudo escribir el índice");
            self.warning = Some(format!("no se pudo escribir el índice: {err}"));
        }
        for change in changes {
            match change {
                IndexChange::Remove(path) => {
                    self.stamps.remove(&path);
                    self.notes.remove(&path);
                }
                IndexChange::Touch { path, stamp } => {
                    self.stamps.insert(path, stamp);
                }
                IndexChange::Upsert {
                    path,
                    stamp,
                    summary,
                } => {
                    self.stamps.insert(path.clone(), stamp);
                    self.notes.insert(path, summary);
                }
            }
        }
        analyzed
    }

    /// Escribe en el índice de búsqueda las notas leídas y las eliminadas.
    fn write_search(&mut self, changes: &[IndexChange], found: Vec<Found>) {
        if self.search.is_none() {
            return;
        }
        let mut batch: Vec<SearchChange> = changes
            .iter()
            .filter_map(|c| match c {
                IndexChange::Remove(path) => Some(SearchChange::Remove(path.clone())),
                _ => None,
            })
            .collect();
        for Found { path, text, change } in found {
            let (stamp, summary) = match &changes[change] {
                IndexChange::Upsert { stamp, summary, .. } => (stamp, Some(summary)),
                IndexChange::Touch { stamp, .. } => (stamp, None),
                IndexChange::Remove(_) => continue,
            };
            let Some(summary) = summary.or_else(|| self.notes.get(&path)) else {
                continue;
            };
            let modified = stamp.mtime_ns.map(|ns| ns.div_euclid(1_000_000_000));
            batch.push(SearchChange::Upsert(SearchDoc {
                title: summary.title.clone().unwrap_or_default(),
                tags: summary.tags.iter().map(|t| tag_key(t)).collect(),
                created: created(summary)
                    .or_else(|| {
                        let meta = std::fs::metadata(path.to_fs(self.store.root())).ok()?;
                        meta.created().ok().map(date::unix_secs)
                    })
                    .or(modified),
                modified,
                body: text,
                path,
            }));
        }
        if let Some(search) = &mut self.search
            && let Err(err) = search.apply(&batch)
        {
            tracing::warn!(%err, "no se pudo escribir el índice de búsqueda");
            self.warning = Some(format!("{err}; se reconstruirá al reabrir el vault"));
        }
    }

    /// Lee una nota y prepara su cambio; su texto se guarda en `found` para
    /// el índice de búsqueda. Devuelve 1 si se analizó.
    fn read(
        &self,
        path: &VaultPath,
        changes: &mut Vec<IndexChange>,
        found: &mut Vec<Found>,
    ) -> usize {
        match self.store.read(path) {
            Ok(note) => {
                let fp = note.fingerprint;
                let stamp = Stamp {
                    size: fp.len,
                    mtime_ns: crate::storage::mtime_ns(fp.modified),
                    hash: fp.hash,
                };
                let unchanged = !self.reanalyze
                    && self.stamps.get(path).is_some_and(|s| s.hash == stamp.hash)
                    && self.notes.contains_key(path);
                let analyzed = if unchanged {
                    changes.push(IndexChange::Touch {
                        path: path.clone(),
                        stamp,
                    });
                    0
                } else {
                    changes.push(IndexChange::Upsert {
                        path: path.clone(),
                        stamp,
                        summary: NoteSummary::from(&analyze(&note.text)),
                    });
                    1
                };
                if self.search.is_some() {
                    found.push(Found {
                        path: path.clone(),
                        text: note.text,
                        change: changes.len() - 1,
                    });
                }
                analyzed
            }
            Err(StoreError::NotFound(_)) => {
                if self.stamps.contains_key(path) {
                    changes.push(IndexChange::Remove(path.clone()));
                }
                0
            }
            Err(err) => {
                // Ilegible (demasiado grande, no UTF-8…): fuera del índice.
                tracing::debug!(%err, %path, "nota no indexada");
                if self.stamps.contains_key(path) {
                    changes.push(IndexChange::Remove(path.clone()));
                }
                0
            }
        }
    }

    fn graph(&self) -> Option<KnowledgeGraph> {
        let files = self.files.as_ref()?;
        Some(KnowledgeGraph::build(
            self.notes.clone(),
            LinkResolver::new(files.iter().cloned()),
        ))
    }
}

/// Nota leída en esta pasada, pendiente de pasar al índice de búsqueda.
struct Found {
    path: VaultPath,
    text: String,
    /// Posición de su cambio (`Upsert` o `Touch`) en la lista de cambios.
    change: usize,
}

/// Fecha de creación declarada en el front matter (`created`, `date`…).
fn created(summary: &NoteSummary) -> Option<i64> {
    summary.properties.iter().find_map(|(key, value)| {
        matches!(
            key.to_lowercase().as_str(),
            "created" | "creado" | "creada" | "date" | "fecha"
        )
        .then(|| value.items().first().and_then(|v| date::parse_instant(v)))
        .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    fn write(root: &std::path::Path, path: &str, text: &str) {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    fn state(root: &std::path::Path) -> State {
        let db = root.join(META_DIR).join(INDEX_FILE);
        State::new(NoteStore::new(root), Index::open(&db).unwrap(), None)
    }

    /// Estado con índice de búsqueda en disco (como en la aplicación).
    fn searchable(root: &std::path::Path) -> State {
        let mut s = state(root);
        let opened = SearchIndex::open(&root.join(META_DIR).join(SEARCH_DIR)).unwrap();
        s.attach_search(opened.index, opened.rebuild);
        s
    }

    fn found(s: &State, query: &str) -> Vec<String> {
        let reader = s.search.as_ref().unwrap().reader();
        let results = reader.search(&crate::search::parse(query, 0), 50).unwrap();
        let mut paths: Vec<_> = results
            .hits
            .into_iter()
            .map(|h| h.path.as_str().to_owned())
            .collect();
        paths.sort();
        paths
    }

    fn scan(root: &std::path::Path) -> Vec<FileEntry> {
        FileEntry::from_tree(&FileTree::scan(root).unwrap())
    }

    #[test]
    fn incremental_indexing_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "Inicio.md", "[[A]] #rust");
        write(root, "A.md", "[[Inicio]]");
        write(root, "img.png", "no es una nota");

        let mut s = state(root);
        assert!(s.graph().is_none(), "sin escaneo no hay grafo");
        assert_eq!(s.update(Some(scan(root)), HashSet::new()), 2);
        let g = s.graph().unwrap();
        assert_eq!(g.backlinks(&p("A.md")).len(), 1);
        assert_eq!(g.tags()[0].key, "rust");
        // Nada cambió: no se analiza nada.
        assert_eq!(s.update(Some(scan(root)), HashSet::new()), 0);
        drop(s);

        // Al reabrir, el índice en disco evita volver a analizar.
        let mut s = state(root);
        assert_eq!(s.update(Some(scan(root)), HashSet::new()), 0);
        assert_eq!(s.graph().unwrap().backlinks(&p("A.md")).len(), 1);

        // Cambios externos: se analiza solo lo modificado.
        write(root, "A.md", "[[Inicio]] [[Nueva]] #ideas");
        write(root, "Nueva.md", "");
        std::fs::remove_file(root.join("Inicio.md")).unwrap();
        assert_eq!(s.update(Some(scan(root)), HashSet::new()), 2);
        let g = s.graph().unwrap();
        assert_eq!(g.note_count(), 2);
        assert_eq!(g.broken_links().len(), 1, "Inicio ya no existe");
        assert_eq!(g.backlinks(&p("Nueva.md")).len(), 1);
        assert_eq!(g.tags().len(), 1);
    }

    #[test]
    fn refresh_reads_saved_notes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "a.md", "");
        let mut s = state(root);
        s.update(Some(scan(root)), HashSet::new());
        write(root, "a.md", "#nueva");
        assert_eq!(s.update(None, HashSet::from([p("a.md")])), 1);
        assert_eq!(s.graph().unwrap().tags()[0].key, "nueva");
        // Mismo contenido: no se vuelve a analizar.
        assert_eq!(s.update(None, HashSet::from([p("a.md")])), 0);
        std::fs::remove_file(root.join("a.md")).unwrap();
        s.update(None, HashSet::from([p("a.md")]));
        assert!(s.graph().unwrap().note(&p("a.md")).is_none());
    }

    #[test]
    fn thread_publishes_graphs() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.md", "[[b]]");
        write(dir.path(), "b.md", "");
        let (tx, rx) = mpsc::channel();
        let indexer = start(NoteStore::new(dir.path()), tx, Arc::new(|| {})).unwrap();
        indexer.send(IndexRequest::Sync(scan(dir.path())));
        let event = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let ServiceEvent::IndexUpdated { graph, report, .. } = event else {
            panic!("{event:?}")
        };
        assert_eq!(report.notes, 2);
        assert!(report.persistent);
        assert_eq!(graph.backlinks(&p("b.md")).len(), 1);
        assert!(dir.path().join(".rust-notes/index.sqlite").exists());
    }

    #[test]
    fn search_index_follows_changes_and_rebuilds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "a.md",
            "---\ncreated: 2020-05-01\ntags: [viaje]\n---\nCanción de verano",
        );
        write(root, "b.md", "# Otra\ninvierno");
        let mut s = searchable(root);
        s.update(Some(scan(root)), HashSet::new());
        assert_eq!(found(&s, "cancion"), ["a.md"]);
        assert_eq!(found(&s, "tag:viaje"), ["a.md"]);
        assert_eq!(
            found(&s, "created:2020"),
            ["a.md"],
            "fecha del front matter"
        );
        assert_eq!(found(&s, "title:otra"), ["b.md"]);

        // Guardar una nota la reindexa; borrarla la quita.
        write(root, "b.md", "verano también");
        s.update(None, HashSet::from([p("b.md")]));
        assert_eq!(found(&s, "verano"), ["a.md", "b.md"]);
        std::fs::remove_file(root.join("a.md")).unwrap();
        s.update(Some(scan(root)), HashSet::new());
        assert_eq!(found(&s, "verano"), ["b.md"]);
        drop(s);

        // Sin cambios: al reabrir no se lee nada y la búsqueda sigue ahí.
        let mut s = searchable(root);
        assert_eq!(s.update(Some(scan(root)), HashSet::new()), 0);
        assert_eq!(found(&s, "verano"), ["b.md"]);
        drop(s);

        // Índice de búsqueda borrado (SQLite intacto): se rellena leyendo
        // las notas, sin volver a analizarlas.
        std::fs::remove_dir_all(root.join(META_DIR).join(SEARCH_DIR)).unwrap();
        let mut s = searchable(root);
        assert_eq!(s.update(Some(scan(root)), HashSet::new()), 0);
        assert_eq!(found(&s, "verano"), ["b.md"]);

        // Reconstrucción manual: se vuelve a analizar todo.
        s.rebuild();
        assert_eq!(s.update(None, HashSet::new()), 1);
        assert_eq!(found(&s, "verano"), ["b.md"]);
    }

    #[test]
    fn search_thread_answers_the_latest_query() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.md", "alfa");
        write(dir.path(), "b.md", "beta");
        let (tx, rx) = mpsc::channel();
        let indexer = start(NoteStore::new(dir.path()), tx, Arc::new(|| {})).unwrap();
        indexer.search(1, "alfa".into());
        indexer.send(IndexRequest::Sync(scan(dir.path())));
        // La consulta se responde (o se repite) cuando el índice tiene las notas.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let event = rx.recv_timeout(deadline - Instant::now()).unwrap();
            if let ServiceEvent::SearchFinished { id, result, .. } = event {
                assert_eq!(id, 1);
                let results = result.unwrap();
                if results.total == 1 {
                    assert_eq!(results.hits[0].path, p("a.md"));
                    break;
                }
            }
        }
        indexer.search(2, "beta".into());
        let results = loop {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                ServiceEvent::SearchFinished { id: 2, result, .. } => break result.unwrap(),
                _ => continue,
            }
        };
        assert_eq!(results.hits[0].path, p("b.md"));
        assert!(dir.path().join(".rust-notes/search/meta.json").exists());
    }

    /// Aceptación F5 (en release):
    /// `cargo test --release --lib indexing_thousands -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn indexing_thousands_of_notes() {
        const NOTES: usize = 10_000;
        const WORDS: &[&str] = &[
            "rust",
            "egui",
            "nota",
            "proyecto",
            "canción",
            "índice",
            "búsqueda",
            "grafo",
            "enlace",
            "árbol",
            "memoria",
            "hilo",
            "disco",
            "texto",
            "consulta",
            "tarea",
            "reunión",
            "idea",
            "lectura",
            "viaje",
            "código",
            "prueba",
            "diseño",
            "error",
        ];
        let dir = tempfile::tempdir().unwrap();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for i in 0..NOTES {
            // ~300 palabras por nota, con un término raro de vez en cuando.
            let body: String = (0..300)
                .map(|k| {
                    let r = next();
                    if k % 97 == 0 && r % 50 == 0 {
                        format!("raro{} ", r % 1000)
                    } else {
                        format!("{} ", WORDS[(r % WORDS.len() as u64) as usize])
                    }
                })
                .collect();
            let text = format!(
                "---\ntags: [t{}, área/{}]\nstatus: s{}\ncreated: 20{:02}-0{}-1{}\n---\n# Nota {i}\n\n{}\n\n## Detalles\n{body}\n",
                i % 50,
                i % 7,
                i % 5,
                15 + i % 10,
                1 + i % 9,
                i % 10,
                (1..=10)
                    .map(|k| format!("[[Nota {}]] ", (i * 31 + k * 97) % (NOTES + 100)))
                    .collect::<String>(),
            );
            write(dir.path(), &format!("C{}/Nota {i}.md", i % 40), &text);
        }
        let files = scan(dir.path());

        let t = Instant::now();
        let mut s = searchable(dir.path());
        let analyzed = s.update(Some(files.clone()), HashSet::new());
        let cold = t.elapsed();
        let t = Instant::now();
        let graph = s.graph().unwrap();
        let build = t.elapsed();
        drop(s);

        let t = Instant::now();
        let mut s = searchable(dir.path());
        let reanalyzed = s.update(Some(files), HashSet::new());
        let warm = t.elapsed();

        let t = Instant::now();
        let similar = graph.similar(&p("C0/Nota 0.md"), &["t0".into()], &[], 10);
        let similar_time = t.elapsed();
        println!(
            "{NOTES} notas, {} enlaces: indexado en frío {cold:?} ({analyzed} analizadas, \
             SQLite + búsqueda), grafo {build:?}, reapertura {warm:?} ({reanalyzed} \
             analizadas), similares {similar_time:?}",
            graph.link_count(),
        );
        assert_eq!(analyzed, NOTES);
        assert_eq!(reanalyzed, 0);
        assert!(!similar.is_empty());

        let reader = s.search.as_ref().unwrap().reader();
        assert_eq!(s.search.as_ref().unwrap().len(), NOTES as u64);
        let now = date::now_secs();
        let mut worst = Duration::ZERO;
        for query in [
            "rust",
            "cancion grafo",
            "bú",
            "\"rust egui\"",
            "raro7",
            "proyecto -rust",
            "tag:área/3 consulta",
            "created:2019 idea",
            "modified:7d",
            "title:nota path:c1",
        ] {
            let parsed = crate::search::parse(query, now);
            // La primera ejecución incluye cargar el índice en caché.
            reader
                .search(&parsed, crate::services::SEARCH_LIMIT)
                .unwrap();
            let t = Instant::now();
            let results = reader
                .search(&parsed, crate::services::SEARCH_LIMIT)
                .unwrap();
            let elapsed = t.elapsed();
            worst = worst.max(elapsed);
            println!(
                "  {query:<24} {:>6} resultados, {} con fragmento, {elapsed:?}",
                results.total,
                results.hits.len(),
            );
        }
        println!("peor consulta: {worst:?}");
        assert!(
            worst < Duration::from_millis(50),
            "criterio de aceptación de la F5"
        );
    }
}
