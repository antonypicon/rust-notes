//! Capa de presentación (egui). Cada submódulo pinta una zona de la ventana a
//! partir de una [`View`] de solo lectura y emite [`Action`]s; ninguno muta el
//! estado de la aplicación ni accede al disco.
//!
//! Excepciones acotadas y explícitas:
//! * `center`/`editor` reciben `&mut Workspace` para que el editor provisional
//!   (Fase 2) edite el texto en sitio; el cambio se notifica con una acción.
//! * `dialogs`/`command_palette` reciben `&mut Overlay` con el texto que el
//!   usuario está escribiendo en la ventana modal.

pub mod center;
pub mod command_palette;
pub mod dialogs;
pub mod editor;
pub mod format;
pub mod graph_view;
pub mod icons;
pub mod image_cache;
pub mod inspector;
pub mod search;
pub mod settings;
pub mod sidebar;
pub mod statusbar;
pub mod tabs;
pub mod theme;
pub mod topbar;
pub mod virtual_list;
pub mod widgets;

use crate::commands::{Action, CommandRegistry};
use crate::keymap::Keymap;
use crate::session::SessionState;
use crate::state::{Notice, VaultState};
use crate::workspace::Workspace;
use theme::Palette;

/// Instantánea de solo lectura de todo lo que la UI necesita en un frame.
pub struct View<'a> {
    pub palette: &'a Palette,
    pub keymap: &'a Keymap,
    pub registry: &'a CommandRegistry,
    pub session: &'a SessionState,
    pub vault: Option<&'a VaultState>,
    pub workspace: &'a Workspace,
    pub notice: Option<&'a Notice>,
    /// Visibilidad efectiva de los paneles en este frame (preferencia del
    /// usuario combinada con el ancho disponible de la ventana).
    pub panels: PanelVisibility,
}

#[derive(Debug, Clone, Copy)]
pub struct PanelVisibility {
    pub left: bool,
    pub right: bool,
}

/// Cola de acciones producidas durante el frame.
pub type Actions = Vec<Action>;
