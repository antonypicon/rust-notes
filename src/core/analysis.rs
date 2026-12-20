//! Análisis de conocimiento de una nota: enlaces, etiquetas, encabezados y
//! propiedades. Es la base del índice (backlinks, etiquetas), del panel
//! derecho (tabla de contenidos, propiedades) y de la actualización de
//! enlaces al renombrar, así que guarda la posición exacta de cada destino.
//!
//! Usa el mismo analizador CommonMark que la vista previa
//! ([`markdown_options`]), de modo que lo que está dentro de un bloque de
//! código nunca cuenta como enlace ni etiqueta.

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

use super::frontmatter::{self, FrontMatter};
use super::links::is_external;
use super::tags::tags_in;
use super::text::LineIndex;

/// Opciones de CommonMark compartidas por el análisis y la vista previa.
pub fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
        | Options::ENABLE_WIKILINKS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkKind {
    /// `[[Nota]]`, `[[Nota#Sección|texto]]`, `![[imagen.png]]`.
    Wiki,
    /// `[texto](ruta/relativa.md)`, `![](imagen.png)`.
    Markdown,
}

/// Enlace interno encontrado en una nota.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRef {
    pub kind: LinkKind,
    /// Nombre o ruta tal como está escrito, sin `#sección` ni `|alias`.
    pub target: String,
    pub heading: Option<String>,
    /// Incrustación (`![[...]]`, `![](...)`).
    pub embed: bool,
    /// Línea (desde 0) donde empieza el enlace.
    pub line: usize,
    /// Bytes de `target` en el texto, si se puede reescribir en su sitio
    /// (los enlaces de referencia `[x][ref]` no).
    pub range: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
    /// Fuera de citas y listas (bloque de primer nivel de la vista previa).
    pub top_level: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteAnalysis {
    pub frontmatter: Option<FrontMatter>,
    pub links: Vec<LinkRef>,
    /// Etiquetas sin `#`, en orden de aparición y sin repetir (sin
    /// distinguir mayúsculas): primero las del frontmatter.
    pub tags: Vec<String>,
    pub headings: Vec<Heading>,
}

impl NoteAnalysis {
    /// Título: la propiedad `title` o, si no, el primer encabezado de nivel 1.
    pub fn title(&self) -> Option<&str> {
        self.frontmatter
            .as_ref()
            .and_then(FrontMatter::title)
            .or_else(|| {
                self.headings
                    .iter()
                    .find(|h| h.level == 1)
                    .map(|h| h.text.as_str())
            })
    }
}

/// Analiza una nota. Coste lineal; para notas grandes se llama en segundo plano.
pub fn analyze(text: &str) -> NoteAnalysis {
    let lines = LineIndex::new(text);
    let frontmatter = frontmatter::parse(text);
    let mut tags = Tags::default();
    if let Some(fm) = &frontmatter {
        for tag in fm.tags() {
            tags.add(tag);
        }
    }
    let mut links = Vec::new();
    let mut headings = Vec::new();
    // Encabezado en construcción: (nivel, texto, línea, primer nivel).
    let mut heading: Option<(u8, String, usize, bool)> = None;
    let mut depth = 0usize;
    let mut in_link = 0usize;
    // Dentro de un bloque de código o de metadatos: texto literal.
    let mut verbatim = false;
    // Texto contiguo pendiente: pulldown-cmark lo trocea en varios eventos.
    let mut pending = String::new();

    for (event, range) in Parser::new_ext(text, markdown_options()).into_offset_iter() {
        if !matches!(event, Event::Text(_)) && !pending.is_empty() {
            tags.extend_from(&pending);
            pending.clear();
        }
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item | Tag::FootnoteDefinition(_)) => depth += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item | TagEnd::FootnoteDefinition) => {
                depth = depth.saturating_sub(1);
            }
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some((
                    level as u8,
                    String::new(),
                    lines.line_of(range.start),
                    depth == 0,
                ));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text, line, top_level)) = heading.take() {
                    headings.push(Heading {
                        level,
                        text: text.trim().to_owned(),
                        line,
                        top_level,
                    });
                }
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            })
            | Event::Start(Tag::Image {
                link_type,
                dest_url,
                ..
            }) => {
                in_link += 1;
                let embed = text[range.clone()].starts_with('!');
                let line = lines.line_of(range.start);
                if let Some(link) = link_ref(text, range, link_type, &dest_url, embed, line) {
                    links.push(link);
                }
            }
            Event::End(TagEnd::Link | TagEnd::Image) => in_link = in_link.saturating_sub(1),
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_)) => verbatim = true,
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => verbatim = false,
            Event::Text(_) if verbatim => {}
            Event::Text(t) => {
                if let Some((_, h, ..)) = &mut heading {
                    h.push_str(&t);
                }
                if in_link == 0 {
                    pending.push_str(&t);
                }
            }
            Event::Code(t) => {
                if let Some((_, h, ..)) = &mut heading {
                    h.push_str(&t);
                }
            }
            _ => {}
        }
    }
    tags.extend_from(&pending);

    NoteAnalysis {
        frontmatter,
        links,
        tags: tags.list,
        headings,
    }
}

/// Etiquetas sin repetir (sin distinguir mayúsculas), en orden.
#[derive(Default)]
struct Tags {
    list: Vec<String>,
    seen: std::collections::HashSet<String>,
}

impl Tags {
    fn add(&mut self, tag: &str) {
        if self.seen.insert(super::tags::tag_key(tag)) {
            self.list.push(tag.to_owned());
        }
    }

    fn extend_from(&mut self, text: &str) {
        for tag in tags_in(text) {
            self.add(tag);
        }
    }
}

fn link_ref(
    text: &str,
    range: Range<usize>,
    link_type: LinkType,
    dest: &str,
    embed: bool,
    line: usize,
) -> Option<LinkRef> {
    match link_type {
        LinkType::WikiLink { .. } => wiki_link(text, range, embed, line),
        LinkType::Inline => {
            let at = inline_destination(&text[range.clone()], dest)
                .map(|r| (range.start + r.start)..(range.start + r.end));
            markdown_link(dest, embed, line, at)
        }
        LinkType::Reference
        | LinkType::ReferenceUnknown
        | LinkType::Collapsed
        | LinkType::CollapsedUnknown
        | LinkType::Shortcut
        | LinkType::ShortcutUnknown => markdown_link(dest, embed, line, None),
        LinkType::Autolink | LinkType::Email => None,
    }
}

/// `[[nombre#sección|alias]]`: localiza `nombre` en el texto original.
fn wiki_link(text: &str, range: Range<usize>, embed: bool, line: usize) -> Option<LinkRef> {
    let source = &text[range.clone()];
    let open = source.find("[[")? + 2;
    let close = source.rfind("]]")?;
    let inner = source.get(open..close)?;
    let target_part = inner.split('|').next().unwrap_or(inner);
    let (name, heading) = match target_part.split_once('#') {
        Some((name, heading)) => (name, Some(heading.trim().to_owned())),
        None => (target_part, None),
    };
    let lead = name.len() - name.trim_start().len();
    let name_trim = name.trim();
    if name_trim.is_empty() {
        // `[[#Sección]]`: enlace dentro de la propia nota.
        return None;
    }
    let start = range.start + open + lead;
    Some(LinkRef {
        kind: LinkKind::Wiki,
        target: name_trim.to_owned(),
        heading: heading.filter(|h| !h.is_empty()),
        embed,
        line,
        range: Some(start..start + name_trim.len()),
    })
}

fn markdown_link(
    dest: &str,
    embed: bool,
    line: usize,
    at: Option<Range<usize>>,
) -> Option<LinkRef> {
    if dest.is_empty() || dest.starts_with('#') || is_external(dest) {
        return None;
    }
    let path_len = dest.find(['#', '?']).unwrap_or(dest.len());
    let heading = dest
        .get(path_len + 1..)
        .filter(|_| dest[path_len..].starts_with('#'))
        .map(str::to_owned);
    Some(LinkRef {
        kind: LinkKind::Markdown,
        target: dest[..path_len].to_owned(),
        heading,
        embed,
        line,
        range: at.map(|r| r.start..r.start + path_len),
    })
}

/// Posición (relativa a `source`) del destino de un enlace en línea
/// `[texto](destino "título")`, solo si está escrito literalmente (sin
/// escapes), para poder sustituirlo con seguridad.
fn inline_destination(source: &str, dest: &str) -> Option<Range<usize>> {
    let open = source.rfind("](")? + 2;
    let rest = &source[open..];
    let lead = rest.len() - rest.trim_start().len();
    let mut start = open + lead;
    if source[start..].starts_with('<') {
        start += 1;
    }
    source[start..]
        .starts_with(dest)
        .then(|| start..start + dest.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "\
---
title: Mi nota
tags: [proyecto]
---
# Intro #Rust

Ver [[Otra nota]], [[Carpeta/Nota#Sección|alias]] y ![[foto.png]].
Un [enlace](../Docs/Guía%20uno.md#parte) y <https://x.org>, [web](https://y.org).
También [ref][r] y #rust otra vez, #ideas/activas.

> ## Citado
> [[En cita]]

```rust
[[no es enlace]] #noetiqueta
```

`[[tampoco]]` y [#no-en-enlace](a.md)

[r]: Referencia.md
";

    #[test]
    fn finds_links_with_ranges() {
        let a = analyze(NOTE);
        let targets: Vec<_> = a.links.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(
            targets,
            [
                "Otra nota",
                "Carpeta/Nota",
                "foto.png",
                "../Docs/Guía%20uno.md",
                "Referencia.md",
                "En cita",
                "a.md"
            ]
        );
        for link in &a.links {
            if let Some(r) = &link.range {
                assert_eq!(&NOTE[r.clone()], link.target, "{link:?}");
            }
        }
        let wiki = &a.links[1];
        assert_eq!(wiki.heading.as_deref(), Some("Sección"));
        assert_eq!(wiki.line, 6);
        assert!(a.links[2].embed);
        assert_eq!(a.links[3].heading.as_deref(), Some("parte"));
        assert_eq!(a.links[4].range, None, "las referencias no se reescriben");
    }

    #[test]
    fn tags_headings_and_title() {
        let a = analyze(NOTE);
        assert_eq!(a.tags, ["proyecto", "Rust", "ideas/activas"]);
        let heads: Vec<_> = a
            .headings
            .iter()
            .map(|h| (h.level, h.text.as_str(), h.line, h.top_level))
            .collect();
        assert_eq!(
            heads,
            [(1, "Intro #Rust", 4, true), (2, "Citado", 10, false)]
        );
        assert_eq!(a.title(), Some("Mi nota"));
        assert_eq!(analyze("# Hola\n").title(), Some("Hola"));
        assert_eq!(analyze("texto").title(), None);
    }

    #[test]
    fn self_links_and_spacing() {
        let a = analyze("[[#Arriba]] [[ Nota  |x]] [x](#ancla)");
        assert_eq!(a.links.len(), 1);
        let r = a.links[0].range.clone().unwrap();
        assert_eq!(&"[[#Arriba]] [[ Nota  |x]] [x](#ancla)"[r], "Nota");
    }
}
