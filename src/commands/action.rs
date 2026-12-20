//! Acciones de la aplicación.
//!
//! La UI **nunca muta el estado de la aplicación directamente**: emite
//! [`Action`]s que `app` aplica al final del frame. (Excepción acotada: el
//! widget del editor aplica en el acto los [`crate::editor::EditorCommand`]
//! de teclado y ratón al documento activo, para no añadir un frame de
//! latencia al escribir; la lógica de edición sigue en `editor`.)

use std::path::PathBuf;

use crate::core::VaultPath;
use crate::core::frontmatter::PropValue;
use crate::editor::EditorCommand;
use crate::session::SidebarTab;
use crate::workspace::DocId;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    // ---- Vault
    OpenVaultDialog,
    OpenVault(PathBuf),
    /// Diálogo para escribir la ruta del vault (sin selector nativo).
    OpenVaultPathDialog,
    /// Ruta escrita a mano: se crea la carpeta si no existe.
    CreateOrOpenVault(PathBuf),
    CloseVault,
    RescanVault,
    ForgetRecentVault(PathBuf),

    // ---- Explorador
    ToggleFolder(VaultPath),
    ExpandAll,
    CollapseAll,

    // ---- Archivos. `None` = relativo a la nota activa (o la raíz).
    NewNote {
        parent: Option<VaultPath>,
        name: Option<String>,
    },
    NewFolderDialog(Option<VaultPath>),
    CreateFolder {
        parent: VaultPath,
        name: String,
    },
    RenameDialog(Option<VaultPath>),
    Rename {
        path: VaultPath,
        new_name: String,
    },
    MoveDialog(Option<VaultPath>),
    Move {
        path: VaultPath,
        to_folder: VaultPath,
    },
    DeleteDialog(Option<VaultPath>),
    Delete(VaultPath),

    // ---- Documentos y pestañas
    /// Abre una nota o adjunto en una pestaña (o la enfoca si ya está abierta).
    Open(VaultPath),
    Save,
    SaveAll,
    /// `None` = pestaña activa.
    CloseTab(Option<DocId>),
    /// Cierra descartando cambios (tras confirmación).
    ForceCloseTab(DocId),
    ActivateTab(DocId),
    NextTab,
    PrevTab,
    GoBack,
    GoForward,
    /// Conflicto: descartar la versión local y recargar la de disco.
    ReloadFromDisk(DocId),
    /// Conflicto: conservar la versión local y sobrescribir el disco.
    KeepMine(DocId),

    // ---- Editor (documento activo)
    /// Comando de edición desde un atajo, la paleta o un menú.
    Edit(EditorCommand),
    /// Marca o desmarca una tarea desde la vista previa. `version` es la del
    /// texto que se renderizó: si cambió desde entonces, se ignora.
    ToggleTaskInPreview {
        doc: DocId,
        line: usize,
        version: u64,
    },
    OpenFind {
        replace: bool,
    },
    CloseFind,
    /// Alterna entre edición y vista previa.
    ToggleViewMode,
    ToggleLineNumbers,
    /// Enlace pulsado en la vista previa: URL, ruta relativa a la nota o,
    /// con `wiki`, nombre de nota (`[[Nota#Sección]]`).
    OpenLink {
        from: DocId,
        target: String,
        wiki: bool,
    },
    /// La vista previa necesita una imagen del vault que no está en caché.
    LoadImage(VaultPath),

    // ---- Conocimiento
    /// Abre una nota con el cursor en una línea (backlinks, enlaces rotos).
    OpenAt {
        path: VaultPath,
        line: usize,
    },
    /// Lleva la vista del documento a un encabezado (tabla de contenidos).
    GoToHeading {
        doc: DocId,
        line: usize,
    },
    /// Crea o modifica una propiedad del frontmatter; `old_key` es la que
    /// se edita (puede cambiar de nombre), `None` añade una nueva.
    SetProperty {
        doc: DocId,
        old_key: Option<String>,
        key: String,
        value: PropValue,
    },
    RemoveProperty {
        doc: DocId,
        key: String,
    },
    SetSidebarTab(SidebarTab),
    /// Muestra las notas con una etiqueta (clave) o, con `None`, la lista.
    FilterByTag(Option<String>),
    /// `None` = nota activa.
    ToggleFavorite(Option<VaultPath>),

    // ---- Búsqueda
    /// Muestra la pestaña «Buscar» y pone el foco en su campo.
    ShowSearch,
    /// El texto de la búsqueda global cambió.
    Search(String),
    /// Vuelve a leer todas las notas y reconstruye los índices.
    RebuildIndex,

    // ---- Grafo
    ToggleGraph,
    SetGraphFilter(crate::graph::GraphFilter),
    /// Arrastre de un nodo (`at`) o fin del arrastre (`None`).
    PinGraphNode {
        generation: u64,
        node: usize,
        at: Option<crate::graph::Point>,
    },

    // ---- Interfaz
    OpenCommandPalette,
    CloseOverlay,
    ToggleLeftPanel,
    /// Dividir el área central en dos paneles (o volver a uno).
    ToggleSplit,
    ToggleRightPanel,
    ToggleAutosave,
    /// Historial de copias de seguridad de la nota activa.
    ShowBackups,
    /// Sustituye el texto del documento por la copia `stamp` (sin guardar).
    RestoreBackup {
        doc: DocId,
        stamp: u128,
    },
    OpenSettings,
    /// Elegir archivos e insertarlos como adjuntos en la nota activa.
    InsertAttachments,
    /// Archivos externos soltados sobre la ventana o elegidos en el diálogo.
    ImportFiles(Vec<std::path::PathBuf>),
    /// Preferencias editadas en el diálogo de configuración.
    SetPreferences(crate::session::Preferences),
    /// Diálogo de recuperación: reabrir los borradores (`true`) o descartarlos.
    Recover(bool),
    /// Tras confirmar, continúa la transición pendiente descartando cambios.
    DiscardAndContinue,
    Quit,
}
