//! Estado de sesión persistido entre ejecuciones (vault abierto, recientes,
//! paneles visibles, carpetas expandidas). Se guarda mediante el almacenamiento
//! de eframe en el directorio de configuración del usuario, nunca dentro del
//! vault: abrir una carpeta no debe modificarla.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::VaultPath;
use crate::core::path::{is_within, rebase};

pub const STORAGE_KEY: &str = "rust-notes/session";
const MAX_RECENT: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionState {
    pub last_vault: Option<PathBuf>,
    pub recent_vaults: Vec<PathBuf>,
    pub show_left_panel: bool,
    pub show_right_panel: bool,
    /// Carpetas expandidas por vault (clave: raíz canónica).
    pub expanded: BTreeMap<PathBuf, Vec<VaultPath>>,
    /// Pestañas abiertas por vault.
    pub tabs: BTreeMap<PathBuf, TabsSession>,
    /// Notas favoritas y abiertas recientemente, por vault.
    pub bookmarks: BTreeMap<PathBuf, Bookmarks>,
    pub sidebar_tab: SidebarTab,
    pub preferences: Preferences,
}

/// Pestaña de la barra lateral izquierda.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidebarTab {
    #[default]
    Files,
    Tags,
    Bookmarks,
    Search,
}

/// Favoritos y recientes de un vault. Se guardan en la configuración del
/// usuario (no en el vault) igual que las pestañas abiertas.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmarks {
    pub favorites: Vec<VaultPath>,
    /// La más reciente primero.
    pub recent: Vec<VaultPath>,
}

const MAX_RECENT_NOTES: usize = 20;

impl Bookmarks {
    pub fn visit(&mut self, path: &VaultPath) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(MAX_RECENT_NOTES);
    }

    /// Añade o quita de favoritos. Devuelve si queda como favorito.
    pub fn toggle_favorite(&mut self, path: &VaultPath) -> bool {
        if let Some(i) = self.favorites.iter().position(|p| p == path) {
            self.favorites.remove(i);
            false
        } else {
            self.favorites.push(path.clone());
            true
        }
    }

    pub fn is_favorite(&self, path: &VaultPath) -> bool {
        self.favorites.contains(path)
    }

    /// Sigue a un renombrado o movimiento (de una nota o de su carpeta).
    pub fn rename(&mut self, from: &VaultPath, to: &VaultPath) {
        for p in self.favorites.iter_mut().chain(self.recent.iter_mut()) {
            if let Some(new) = rebase(p, from, to) {
                *p = new;
            }
        }
    }

    /// Olvida lo que estaba en `path` (borrado).
    pub fn remove(&mut self, path: &VaultPath) {
        self.favorites.retain(|p| !is_within(p, path));
        self.recent.retain(|p| !is_within(p, path));
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TabsSession {
    pub open: Vec<VaultPath>,
    pub active: Option<VaultPath>,
}

/// Preferencias del usuario (diálogo de configuración, Ctrl+,).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub autosave: bool,
    pub autosave_delay_ms: u64,
    /// Números de línea en el editor.
    pub line_numbers: bool,
    /// `oscuro`, `claro`, `sistema` o el nombre de un tema TOML propio.
    pub theme: String,
    /// Copia de la versión anterior de cada nota al guardar.
    pub backups: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            autosave: true,
            autosave_delay_ms: 1500,
            line_numbers: false,
            theme: "sistema".into(),
            backups: false,
        }
    }
}

impl Preferences {
    pub fn autosave_delay(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.autosave_delay_ms.clamp(200, 60_000))
    }
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            last_vault: None,
            recent_vaults: Vec::new(),
            show_left_panel: true,
            show_right_panel: true,
            expanded: BTreeMap::new(),
            tabs: BTreeMap::new(),
            bookmarks: BTreeMap::new(),
            sidebar_tab: SidebarTab::default(),
            preferences: Preferences::default(),
        }
    }
}

impl SessionState {
    /// Coloca `path` al principio de recientes, sin duplicados y con límite.
    pub fn remember_vault(&mut self, path: &Path) {
        self.recent_vaults.retain(|p| p != path);
        self.recent_vaults.insert(0, path.to_path_buf());
        self.recent_vaults.truncate(MAX_RECENT);
        self.last_vault = Some(path.to_path_buf());
    }

    pub fn forget_vault(&mut self, path: &Path) {
        self.recent_vaults.retain(|p| p != path);
        self.expanded.remove(path);
        self.tabs.remove(path);
        self.bookmarks.remove(path);
        if self.last_vault.as_deref() == Some(path) {
            self.last_vault = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_vaults_are_deduplicated_and_capped() {
        let mut s = SessionState::default();
        for i in 0..15 {
            s.remember_vault(Path::new(&format!("/v{i}")));
        }
        s.remember_vault(Path::new("/v3"));
        assert_eq!(s.recent_vaults.len(), MAX_RECENT);
        assert_eq!(s.recent_vaults[0], Path::new("/v3"));
        assert_eq!(
            s.recent_vaults
                .iter()
                .filter(|p| *p == Path::new("/v3"))
                .count(),
            1
        );
        s.forget_vault(Path::new("/v3"));
        assert!(s.last_vault.is_none());
    }

    #[test]
    fn bookmarks_follow_renames() {
        let p = |s: &str| VaultPath::parse(s).unwrap();
        let mut b = Bookmarks::default();
        assert!(b.toggle_favorite(&p("A/x.md")));
        b.visit(&p("y.md"));
        b.visit(&p("A/x.md"));
        b.visit(&p("y.md"));
        assert_eq!(b.recent, [p("y.md"), p("A/x.md")]);
        b.rename(&p("A"), &p("B"));
        assert!(b.is_favorite(&p("B/x.md")));
        b.remove(&p("B"));
        assert!(b.favorites.is_empty());
        assert_eq!(b.recent, [p("y.md")]);
        assert!(b.toggle_favorite(&p("y.md")));
        assert!(!b.toggle_favorite(&p("y.md")), "segunda vez: se quita");
    }
}
