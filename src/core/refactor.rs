//! Actualización de enlaces al renombrar o mover notas, adjuntos o carpetas.
//!
//! Regla única: tras el cambio, **cada enlace debe seguir llegando al mismo
//! archivo**. Para cada enlace se resuelve el destino antes del cambio y se
//! comprueba si el mismo texto, escrito desde la nueva ubicación de la nota,
//! sigue resolviendo al destino trasladado. Solo si no es así se reescribe
//! (y solo el nombre o la ruta: la `#sección`, el `|alias` y el texto del
//! enlace se conservan). Así un movimiento que no rompe nada no toca ningún
//! archivo, y también se corrigen los enlaces que un nombre nuevo volvería
//! ambiguos.

use super::analysis::{LinkKind, analyze};
use super::graph::KnowledgeGraph;
use super::links::{LinkResolver, Resolution, relative_link, wiki_path};
use super::path::{VaultPath, is_within, rebase};
use super::text::TextEdit;
use super::vault::is_note_name;

/// Renombrado o movimiento de una entrada (archivo o carpeta).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocation {
    pub from: VaultPath,
    pub to: VaultPath,
}

impl Relocation {
    pub fn new(from: VaultPath, to: VaultPath) -> Self {
        Self { from, to }
    }

    /// Ruta tras el cambio (las que no están afectadas no cambian).
    pub fn apply(&self, path: &VaultPath) -> VaultPath {
        rebase(path, &self.from, &self.to).unwrap_or_else(|| path.clone())
    }

    /// Resolutor del vault tal como quedará tras el cambio.
    pub fn resolver_after(&self, before: &LinkResolver) -> LinkResolver {
        LinkResolver::new(before.paths().map(|p| self.apply(p)))
    }
}

/// Ediciones que mantienen los enlaces de `text` (la nota que estaba en
/// `source` antes del cambio) apuntando a los mismos destinos.
pub fn update_links(
    text: &str,
    source: &VaultPath,
    relocation: &Relocation,
    before: &LinkResolver,
    after: &LinkResolver,
) -> Vec<TextEdit> {
    let source_after = relocation.apply(source);
    let mut edits = Vec::new();
    for link in analyze(text).links {
        let Some(range) = link.range else { continue };
        let resolved = before.resolve(source, link.kind, &link.target);
        let Some(target) = resolved.best() else {
            continue;
        };
        let target_after = relocation.apply(target);
        if after.resolve(&source_after, link.kind, &link.target).best() == Some(&target_after) {
            continue;
        }
        let replacement = match link.kind {
            // Se respeta el estilo: un enlace escrito con carpetas sigue con ellas.
            LinkKind::Wiki if link.target.contains('/') => wiki_path(&target_after),
            LinkKind::Wiki => after.shortest_name(&source_after, &target_after),
            LinkKind::Markdown => relative_link(&source_after, &target_after),
        };
        edits.push(TextEdit::new(range, replacement));
    }
    edits
}

/// Notas cuyos enlaces pueden cambiar de destino (en rutas de antes del
/// cambio): las que enlazan a algo afectado, las afectadas (sus rutas
/// relativas cambian) y las que enlazan a archivos con el mismo nombre que
/// el nuevo (podrían volverse ambiguos).
pub fn affected_notes(graph: &KnowledgeGraph, relocation: &Relocation) -> Vec<VaultPath> {
    let resolver = graph.resolver();
    let moved: Vec<&VaultPath> = resolver
        .paths()
        .filter(|p| is_within(p, &relocation.from))
        .collect();
    let mut targets: Vec<VaultPath> = moved.iter().map(|p| (*p).clone()).collect();
    let root = VaultPath::root();
    for path in &moved {
        let new = relocation.apply(path);
        let name = if is_note_name(new.file_name()) {
            new.file_stem()
        } else {
            new.file_name()
        };
        targets.extend(candidates(resolver.resolve_name(&root, name)));
    }
    let mut notes: Vec<VaultPath> = targets
        .iter()
        .flat_map(|t| graph.backlinks(t))
        .map(|b| b.source.clone())
        .chain(
            moved
                .iter()
                .filter(|p| graph.note(p).is_some())
                .map(|p| (*p).clone()),
        )
        .collect();
    notes.sort();
    notes.dedup();
    notes
}

fn candidates(resolution: Resolution) -> Vec<VaultPath> {
    match resolution {
        Resolution::Unique(p) => vec![p],
        Resolution::Ambiguous(list) => list,
        Resolution::Missing => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::core::graph::NoteSummary;
    use crate::core::text::apply_edits;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    fn rewrite(files: &[&str], source: &str, text: &str, from: &str, to: &str) -> String {
        let before = LinkResolver::new(files.iter().map(|f| p(f)));
        let reloc = Relocation::new(p(from), p(to));
        let after = reloc.resolver_after(&before);
        apply_edits(
            text,
            &update_links(text, &p(source), &reloc, &before, &after),
        )
    }

    const FILES: &[&str] = &[
        "Inicio.md",
        "A/Old.md",
        "A/ref.md",
        "B/Nota.md",
        "img/logo.png",
    ];

    #[test]
    fn rename_updates_every_link_form() {
        let text = "[[Old]] [[Old#Sección|alias]] [[A/Old]] ![[Old.md]]\n\
                    [x](Old.md) [y](./Old.md#p) [[Inicio]] [[Nada]]\n\
                    ```\n[[Old]]\n```\n";
        let out = rewrite(FILES, "A/ref.md", text, "A/Old.md", "A/Nuevo nombre.md");
        assert_eq!(
            out,
            "[[Nuevo nombre]] [[Nuevo nombre#Sección|alias]] [[A/Nuevo nombre]] ![[Nuevo nombre]]\n\
             [x](Nuevo%20nombre.md) [y](Nuevo%20nombre.md#p) [[Inicio]] [[Nada]]\n\
             ```\n[[Old]]\n```\n"
        );
    }

    #[test]
    fn moving_a_note_fixes_its_relative_links_only() {
        let text = "[i](../Inicio.md) [[Nota]] ![l](../img/logo.png)";
        let out = rewrite(FILES, "A/ref.md", text, "A/ref.md", "A/sub/ref.md");
        assert_eq!(
            out,
            "[i](../../Inicio.md) [[Nota]] ![l](../../img/logo.png)"
        );
        // Si nada se rompe, no hay ediciones.
        let text = "[[Nota]] [[Old]]";
        assert_eq!(
            rewrite(FILES, "Inicio.md", text, "A/Old.md", "B/Old.md"),
            text
        );
    }

    #[test]
    fn folder_rename_and_attachments() {
        let text = "[[A/Old]] [[Old]] [o](A/Old.md) ![[logo.png]] ![x](img/logo.png)";
        assert_eq!(
            rewrite(FILES, "Inicio.md", text, "A", "Z"),
            "[[Z/Old]] [[Old]] [o](Z/Old.md) ![[logo.png]] ![x](img/logo.png)"
        );
        assert_eq!(
            rewrite(FILES, "Inicio.md", text, "img/logo.png", "img/marca.png"),
            "[[A/Old]] [[Old]] [o](A/Old.md) ![[marca.png]] ![x](img/marca.png)"
        );
    }

    #[test]
    fn new_name_collisions_keep_links_on_their_target() {
        // [[Nota]] en A/ref.md apunta a B/Nota.md; al renombrar A/Old a
        // A/Nota, el mismo texto apuntaría a la nota de su carpeta.
        let text = "[[Nota]] y [[Old]]";
        assert_eq!(
            rewrite(FILES, "A/ref.md", text, "A/Old.md", "A/Nota.md"),
            "[[B/Nota]] y [[A/Nota]]"
        );
    }

    #[test]
    fn affected_notes_come_from_the_graph() {
        let notes = [
            ("Inicio.md", "[[Old]]"),
            ("A/Old.md", "[i](../Inicio.md)"),
            ("A/ref.md", "[[Nota]]"),
            ("B/Nota.md", "sin enlaces"),
        ];
        let summaries: HashMap<_, _> = notes
            .iter()
            .map(|(path, text)| (p(path), NoteSummary::from(&analyze(text))))
            .collect();
        let graph = KnowledgeGraph::build(summaries, LinkResolver::new(FILES.iter().map(|f| p(f))));
        let affected = affected_notes(&graph, &Relocation::new(p("A/Old.md"), p("A/Nota.md")));
        assert_eq!(affected, [p("A/Old.md"), p("A/ref.md"), p("Inicio.md")]);
    }
}
