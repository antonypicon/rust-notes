//! Archivos de configuración editables a mano, en el directorio de datos de
//! la aplicación (`~/.local/share/rust-notes` en Linux):
//!
//! * `keys.toml`: atajos, `"comando.id" = "Ctrl+Shift+K"` o una lista;
//!   `""` o `[]` quita el atajo.
//! * `themes/<nombre>.toml`: temas propios (formato en [`Palette::from_toml`]).
//!
//! Se leen una vez al arrancar; los errores se muestran en Configuración.

use std::path::{Path, PathBuf};

use crate::commands::CommandRegistry;
use crate::ui::theme::Palette;

pub const APP_ID: &str = "rust-notes";

/// Directorio de datos de la aplicación (también guarda la sesión de eframe).
pub fn dir() -> Option<PathBuf> {
    eframe::storage_dir(APP_ID)
}

pub fn keys_path() -> Option<PathBuf> {
    dir().map(|d| d.join("keys.toml"))
}

pub fn themes_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("themes"))
}

/// Aplica `keys.toml` (si existe) al registro. Devuelve los errores.
pub fn load_keys(registry: &mut CommandRegistry) -> Vec<String> {
    let Some(path) = keys_path() else {
        return Vec::new();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => apply_keys(registry, &text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => vec![format!("{}: {e}", path.display())],
    }
}

fn apply_keys(registry: &mut CommandRegistry, text: &str) -> Vec<String> {
    let table: toml::Table = match toml::from_str(text) {
        Ok(t) => t,
        Err(e) => return vec![format!("keys.toml: {e}")],
    };
    let mut errors = Vec::new();
    let mut overrides = Vec::new();
    for (id, value) in &table {
        let keys: Option<Vec<&str>> = match value {
            toml::Value::String(s) if s.trim().is_empty() => Some(Vec::new()),
            toml::Value::String(s) => Some(vec![s.as_str()]),
            toml::Value::Array(items) => items.iter().map(|v| v.as_str()).collect(),
            _ => None,
        };
        match keys {
            Some(keys) => overrides.push((id.as_str(), keys)),
            None => errors.push(format!(
                "keys.toml: «{id}» debe ser un texto o una lista de textos"
            )),
        }
    }
    errors.extend(
        registry
            .override_shortcuts(overrides)
            .into_iter()
            .map(|e| format!("keys.toml: {e}")),
    );
    errors
}

/// Temas propios ordenados por nombre, y los errores de los que no cargan.
pub fn load_themes() -> (Vec<(String, Palette)>, Vec<String>) {
    let mut themes = Vec::new();
    let mut errors = Vec::new();
    let Some(entries) = themes_dir().and_then(|d| std::fs::read_dir(d).ok()) else {
        return (themes, errors);
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let load_font = |file: &str| {
            let full = dir.join(file);
            std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))
        };
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| Palette::from_toml(&text, load_font));
        match parsed {
            Ok(palette) => themes.push((name.to_string(), palette)),
            Err(e) => errors.push(format!("themes/{name}.toml: {e}")),
        }
    }
    themes.sort_by(|a, b| a.0.cmp(&b.0));
    (themes, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_file_overrides_and_reports() {
        let (mut r, _) = CommandRegistry::with_builtins();
        let errors = apply_keys(
            &mut r,
            r#"
"view.graph" = "Alt+G"
"app.quit" = ""
"search.global" = ["Ctrl+Shift+F", "F3"]
"app.settings" = 3
"#,
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(r.get("view.graph").unwrap().shortcuts.len(), 1);
        assert!(r.get("app.quit").unwrap().shortcuts.is_empty());
        assert_eq!(r.get("search.global").unwrap().shortcuts.len(), 2);
        assert_eq!(apply_keys(&mut r, "no es toml =").len(), 1);
    }
}
