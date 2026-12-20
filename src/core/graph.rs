//! Grafo de conocimiento del vault: backlinks, enlaces rotos, etiquetas y
//! notas con propiedades en común.
//!
//! Se construye en segundo plano a partir de los [`NoteSummary`] (lo que
//! guarda el índice SQLite) y de un [`LinkResolver`] con todos los archivos.
//! Es inmutable: la UI recibe una instantánea (`Arc<KnowledgeGraph>`) y la
//! consulta sin bloquear ni tocar la base de datos.

use std::collections::{BTreeMap, HashMap};

use super::analysis::{LinkKind, NoteAnalysis};
use super::frontmatter::PropValue;
use super::links::{LinkResolver, Resolution};
use super::path::VaultPath;
use super::tags::{tag_key, tag_matches};

/// Enlace tal como se indexa (sin posición en bytes: cambia con cada edición).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSummary {
    pub kind: LinkKind,
    pub target: String,
    pub heading: Option<String>,
    pub embed: bool,
    pub line: usize,
}

/// Lo que el índice recuerda de cada nota.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteSummary {
    pub title: Option<String>,
    pub links: Vec<LinkSummary>,
    pub tags: Vec<String>,
    pub properties: Vec<(String, PropValue)>,
}

impl From<&NoteAnalysis> for NoteSummary {
    fn from(a: &NoteAnalysis) -> Self {
        Self {
            title: a.title().map(str::to_owned),
            links: a
                .links
                .iter()
                .map(|l| LinkSummary {
                    kind: l.kind,
                    target: l.target.clone(),
                    heading: l.heading.clone(),
                    embed: l.embed,
                    line: l.line,
                })
                .collect(),
            tags: a.tags.clone(),
            properties: a
                .frontmatter
                .iter()
                .flat_map(|fm| &fm.properties)
                .map(|p| (p.key.clone(), p.value.clone()))
                .collect(),
        }
    }
}

/// Nota que enlaza a otra. Varios enlaces desde la misma nota se agrupan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlink {
    pub source: VaultPath,
    /// Líneas (desde 0) de cada enlace.
    pub lines: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenLink {
    pub source: VaultPath,
    pub target: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagInfo {
    /// Forma con la que aparece por primera vez (`Rust`).
    pub name: String,
    /// Clave de agrupación (`rust`).
    pub key: String,
    /// Notas que la usan.
    pub count: usize,
}

/// Nota relacionada por compartir etiquetas o valores de propiedades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Similar {
    pub path: VaultPath,
    pub score: usize,
    /// Qué comparten (`#rust`, `status: borrador`).
    pub shared: Vec<String>,
}

/// Propiedades que no indican parecido (fechas, títulos, alias únicos).
const NOT_FACETS: &[&str] = &["title", "aliases", "created", "updated", "modified", "date"];

#[derive(Debug, Default)]
pub struct KnowledgeGraph {
    resolver: LinkResolver,
    notes: HashMap<VaultPath, NoteSummary>,
    backlinks: HashMap<VaultPath, Vec<Backlink>>,
    broken: Vec<BrokenLink>,
    link_count: usize,
    tags: Vec<TagInfo>,
    tag_notes: HashMap<String, Vec<VaultPath>>,
    /// (propiedad, valor) normalizados → notas. Las etiquetas usan la clave `#`.
    facets: HashMap<(String, String), Vec<VaultPath>>,
}

impl KnowledgeGraph {
    pub fn build(notes: HashMap<VaultPath, NoteSummary>, resolver: LinkResolver) -> Self {
        let mut paths: Vec<&VaultPath> = notes.keys().collect();
        paths.sort();

        let mut backlinks: HashMap<VaultPath, BTreeMap<VaultPath, Vec<usize>>> = HashMap::new();
        let mut broken = Vec::new();
        let mut link_count = 0;
        let mut tag_names: BTreeMap<String, (String, Vec<VaultPath>)> = BTreeMap::new();
        let mut facets: HashMap<(String, String), Vec<VaultPath>> = HashMap::new();

        for path in &paths {
            let summary = &notes[*path];
            for link in &summary.links {
                link_count += 1;
                match resolver.resolve(path, link.kind, &link.target) {
                    Resolution::Missing => broken.push(BrokenLink {
                        source: (*path).clone(),
                        target: link.target.clone(),
                        line: link.line,
                    }),
                    resolved => {
                        if let Some(target) = resolved.best()
                            && target != *path
                        {
                            backlinks
                                .entry(target.clone())
                                .or_default()
                                .entry((*path).clone())
                                .or_default()
                                .push(link.line);
                        }
                    }
                }
            }
            for (key, value) in facets_of(&summary.tags, &summary.properties) {
                let list = facets.entry((key, value)).or_default();
                if list.last() != Some(*path) {
                    list.push((*path).clone());
                }
            }
            for tag in &summary.tags {
                let entry = tag_names
                    .entry(tag_key(tag))
                    .or_insert_with(|| (tag.clone(), Vec::new()));
                if entry.1.last() != Some(*path) {
                    entry.1.push((*path).clone());
                }
            }
        }

        let tags = tag_names
            .iter()
            .map(|(key, (name, notes))| TagInfo {
                name: name.clone(),
                key: key.clone(),
                count: notes.len(),
            })
            .collect();
        let tag_notes = tag_names
            .into_iter()
            .map(|(key, (_, notes))| (key, notes))
            .collect();
        let backlinks = backlinks
            .into_iter()
            .map(|(target, sources)| {
                let list = sources
                    .into_iter()
                    .map(|(source, lines)| Backlink { source, lines })
                    .collect();
                (target, list)
            })
            .collect();

        Self {
            resolver,
            notes,
            backlinks,
            broken,
            link_count,
            tags,
            tag_notes,
            facets,
        }
    }

    pub fn resolver(&self) -> &LinkResolver {
        &self.resolver
    }

    pub fn note(&self, path: &VaultPath) -> Option<&NoteSummary> {
        self.notes.get(path)
    }

    /// Todas las notas indexadas.
    pub fn notes(&self) -> impl Iterator<Item = (&VaultPath, &NoteSummary)> {
        self.notes.iter()
    }

    /// Enlaces resueltos entre notas, como `(origen, destino)`, sin repetir.
    pub fn note_links(&self) -> impl Iterator<Item = (&VaultPath, &VaultPath)> {
        self.backlinks
            .iter()
            .filter(|(target, _)| self.notes.contains_key(*target))
            .flat_map(|(target, sources)| sources.iter().map(move |b| (&b.source, target)))
    }

    pub fn note_count(&self) -> usize {
        self.notes.len()
    }

    pub fn link_count(&self) -> usize {
        self.link_count
    }

    /// Notas que enlazan a `path`, ordenadas por ruta, sin repetir.
    pub fn backlinks(&self, path: &VaultPath) -> &[Backlink] {
        self.backlinks.get(path).map_or(&[], Vec::as_slice)
    }

    /// Enlaces a notas o archivos que no existen, ordenados por nota.
    pub fn broken_links(&self) -> &[BrokenLink] {
        &self.broken
    }

    /// Etiquetas del vault ordenadas alfabéticamente.
    pub fn tags(&self) -> &[TagInfo] {
        &self.tags
    }

    /// Notas con la etiqueta `key` o con una anidada bajo ella, ordenadas.
    pub fn notes_with_tag(&self, key: &str) -> Vec<&VaultPath> {
        let key = tag_key(key);
        let mut found: Vec<&VaultPath> = self
            .tag_notes
            .iter()
            .filter(|(tag, _)| tag_matches(tag, &key))
            .flat_map(|(_, notes)| notes)
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Notas que comparten etiquetas o valores de propiedades con `path`
    /// (cuyo contenido actual se pasa aparte: puede no estar guardado).
    pub fn similar(
        &self,
        path: &VaultPath,
        tags: &[String],
        properties: &[(String, PropValue)],
        limit: usize,
    ) -> Vec<Similar> {
        let mut scores: HashMap<&VaultPath, Similar> = HashMap::new();
        for (key, value) in facets_of(tags, properties) {
            let label = if key == "#" {
                format!("#{value}")
            } else {
                format!("{key}: {value}")
            };
            let Some(notes) = self.facets.get(&(key, value)) else {
                continue;
            };
            for other in notes.iter().filter(|p| *p != path) {
                let entry = scores.entry(other).or_insert_with(|| Similar {
                    path: other.clone(),
                    score: 0,
                    shared: Vec::new(),
                });
                entry.score += 1;
                entry.shared.push(label.clone());
            }
        }
        let mut list: Vec<Similar> = scores.into_values().collect();
        list.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        list.truncate(limit);
        list
    }
}

/// Pares (propiedad, valor) normalizados que definen el parecido.
fn facets_of(tags: &[String], properties: &[(String, PropValue)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> =
        tags.iter().map(|t| ("#".to_owned(), tag_key(t))).collect();
    for (key, value) in properties {
        let key = key.to_lowercase();
        if NOT_FACETS.contains(&key.as_str()) || matches!(key.as_str(), "tags" | "tag") {
            continue;
        }
        for item in value.items() {
            let item = item.trim().to_lowercase();
            if !item.is_empty() {
                out.push((key.clone(), item));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::analysis::analyze;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    fn graph(notes: &[(&str, &str)], extra: &[&str]) -> KnowledgeGraph {
        let summaries: HashMap<_, _> = notes
            .iter()
            .map(|(path, text)| (p(path), NoteSummary::from(&analyze(text))))
            .collect();
        let files = notes
            .iter()
            .map(|(path, _)| p(path))
            .chain(extra.iter().map(|e| p(e)));
        KnowledgeGraph::build(summaries, LinkResolver::new(files))
    }

    #[test]
    fn backlinks_are_grouped_and_resolved() {
        let g = graph(
            &[
                (
                    "Inicio.md",
                    "[[A/Nota]] y [[Nota]] y otra vez [[nota]]\n[[Falta]] ![[logo.png]]",
                ),
                ("A/Nota.md", "[[Inicio]] [[Nota]]"),
                ("B/Nota.md", "[x](../Inicio.md) [y](../A/Nota.md#parte)"),
            ],
            &["img/logo.png"],
        );
        let to_a: Vec<_> = g
            .backlinks(&p("A/Nota.md"))
            .iter()
            .map(|b| (b.source.as_str(), b.lines.len()))
            .collect();
        // Desde la raíz, «Nota» es ambiguo y gana la menos profunda (orden
        // alfabético en empate): A/Nota. La propia nota no se cuenta.
        assert_eq!(to_a, [("B/Nota.md", 1), ("Inicio.md", 3)]);
        assert_eq!(g.backlinks(&p("Inicio.md")).len(), 2);
        assert_eq!(
            g.backlinks(&p("img/logo.png")).len(),
            1,
            "adjuntos incluidos"
        );
        assert_eq!(
            g.broken_links(),
            [BrokenLink {
                source: p("Inicio.md"),
                target: "Falta".into(),
                line: 1
            }]
        );
        assert_eq!(g.link_count(), 9);
    }

    #[test]
    fn tags_and_similarity() {
        let g = graph(
            &[
                (
                    "a.md",
                    "---\ntags: [Rust]\nstatus: borrador\ncreated: 2024-01-01\n---\n#gui/egui",
                ),
                (
                    "b.md",
                    "---\nstatus: Borrador\ncreated: 2024-01-01\n---\n#rust #gui",
                ),
                ("c.md", "#rust/async y #otra"),
                ("d.md", "nada"),
            ],
            &[],
        );
        let tags: Vec<_> = g
            .tags()
            .iter()
            .map(|t| (t.name.as_str(), t.count))
            .collect();
        assert_eq!(
            tags,
            [
                ("gui", 1),
                ("gui/egui", 1),
                ("otra", 1),
                ("Rust", 2),
                ("rust/async", 1)
            ]
        );
        let with: Vec<_> = g
            .notes_with_tag("RUST")
            .iter()
            .map(|p| p.as_str())
            .collect();
        assert_eq!(with, ["a.md", "b.md", "c.md"], "incluye las anidadas");
        let with: Vec<_> = g.notes_with_tag("gui").iter().map(|p| p.as_str()).collect();
        assert_eq!(with, ["a.md", "b.md"]);

        let a = g.note(&p("a.md")).unwrap();
        let similar = g.similar(&p("a.md"), &a.tags, &a.properties, 10);
        assert_eq!(similar.len(), 1);
        assert_eq!(similar[0].path, p("b.md"));
        assert_eq!(
            similar[0].shared,
            ["#rust", "status: borrador"],
            "sin fechas"
        );
    }
}
