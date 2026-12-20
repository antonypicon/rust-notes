//! Comandos integrados y sus atajos por defecto.
//!
//! `Modifiers::COMMAND` es Ctrl en Windows/Linux y ⌘ en macOS. Ningún atajo
//! por defecto es una tecla sin modificador (salvo teclas de función), porque
//! el mapa de teclas se evalúa antes que el editor y robaría la escritura.

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

use super::{Action, Category, Command, CommandRegistry, RegistryError, Scope};
use crate::editor::{EditorCommand, InlineFormat};
use crate::session::SidebarTab;

fn cmd(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND, key)
}

fn cmd_shift(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, key)
}

/// Ctrl+Alt (⌘⌥ en macOS): Alt+flechas ya mueve por palabras en macOS.
fn cmd_alt(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::ALT, key)
}

fn plain(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::NONE, key)
}

fn shift(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::SHIFT, key)
}

/// (id, etiqueta, categoría, acción, atajos, ámbito).
type Spec = (
    &'static str,
    &'static str,
    Category,
    Action,
    Vec<KeyboardShortcut>,
    Scope,
);
/// Registra los comandos integrados. Un conflicto no impide registrar el
/// resto: se devuelven todos los errores (una prueba exige que no haya).
pub fn register(r: &mut CommandRegistry) -> Vec<RegistryError> {
    use Category::*;
    use Scope::{Editor, Global};
    let edit = Action::Edit;
    let format = |f| Action::Edit(EditorCommand::ToggleFormat(f));

    let commands: Vec<Spec> = vec![
        (
            "vault.open",
            "Abrir vault…",
            Vault,
            Action::OpenVaultDialog,
            vec![cmd(Key::O)],
            Global,
        ),
        (
            "vault.open-path",
            "Abrir o crear vault por ruta…",
            Vault,
            Action::OpenVaultPathDialog,
            vec![],
            Global,
        ),
        (
            "vault.close",
            "Cerrar vault",
            Vault,
            Action::CloseVault,
            vec![],
            Global,
        ),
        (
            "vault.rescan",
            "Volver a escanear el vault",
            Vault,
            Action::RescanVault,
            vec![cmd_shift(Key::R)],
            Global,
        ),
        (
            "file.new-note",
            "Nueva nota",
            File,
            Action::NewNote {
                parent: None,
                name: None,
            },
            vec![cmd(Key::N)],
            Global,
        ),
        (
            "file.new-folder",
            "Nueva carpeta…",
            File,
            Action::NewFolderDialog(None),
            vec![],
            Global,
        ),
        (
            "file.save",
            "Guardar",
            File,
            Action::Save,
            vec![cmd(Key::S)],
            Global,
        ),
        (
            "file.save-all",
            "Guardar todo",
            File,
            Action::SaveAll,
            vec![],
            Global,
        ),
        (
            "file.rename",
            "Renombrar nota activa…",
            File,
            Action::RenameDialog(None),
            vec![plain(Key::F2)],
            Global,
        ),
        (
            "file.move",
            "Mover nota activa a…",
            File,
            Action::MoveDialog(None),
            vec![],
            Global,
        ),
        (
            "file.delete",
            "Eliminar nota activa…",
            File,
            Action::DeleteDialog(None),
            vec![],
            Global,
        ),
        (
            "edit.undo",
            "Deshacer",
            Edit,
            edit(EditorCommand::Undo),
            vec![cmd(Key::Z)],
            Editor,
        ),
        (
            "edit.redo",
            "Rehacer",
            Edit,
            edit(EditorCommand::Redo),
            vec![cmd(Key::Y), cmd_shift(Key::Z)],
            Editor,
        ),
        (
            "edit.bold",
            "Negrita",
            Edit,
            format(InlineFormat::Bold),
            vec![cmd(Key::B)],
            Editor,
        ),
        (
            "edit.italic",
            "Cursiva",
            Edit,
            format(InlineFormat::Italic),
            vec![cmd(Key::I)],
            Editor,
        ),
        (
            "edit.strike",
            "Tachado",
            Edit,
            format(InlineFormat::Strike),
            vec![],
            Editor,
        ),
        (
            "edit.code",
            "Código en línea",
            Edit,
            format(InlineFormat::Code),
            vec![],
            Editor,
        ),
        (
            "edit.highlight",
            "Resaltado",
            Edit,
            format(InlineFormat::Highlight),
            vec![],
            Editor,
        ),
        (
            "edit.attachment",
            "Insertar imagen o adjunto…",
            Edit,
            Action::InsertAttachments,
            vec![],
            Global,
        ),
        (
            "edit.link",
            "Insertar enlace",
            Edit,
            edit(EditorCommand::InsertLink),
            vec![cmd(Key::K)],
            Editor,
        ),
        (
            "edit.toggle-task",
            "Marcar/desmarcar tarea",
            Edit,
            edit(EditorCommand::ToggleTask),
            vec![cmd(Key::L)],
            Editor,
        ),
        (
            "edit.find",
            "Buscar en el documento",
            Edit,
            Action::OpenFind { replace: false },
            vec![cmd(Key::F)],
            Global,
        ),
        (
            "edit.replace",
            "Buscar y reemplazar",
            Edit,
            Action::OpenFind { replace: true },
            vec![cmd(Key::H)],
            Global,
        ),
        (
            "edit.find-next",
            "Siguiente coincidencia",
            Edit,
            edit(EditorCommand::FindNext),
            vec![plain(Key::F3)],
            Global,
        ),
        (
            "edit.find-previous",
            "Coincidencia anterior",
            Edit,
            edit(EditorCommand::FindPrevious),
            vec![shift(Key::F3)],
            Global,
        ),
        (
            "tabs.close",
            "Cerrar pestaña",
            Tabs,
            Action::CloseTab(None),
            vec![cmd(Key::W)],
            Global,
        ),
        (
            "tabs.next",
            "Pestaña siguiente",
            Tabs,
            Action::NextTab,
            vec![cmd(Key::Tab)],
            Global,
        ),
        (
            "tabs.previous",
            "Pestaña anterior",
            Tabs,
            Action::PrevTab,
            vec![cmd_shift(Key::Tab)],
            Global,
        ),
        (
            "nav.back",
            "Atrás",
            Navigation,
            Action::GoBack,
            vec![cmd_alt(Key::ArrowLeft)],
            Global,
        ),
        (
            "nav.forward",
            "Adelante",
            Navigation,
            Action::GoForward,
            vec![cmd_alt(Key::ArrowRight)],
            Global,
        ),
        (
            "view.split",
            "Dividir / unir el área central",
            View,
            Action::ToggleSplit,
            vec![cmd(Key::Backslash)],
            Global,
        ),
        (
            "view.toggle-mode",
            "Alternar edición / vista previa",
            View,
            Action::ToggleViewMode,
            vec![cmd(Key::E)],
            Global,
        ),
        (
            "view.line-numbers",
            "Mostrar/ocultar números de línea",
            View,
            Action::ToggleLineNumbers,
            vec![],
            Global,
        ),
        (
            "view.toggle-left",
            "Mostrar/ocultar barra lateral",
            View,
            Action::ToggleLeftPanel,
            vec![cmd(Key::OpenBracket)],
            Global,
        ),
        (
            "view.toggle-right",
            "Mostrar/ocultar panel derecho",
            View,
            Action::ToggleRightPanel,
            vec![cmd(Key::CloseBracket)],
            Global,
        ),
        (
            "view.files",
            "Mostrar el explorador de archivos",
            View,
            Action::SetSidebarTab(SidebarTab::Files),
            vec![cmd_shift(Key::E)],
            Global,
        ),
        (
            "view.tags",
            "Mostrar etiquetas",
            View,
            Action::FilterByTag(None),
            vec![cmd_shift(Key::T)],
            Global,
        ),
        (
            "view.bookmarks",
            "Mostrar favoritos y recientes",
            View,
            Action::SetSidebarTab(SidebarTab::Bookmarks),
            vec![cmd_shift(Key::B)],
            Global,
        ),
        (
            "search.global",
            "Buscar en el vault",
            View,
            Action::ShowSearch,
            vec![cmd_shift(Key::F)],
            Global,
        ),
        (
            "view.graph",
            "Mostrar u ocultar el grafo",
            View,
            Action::ToggleGraph,
            vec![cmd(Key::G)],
            Global,
        ),
        (
            "index.rebuild",
            "Reconstruir índices (enlaces y búsqueda)",
            Vault,
            Action::RebuildIndex,
            vec![],
            Global,
        ),
        (
            "file.backups",
            "Historial de copias de la nota",
            File,
            Action::ShowBackups,
            vec![],
            Global,
        ),
        (
            "file.toggle-favorite",
            "Añadir o quitar la nota de favoritos",
            File,
            Action::ToggleFavorite(None),
            vec![cmd_shift(Key::D)],
            Global,
        ),
        (
            "view.expand-all",
            "Expandir todas las carpetas",
            View,
            Action::ExpandAll,
            vec![],
            Global,
        ),
        (
            "view.collapse-all",
            "Contraer todas las carpetas",
            View,
            Action::CollapseAll,
            vec![],
            Global,
        ),
        (
            "app.command-palette",
            "Paleta de comandos",
            App,
            Action::OpenCommandPalette,
            vec![cmd(Key::P)],
            Global,
        ),
        (
            "app.settings",
            "Configuración",
            App,
            Action::OpenSettings,
            vec![cmd(Key::Comma)],
            Global,
        ),
        (
            "app.toggle-autosave",
            "Activar/desactivar autoguardado",
            App,
            Action::ToggleAutosave,
            vec![],
            Global,
        ),
        (
            "app.quit",
            "Salir",
            App,
            Action::Quit,
            vec![cmd(Key::Q)],
            Global,
        ),
    ];
    commands
        .into_iter()
        .filter_map(|(id, label, category, action, shortcuts, scope)| {
            r.register(Command {
                id,
                label,
                category,
                action,
                shortcuts,
                scope,
            })
            .err()
        })
        .collect()
}
