//! Registro de comandos: la superficie pública de "cosas que se pueden hacer".
//!
//! Cada comando tiene un identificador estable (`"file.new-note"`), una
//! etiqueta, una categoría, la [`Action`] que dispara y un atajo opcional.
//! La paleta de comandos y el mapa de teclas se construyen a partir de aquí, y
//! los módulos (y en el futuro los plugins) registran los suyos con
//! [`CommandRegistry::register`].

mod action;
pub mod builtin;
pub mod palette;

pub use action::Action;

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Vault,
    File,
    Edit,
    Tabs,
    Navigation,
    View,
    App,
}

/// Cuándo están activos los atajos de un comando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Siempre que no haya un diálogo abierto.
    Global,
    /// Solo si el foco está en el editor (o en ningún sitio) y la nota activa
    /// está en modo edición: así `Ctrl+Z` en un campo de texto deshace ese
    /// campo y no el documento.
    Editor,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vault => "Vault",
            Self::File => "Archivo",
            Self::Edit => "Edición",
            Self::Tabs => "Pestañas",
            Self::Navigation => "Navegación",
            Self::View => "Vista",
            Self::App => "Aplicación",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub action: Action,
    /// El primero es el que se muestra en menús y en la paleta.
    pub shortcuts: Vec<KeyboardShortcut>,
    pub scope: Scope,
}

impl Command {
    pub fn shortcut(&self) -> Option<KeyboardShortcut> {
        self.shortcuts.first().copied()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("el comando «{0}» ya está registrado")]
    DuplicateId(&'static str),
    #[error("el atajo de «{0}» ya lo usa «{1}»")]
    DuplicateShortcut(&'static str, &'static str),
}

#[derive(Debug, Default)]
pub struct CommandRegistry {
    commands: Vec<Command>,
}

impl CommandRegistry {
    /// Registro con todos los comandos integrados y los conflictos hallados.
    pub fn with_builtins() -> (Self, Vec<RegistryError>) {
        let mut registry = Self::default();
        let errors = builtin::register(&mut registry);
        (registry, errors)
    }

    pub fn register(&mut self, command: Command) -> Result<(), RegistryError> {
        if self.commands.iter().any(|c| c.id == command.id) {
            return Err(RegistryError::DuplicateId(command.id));
        }
        for shortcut in &command.shortcuts {
            if let Some(other) = self
                .commands
                .iter()
                .find(|c| c.shortcuts.contains(shortcut))
            {
                return Err(RegistryError::DuplicateShortcut(command.id, other.id));
            }
        }
        self.commands.push(command);
        Ok(())
    }

    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    pub fn get(&self, id: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.id == id)
    }

    /// Sustituye los atajos de los comandos indicados (`id` → atajos; una
    /// lista vacía quita el atajo). Un atajo asignado así se retira de
    /// cualquier otro comando que lo tuviera. Devuelve los errores.
    pub fn override_shortcuts<'a>(
        &mut self,
        overrides: impl IntoIterator<Item = (&'a str, Vec<&'a str>)>,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        for (id, texts) in overrides {
            let Some(index) = self.commands.iter().position(|c| c.id == id) else {
                errors.push(format!("comando desconocido: {id}"));
                continue;
            };
            let mut shortcuts = Vec::new();
            for text in texts {
                match parse_shortcut(text) {
                    Some(s) => shortcuts.push(s),
                    None => errors.push(format!("{id}: atajo no válido «{text}»")),
                }
            }
            for (i, other) in self.commands.iter_mut().enumerate() {
                if i != index {
                    other.shortcuts.retain(|s| !shortcuts.contains(s));
                }
            }
            self.commands[index].shortcuts = shortcuts;
        }
        errors
    }

    /// Comando asociado a una acción (para mostrar su atajo en menús).
    pub fn for_action(&self, action: &Action) -> Option<&Command> {
        self.commands.iter().find(|c| c.action == *action)
    }
}

/// `"Ctrl+Shift+K"`, `"Alt+F2"`, `"Ctrl+["`. `Ctrl` y `Cmd` son la tecla de
/// comando de la plataforma (`Ctrl` en Linux y Windows, `⌘` en macOS).
pub fn parse_shortcut(text: &str) -> Option<KeyboardShortcut> {
    let text = text.trim();
    // La tecla puede ser «+» (Ctrl++): se separa por el último «+» no final.
    let split = text[..text.len().saturating_sub(1)].rfind('+');
    let (mods, key) = match split {
        Some(i) => (&text[..i], &text[i + 1..]),
        None => ("", text),
    };
    let mut modifiers = Modifiers::NONE;
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        match m.trim().to_lowercase().as_str() {
            "ctrl" | "cmd" | "command" | "control" => modifiers |= Modifiers::COMMAND,
            "shift" | "mayús" | "mayus" => modifiers |= Modifiers::SHIFT,
            "alt" | "option" => modifiers |= Modifiers::ALT,
            _ => return None,
        }
    }
    let key = key.trim();
    let key = Key::from_name(key).or_else(|| Key::from_name(&key.to_uppercase()))?;
    Some(KeyboardShortcut::new(modifiers, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers};

    fn cmd(id: &'static str, shortcut: Option<KeyboardShortcut>) -> Command {
        Command {
            id,
            label: id,
            category: Category::App,
            action: Action::Quit,
            shortcuts: shortcut.into_iter().collect(),
            scope: Scope::Global,
        }
    }

    #[test]
    fn rejects_duplicates() {
        let mut r = CommandRegistry::default();
        let s = KeyboardShortcut::new(Modifiers::COMMAND, Key::K);
        r.register(cmd("a", Some(s))).unwrap();
        assert_eq!(
            r.register(cmd("a", None)),
            Err(RegistryError::DuplicateId("a"))
        );
        assert_eq!(
            r.register(cmd("b", Some(s))),
            Err(RegistryError::DuplicateShortcut("b", "a"))
        );
        assert!(r.get("a").is_some());
    }

    #[test]
    fn shortcuts_parse_and_override() {
        let k = |m, key| Some(KeyboardShortcut::new(m, key));
        assert_eq!(
            parse_shortcut("Ctrl+Shift+k"),
            k(Modifiers::COMMAND | Modifiers::SHIFT, Key::K)
        );
        assert_eq!(parse_shortcut("alt+F2"), k(Modifiers::ALT, Key::F2));
        assert_eq!(
            parse_shortcut("Ctrl+["),
            k(Modifiers::COMMAND, Key::OpenBracket)
        );
        assert_eq!(parse_shortcut("Ctrl++"), k(Modifiers::COMMAND, Key::Plus));
        assert_eq!(parse_shortcut("F5"), k(Modifiers::NONE, Key::F5));
        assert_eq!(parse_shortcut("Hyper+K"), None);
        assert_eq!(parse_shortcut("Ctrl+Nada"), None);

        let (mut r, _) = CommandRegistry::with_builtins();
        let save = r.get("file.save").unwrap().shortcuts.clone();
        let errors = r.override_shortcuts([
            // Ctrl+S pasa a «Buscar en el vault» y se retira de «Guardar».
            ("search.global", vec!["Ctrl+S", "F4"]),
            ("view.graph", vec![]),
            ("no.existe", vec!["F9"]),
            ("app.quit", vec!["Ctrl+Raro"]),
        ]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert_eq!(r.get("search.global").unwrap().shortcuts.len(), 2);
        assert!(r.get("file.save").unwrap().shortcuts.len() < save.len().max(1));
        assert!(r.get("view.graph").unwrap().shortcuts.is_empty());
    }

    #[test]
    fn builtins_are_consistent() {
        let (r, errors) = CommandRegistry::with_builtins();
        assert_eq!(errors, vec![], "los comandos integrados no deben chocar");
        assert!(r.get("app.command-palette").is_some());
        assert!(r.for_action(&Action::Save).is_some());
    }
}
