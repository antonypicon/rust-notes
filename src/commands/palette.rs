//! Búsqueda de la paleta de comandos: comandos, notas y "crear nota".
//! Lógica pura; la UI solo la invoca cuando cambia la consulta.

use crate::core::{TreeNode, VaultPath, fuzzy};

use super::{Action, CommandRegistry};

/// Máximo de resultados mostrados.
const LIMIT: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteItem {
    /// Índice en [`CommandRegistry::commands`].
    Command(usize),
    Note(VaultPath),
    CreateNote(String),
}

impl PaletteItem {
    pub fn action(&self, registry: &CommandRegistry) -> Option<Action> {
        match self {
            Self::Command(i) => registry.commands().get(*i).map(|c| c.action.clone()),
            Self::Note(path) => Some(Action::Open(path.clone())),
            Self::CreateNote(name) => Some(Action::NewNote {
                parent: None,
                name: Some(name.clone()),
            }),
        }
    }
}

/// Sin consulta: todos los comandos. Con consulta: comandos y notas por
/// relevancia y, si ninguna nota se llama exactamente así, la opción de crearla.
pub fn search(query: &str, registry: &CommandRegistry, notes: &[&TreeNode]) -> Vec<PaletteItem> {
    let query = query.trim();
    if query.is_empty() {
        return (0..registry.commands().len())
            .map(PaletteItem::Command)
            .collect();
    }
    let mut scored: Vec<(i32, PaletteItem)> = Vec::new();
    for (i, command) in registry.commands().iter().enumerate() {
        let haystack = format!("{}: {}", command.category.label(), command.label);
        let best = fuzzy::score(query, command.label).max(fuzzy::score(query, &haystack));
        if let Some(s) = best {
            scored.push((s + 4, PaletteItem::Command(i)));
        }
    }
    let mut exact = false;
    for note in notes {
        let name = note.display_name();
        exact |= name.eq_ignore_ascii_case(query);
        let by_name = fuzzy::score(query, name).map(|s| s + 2);
        let by_path = fuzzy::score(query, note.path.as_str());
        if let Some(s) = by_name.max(by_path) {
            scored.push((s, PaletteItem::Note(note.path.clone())));
        }
    }
    scored.sort_by_key(|s| std::cmp::Reverse(s.0));
    let mut items: Vec<_> = scored
        .into_iter()
        .take(LIMIT)
        .map(|(_, item)| item)
        .collect();
    let valid_name = crate::core::store::validate_name(query).is_ok();
    if !exact && valid_name {
        items.push(PaletteItem::CreateNote(query.to_owned()));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::FileTree;

    #[test]
    fn finds_commands_notes_and_offers_creation() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Proyectos")).unwrap();
        std::fs::write(dir.path().join("Proyectos/Nueva idea.md"), "").unwrap();
        let tree = FileTree::scan(dir.path()).unwrap();
        let notes = tree.notes();
        let (registry, _) = CommandRegistry::with_builtins();

        let all = search("", &registry, &notes);
        assert_eq!(all.len(), registry.commands().len());

        let results = search("nueva", &registry, &notes);
        assert!(
            results.iter().any(
                |i| matches!(i, PaletteItem::Note(p) if p.as_str() == "Proyectos/Nueva idea.md")
            )
        );
        assert!(results.iter().any(|i| matches!(i, PaletteItem::Command(_))));
        assert_eq!(
            results.last(),
            Some(&PaletteItem::CreateNote("nueva".into()))
        );

        let exact = search("nueva idea", &registry, &notes);
        assert!(
            !exact
                .iter()
                .any(|i| matches!(i, PaletteItem::CreateNote(_)))
        );
        assert_eq!(
            exact[0],
            PaletteItem::Note(VaultPath::parse("Proyectos/Nueva idea.md").unwrap())
        );

        assert!(
            !search("a/b", &registry, &notes)
                .iter()
                .any(|i| matches!(i, PaletteItem::CreateNote(_)))
        );
    }
}
