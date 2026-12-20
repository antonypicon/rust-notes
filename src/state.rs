//! Estado en memoria de la aplicación que la UI lee (pero no modifica).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::commands::palette::PaletteItem;
use crate::core::graph::KnowledgeGraph;
use crate::core::links::LinkResolver;
use crate::core::{FileTree, NoteStore, TreeNode, Vault, VaultPath};
use crate::graph::{GraphFilter, GraphModel, Point};
use crate::search::SearchResults;
use crate::services::{Generation, IndexReport};
use crate::workspace::{DocId, rebase};

#[derive(Debug, Clone)]
pub enum ScanStatus {
    Scanning {
        generation: Generation,
        started: Instant,
    },
    Ready {
        elapsed: Duration,
    },
    Failed(String),
}

/// Vault abierto junto con su estado derivado.
pub struct VaultState {
    pub vault: Vault,
    pub store: NoteStore,
    /// Último árbol válido. Se conserva durante un re-escaneo para no parpadear.
    pub tree: Option<FileTree>,
    pub scan: ScanStatus,
    pub expanded: HashSet<VaultPath>,
    pub selected: Option<VaultPath>,
    /// Nombres del último escaneo, para resolver enlaces al instante.
    pub resolver: Arc<LinkResolver>,
    /// Última instantánea del índice: backlinks, etiquetas, enlaces rotos.
    pub graph: Option<Arc<KnowledgeGraph>>,
    pub index: IndexStatus,
    /// Etiqueta (clave) cuyas notas muestra la pestaña «Etiquetas».
    pub tag_filter: Option<String>,
    pub search: SearchState,
    pub graph_view: GraphViewState,
}

/// Vista de grafo del área central.
#[derive(Debug, Default)]
pub struct GraphViewState {
    pub open: bool,
    pub filter: GraphFilter,
    /// Último layout recibido (modelo y posiciones de la misma generación).
    pub generation: u64,
    pub model: Option<Arc<GraphModel>>,
    pub positions: Option<Arc<Vec<Point>>>,
    pub settled: bool,
    /// Datos con los que se pidió el último layout: si cambian, se pide otro.
    pub requested: Option<GraphRequestKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRequestKey {
    /// Identidad de la instantánea del grafo de conocimiento.
    pub graph: usize,
    pub filter: GraphFilter,
    pub active: Option<VaultPath>,
}

/// Búsqueda global (pestaña «Buscar»).
#[derive(Debug, Default)]
pub struct SearchState {
    /// Texto del campo de búsqueda.
    pub text: String,
    /// Identificador de la última consulta enviada.
    pub sent: u64,
    /// Resultados de la última consulta respondida.
    pub results: Option<Arc<SearchResults>>,
    /// Partes de la consulta que no se entendieron.
    pub errors: Vec<String>,
    pub failure: Option<String>,
    /// Hay una consulta sin responder.
    pub pending: bool,
    /// Cambia cada vez que se pide el foco para el campo (Ctrl+Shift+F).
    pub focus: u64,
}

#[derive(Debug, Clone)]
pub enum IndexStatus {
    Starting,
    Ready(IndexReport),
    Failed(String),
}

impl VaultState {
    pub fn new(vault: Vault, expanded: impl IntoIterator<Item = VaultPath>) -> Self {
        Self {
            store: NoteStore::new(vault.root()),
            vault,
            tree: None,
            scan: ScanStatus::Ready {
                elapsed: Duration::ZERO,
            },
            expanded: expanded.into_iter().collect(),
            selected: None,
            resolver: Arc::default(),
            graph: None,
            index: IndexStatus::Starting,
            tag_filter: None,
            search: SearchState::default(),
            graph_view: GraphViewState::default(),
        }
    }

    pub fn is_scanning(&self) -> bool {
        matches!(self.scan, ScanStatus::Scanning { .. })
    }

    pub fn selected_node(&self) -> Option<&TreeNode> {
        let selected = self.selected.as_ref()?;
        self.tree.as_ref()?.find(selected)
    }

    /// Selecciona una entrada y expande sus carpetas contenedoras.
    pub fn select(&mut self, path: VaultPath) {
        self.expanded.extend(path.ancestors());
        self.selected = Some(path);
    }

    /// Actualiza expansión y selección tras renombrar/mover `from` → `to`.
    pub fn rename(&mut self, from: &VaultPath, to: &VaultPath) {
        self.expanded = self
            .expanded
            .drain()
            .map(|p| rebase(&p, from, to).unwrap_or(p))
            .collect();
        if let Some(sel) = &self.selected
            && let Some(new) = rebase(sel, from, to)
        {
            self.selected = Some(new);
        }
    }

    /// Tras un re-escaneo, elimina referencias a entradas que ya no existen.
    pub fn prune_missing(&mut self) {
        let Some(tree) = &self.tree else { return };
        self.expanded
            .retain(|p| tree.find(p).is_some_and(TreeNode::is_folder));
        if self
            .selected
            .as_ref()
            .is_some_and(|p| tree.find(p).is_none())
        {
            self.selected = None;
        }
    }
}

/// Transición que exige no tener cambios sin guardar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
    Quit,
    CloseVault,
    OpenVault(std::path::PathBuf),
}

/// Ventana modal activa. Solo hay una a la vez. Contiene estado de entrada de
/// la UI (texto escrito, elemento resaltado), por eso la UI la recibe `&mut`.
#[derive(Debug)]
pub struct Overlay {
    pub kind: OverlayKind,
    /// Primer frame: la UI debe dar el foco al campo de texto.
    pub fresh: bool,
}

impl Overlay {
    pub fn new(kind: OverlayKind) -> Self {
        Self { kind, fresh: true }
    }
}

#[derive(Debug)]
pub enum OverlayKind {
    Palette(PaletteState),
    NewFolder {
        parent: VaultPath,
        name: String,
    },
    Rename {
        path: VaultPath,
        name: String,
    },
    Move {
        path: VaultPath,
        filter: String,
    },
    ConfirmDelete {
        path: VaultPath,
        is_folder: bool,
        unsaved: usize,
    },
    ConfirmCloseTab {
        doc: DocId,
        title: String,
        reason: String,
    },
    UnsavedChanges {
        transition: Transition,
        problems: Vec<String>,
    },
    Settings(SettingsState),
    /// Copias de seguridad de una nota: (milisegundos, bytes), recientes primero.
    Backups {
        doc: DocId,
        title: String,
        entries: Vec<(u128, u64)>,
        enabled: bool,
    },
    /// Ruta de un vault escrita a mano.
    OpenPath(String),
    /// Borradores de una sesión que terminó de forma inesperada.
    Recovery(Vec<VaultPath>),
}

/// Copia editable de las preferencias y datos de solo lectura del diálogo.
#[derive(Debug)]
pub struct SettingsState {
    pub prefs: crate::session::Preferences,
    /// Temas TOML propios disponibles.
    pub themes: Vec<String>,
    /// Errores al leer `keys.toml` y `themes/`.
    pub errors: Vec<String>,
    pub keys_path: Option<std::path::PathBuf>,
    pub themes_dir: Option<std::path::PathBuf>,
}

#[derive(Debug, Default)]
pub struct PaletteState {
    pub query: String,
    pub selected: usize,
    pub results: Vec<PaletteItem>,
    /// Consulta para la que se calcularon `results`.
    pub computed_for: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Error,
}

/// Mensaje breve para la barra de estado.
#[derive(Debug, Clone)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
    pub at: Instant,
}

impl Notice {
    pub const TTL: Duration = Duration::from_secs(8);

    pub fn info(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Info, text)
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Error, text)
    }

    fn new(kind: NoticeKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            at: Instant::now(),
        }
    }

    pub fn expired(&self) -> bool {
        self.at.elapsed() > Self::TTL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_expands_ancestors_and_prune_cleans() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        std::fs::write(dir.path().join("a/b/n.md"), "").unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let mut state = VaultState::new(vault, [VaultPath::parse("gone").unwrap()]);
        state.tree = Some(FileTree::scan(dir.path()).unwrap());
        state.select(VaultPath::parse("a/b/n.md").unwrap());
        assert!(state.expanded.contains(&VaultPath::parse("a").unwrap()));
        assert!(state.expanded.contains(&VaultPath::parse("a/b").unwrap()));
        assert_eq!(state.selected_node().unwrap().display_name(), "n");

        std::fs::remove_file(dir.path().join("a/b/n.md")).unwrap();
        state.tree = Some(FileTree::scan(dir.path()).unwrap());
        state.prune_missing();
        assert!(state.selected.is_none());
        assert!(!state.expanded.contains(&VaultPath::parse("gone").unwrap()));
        assert!(state.expanded.contains(&VaultPath::parse("a/b").unwrap()));
    }
}
