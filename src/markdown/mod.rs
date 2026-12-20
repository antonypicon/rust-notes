//! Modelo de documento para la vista previa, sin egui.
//!
//! Convierte Markdown (CommonMark + GFM: tablas, tachado, listas de tareas,
//! notas al pie, avisos `> [!NOTE]`; más matemáticas `$…$`, wikilinks
//! `[[…]]` y front matter YAML) en una lista de [`Block`]s que el
//! renderizador de la UI pinta. El análisis lo hace `pulldown-cmark`; el
//! resaltado del editor usa su propio analizador por líneas (ver
//! `editor::syntax`), porque necesita ser incremental.

use crate::core::analysis::markdown_options;
use crate::core::tags::find_tag;
use crate::core::text::LineIndex;
use std::ops::Range;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, Parser, Tag, TagEnd,
};

/// Documento analizado.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Markdown {
    pub blocks: Vec<Block>,
    /// Medidas de cada bloque de primer nivel para estimar su altura sin
    /// recorrerlo (calculadas junto con el análisis, en segundo plano).
    pub sizes: Vec<SizeHint>,
}

/// Contenido de un bloque, en las unidades que usa la estimación de altura.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SizeHint {
    /// Bytes de texto proporcional (párrafos, títulos, celdas…).
    pub text: usize,
    /// Párrafos o elementos: cada uno empieza una fila nueva.
    pub paragraphs: usize,
    /// Líneas de texto monoespaciado (código, matemáticas, HTML).
    pub mono_lines: usize,
    pub images: usize,
}

impl SizeHint {
    fn add(&mut self, other: SizeHint) {
        self.text += other.text;
        self.paragraphs += other.paragraphs;
        self.mono_lines += other.mono_lines;
        self.images += other.images;
    }
}

impl Block {
    pub fn size_hint(&self) -> SizeHint {
        let prose = |inlines: &[Inline]| SizeHint {
            text: Inline::text_len(inlines),
            paragraphs: 1,
            images: inlines
                .iter()
                .filter(|i| matches!(i, Inline::Image { .. }))
                .count(),
            ..SizeHint::default()
        };
        let mono = |text: &str| SizeHint {
            mono_lines: text.lines().count().max(1) + 1,
            ..SizeHint::default()
        };
        let mut hint = SizeHint::default();
        match self {
            Block::Heading { content, .. } => hint = prose(content),
            Block::Paragraph(inlines) => hint = prose(inlines),
            Block::Quote { blocks, .. } | Block::Footnote { blocks, .. } => {
                blocks.iter().for_each(|b| hint.add(b.size_hint()));
            }
            Block::List { items, .. } => items
                .iter()
                .flat_map(|i| &i.blocks)
                .for_each(|b| hint.add(b.size_hint())),
            Block::Code { code: text, .. }
            | Block::Math(text)
            | Block::Html(text)
            | Block::FrontMatter(text) => hint = mono(text),
            Block::Table(t) => {
                for row in std::iter::once(&t.head).chain(&t.rows) {
                    hint.paragraphs += 1;
                    hint.text += row.iter().map(|c| Inline::text_len(c)).max().unwrap_or(0);
                }
            }
            Block::Rule => hint.paragraphs = 1,
        }
        hint
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Quote {
        callout: Option<Callout>,
        blocks: Vec<Block>,
    },
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Code {
        lang: String,
        code: String,
    },
    Math(String),
    Table(Table),
    Rule,
    /// HTML de bloque: se muestra como texto (no se interpreta).
    Html(String),
    FrontMatter(String),
    Footnote {
        label: String,
        blocks: Vec<Block>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callout {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl Callout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "Nota",
            Self::Tip => "Consejo",
            Self::Important => "Importante",
            Self::Warning => "Advertencia",
            Self::Caution => "Precaución",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// Casilla de tarea: (marcada, línea del texto fuente).
    pub task: Option<Task>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Task {
    pub checked: bool,
    /// Línea (desde 0) del elemento en el texto fuente.
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub align: Vec<Align>,
    pub head: Vec<Vec<Inline>>,
    pub rows: Vec<Vec<Vec<Inline>>>,
}

/// Estilo de un fragmento de texto (combinables).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub code: bool,
    pub math: bool,
    /// Referencias a notas al pie y HTML en línea: texto secundario.
    pub muted: bool,
    /// `==resaltado==` (extensión habitual, no está en CommonMark).
    pub highlight: bool,
    /// `#etiqueta`.
    pub tag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Destino tal como aparece (URL, ruta relativa o nombre de wikilink).
    pub target: String,
    pub wiki: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text {
        text: String,
        style: InlineStyle,
        link: Option<Link>,
    },
    Image {
        src: String,
        alt: String,
        wiki: bool,
    },
    /// Salto de línea duro.
    Break,
}

impl Inline {
    /// Longitud aproximada del texto en bytes (O(fragmentos)), para estimar
    /// alturas sin recorrer el texto.
    pub fn text_len(inlines: &[Inline]) -> usize {
        inlines
            .iter()
            .map(|i| match i {
                Inline::Text { text, .. } => text.len(),
                Inline::Image { alt, .. } => alt.len(),
                Inline::Break => 1,
            })
            .sum()
    }

    /// Texto plano (para pruebas, búsquedas y texto alternativo).
    pub fn plain(inlines: &[Inline]) -> String {
        inlines
            .iter()
            .map(|i| match i {
                Inline::Text { text, .. } => text.as_str(),
                Inline::Image { alt, .. } => alt.as_str(),
                Inline::Break => "\n",
            })
            .collect()
    }
}

/// Analiza `text`. Coste lineal; para documentos grandes se llama desde un
/// hilo de fondo.
pub fn parse(text: &str) -> Markdown {
    let lines = LineIndex::new(text);
    let mut b = Builder::default();
    for (event, range) in Parser::new_ext(text, markdown_options()).into_offset_iter() {
        b.event(event, range, &lines);
    }
    let mut markdown = b.finish();
    markdown.sizes = markdown.blocks.iter().map(Block::size_hint).collect();
    markdown
}

/// Contenedor de bloques abierto.
enum Container {
    Root,
    Quote(Option<Callout>),
    List(Option<u64>, Vec<ListItem>),
    Item(Option<Task>, usize),
    Footnote(String),
}

/// Bloque hoja en construcción que recoge texto literal.
enum Leaf {
    Code(String),
    Html,
    FrontMatter,
}

/// Construye bloques a partir de los eventos (máquina de pila).
#[derive(Default)]
struct Builder {
    /// (contenedor, bloques que contiene).
    stack: Vec<(Container, Vec<Block>)>,
    /// Fragmentos en línea del párrafo, título o celda en curso.
    inline: Option<Vec<Inline>>,
    style: InlineStyle,
    links: Vec<Link>,
    /// Imagen abierta: (src, wiki, texto alternativo acumulado).
    image: Option<(String, bool, String)>,
    leaf: Option<(Leaf, String)>,
    heading: Option<u8>,
    table: Option<Table>,
    row: Vec<Vec<Inline>>,
    in_head: bool,
}

impl Builder {
    fn blocks(&mut self) -> &mut Vec<Block> {
        if self.stack.is_empty() {
            self.stack.push((Container::Root, Vec::new()));
        }
        let last = self.stack.len() - 1;
        &mut self.stack[last].1
    }

    fn push_block(&mut self, block: Block) {
        self.flush_loose_inline();
        self.blocks().push(block);
    }

    /// Texto suelto en un elemento de lista compacta (sin párrafo).
    fn flush_loose_inline(&mut self) {
        if self.heading.is_none()
            && self.table.is_none()
            && let Some(inline) = self.inline.take()
            && !inline.is_empty()
        {
            self.blocks().push(Block::Paragraph(inline));
        }
    }

    fn push_inline(&mut self, item: Inline) {
        self.inline.get_or_insert_with(Vec::new).push(item);
    }

    fn push_text(&mut self, text: &str, extra: impl FnOnce(&mut InlineStyle)) {
        if let Some((_, _, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let mut style = self.style;
        extra(&mut style);
        let link = self.links.last().cloned();
        // Fusionar con el fragmento anterior si tiene el mismo aspecto.
        if let Some(Inline::Text {
            text: prev,
            style: s,
            link: l,
        }) = self.inline.as_mut().and_then(|i| i.last_mut())
            && *s == style
            && *l == link
        {
            prev.push_str(text);
            return;
        }
        self.push_inline(Inline::Text {
            text: text.to_owned(),
            style,
            link,
        });
    }

    /// Texto normal: reconoce `==resaltado==` y `#etiquetas`, que
    /// pulldown-cmark no interpreta. El resaltado debe abrirse y cerrarse
    /// dentro del mismo fragmento de texto.
    fn text_with_extensions(&mut self, text: &str) {
        let mut rest = text;
        while !rest.is_empty() {
            let highlight = rest.find("==").and_then(|open| {
                let close = rest[open + 2..].find("==")? + open + 2;
                (close > open + 2).then_some((open, close))
            });
            let tag = find_tag(rest);
            match (highlight, tag) {
                (Some((open, close)), t) if t.is_none_or(|(at, _)| open < at) => {
                    self.push_text(&rest[..open], |_| {});
                    self.push_text(&rest[open + 2..close], |s| s.highlight = true);
                    rest = &rest[close + 2..];
                }
                (_, Some((at, len))) => {
                    self.push_text(&rest[..at], |_| {});
                    self.push_text(&rest[at..at + len], |s| s.tag = true);
                    rest = &rest[at + len..];
                }
                _ => {
                    self.push_text(rest, |_| {});
                    rest = "";
                }
            }
        }
    }

    fn open(&mut self, container: Container) {
        self.flush_loose_inline();
        self.stack.push((container, Vec::new()));
    }

    fn close(&mut self) {
        self.flush_loose_inline();
        let Some((container, blocks)) = self.stack.pop() else {
            return;
        };
        match container {
            Container::Root => self.stack.push((Container::Root, blocks)),
            Container::Quote(callout) => self.blocks().push(Block::Quote { callout, blocks }),
            Container::List(start, items) => self.blocks().push(Block::List { start, items }),
            Container::Item(task, _) => {
                if let Some((Container::List(_, items), _)) = self.stack.last_mut() {
                    items.push(ListItem { task, blocks });
                }
            }
            Container::Footnote(label) => self.blocks().push(Block::Footnote { label, blocks }),
        }
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>, lines: &LineIndex) {
        if let Some((leaf, text)) = &mut self.leaf {
            match event {
                Event::Text(t) | Event::Html(t) => {
                    text.push_str(&t);
                    return;
                }
                Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::MetadataBlock(_)) => {
                    let text = std::mem::take(text);
                    let block = match leaf {
                        Leaf::Code(lang) => Block::Code {
                            lang: std::mem::take(lang),
                            code: text,
                        },
                        Leaf::Html => Block::Html(text),
                        Leaf::FrontMatter => Block::FrontMatter(text),
                    };
                    self.leaf = None;
                    self.push_block(block);
                    return;
                }
                _ => {}
            }
        }
        match event {
            Event::Start(tag) => self.start(tag, range, lines),
            Event::End(tag) => self.end(tag),
            Event::Text(t) if self.links.is_empty() && self.image.is_none() => {
                self.text_with_extensions(&t)
            }
            Event::Text(t) => self.push_text(&t, |_| {}),
            Event::Code(t) => self.push_text(&t, |s| s.code = true),
            Event::InlineMath(t) => self.push_text(&t, |s| s.math = true),
            Event::DisplayMath(t) => {
                if self.table.is_some() || self.heading.is_some() {
                    self.push_text(&t, |s| s.math = true);
                } else {
                    // Bloque propio: corta el párrafo en curso.
                    let before = self.inline.take();
                    if let Some(before) = before.filter(|b| !b.is_empty()) {
                        self.blocks().push(Block::Paragraph(before));
                    }
                    self.blocks().push(Block::Math(t.trim().to_owned()));
                    self.inline = Some(Vec::new());
                }
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                if t.trim().eq_ignore_ascii_case("<br>") || t.trim().eq_ignore_ascii_case("<br/>") {
                    self.push_inline(Inline::Break);
                } else {
                    self.push_text(&t, |s| s.muted = true);
                }
            }
            Event::FootnoteReference(label) => {
                self.push_text(&format!("[{label}]"), |s| s.muted = true);
            }
            Event::SoftBreak => self.push_text(" ", |_| {}),
            Event::HardBreak => self.push_inline(Inline::Break),
            Event::Rule => self.push_block(Block::Rule),
            Event::TaskListMarker(checked) => {
                if let Some((Container::Item(task, line), _)) = self.stack.last_mut() {
                    *task = Some(Task {
                        checked,
                        line: *line,
                    });
                }
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>, lines: &LineIndex) {
        match tag {
            Tag::Paragraph => {
                self.flush_loose_inline();
                self.inline = Some(Vec::new());
            }
            Tag::Heading { level, .. } => {
                self.flush_loose_inline();
                self.heading = Some(heading_level(level));
                self.inline = Some(Vec::new());
            }
            Tag::BlockQuote(kind) => self.open(Container::Quote(kind.map(callout))),
            Tag::CodeBlock(kind) => {
                self.flush_loose_inline();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.leaf = Some((Leaf::Code(lang), String::new()));
            }
            Tag::HtmlBlock => {
                self.flush_loose_inline();
                self.leaf = Some((Leaf::Html, String::new()));
            }
            Tag::MetadataBlock(_) => self.leaf = Some((Leaf::FrontMatter, String::new())),
            Tag::List(start) => self.open(Container::List(start, Vec::new())),
            Tag::Item => self.open(Container::Item(None, lines.line_of(range.start))),
            Tag::FootnoteDefinition(label) => self.open(Container::Footnote(label.to_string())),
            Tag::Table(align) => {
                self.flush_loose_inline();
                self.table = Some(Table {
                    align: align.into_iter().map(alignment).collect(),
                    head: Vec::new(),
                    rows: Vec::new(),
                });
            }
            Tag::TableHead => {
                self.in_head = true;
                self.row.clear();
            }
            Tag::TableRow => self.row.clear(),
            Tag::TableCell => self.inline = Some(Vec::new()),
            Tag::Emphasis => self.style.emphasis = true,
            Tag::Strong => self.style.strong = true,
            Tag::Strikethrough => self.style.strike = true,
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => self.links.push(Link {
                target: dest_url.to_string(),
                wiki: matches!(link_type, LinkType::WikiLink { .. }),
            }),
            Tag::Image {
                link_type,
                dest_url,
                ..
            } => {
                self.image = Some((
                    dest_url.to_string(),
                    matches!(link_type, LinkType::WikiLink { .. }),
                    String::new(),
                ));
            }
            // Listas de definiciones, superíndices y subíndices no están
            // activados en las opciones.
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                if let Some(inline) = self.inline.take().filter(|i| !i.is_empty()) {
                    self.blocks().push(Block::Paragraph(inline));
                }
            }
            TagEnd::Heading(_) => {
                let content = self.inline.take().unwrap_or_default();
                if let Some(level) = self.heading.take() {
                    self.blocks().push(Block::Heading { level, content });
                }
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::FootnoteDefinition => {
                self.close()
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.blocks().push(Block::Table(table));
                }
            }
            TagEnd::TableHead => {
                self.in_head = false;
                if let Some(table) = &mut self.table {
                    table.head = std::mem::take(&mut self.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    table.rows.push(std::mem::take(&mut self.row));
                }
            }
            TagEnd::TableCell => {
                let cell = self.inline.take().unwrap_or_default();
                self.row.push(cell);
            }
            TagEnd::Emphasis => self.style.emphasis = false,
            TagEnd::Strong => self.style.strong = false,
            TagEnd::Strikethrough => self.style.strike = false,
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => {
                if let Some((src, wiki, alt)) = self.image.take() {
                    self.push_inline(Inline::Image { src, alt, wiki });
                }
            }
            TagEnd::CodeBlock
            | TagEnd::HtmlBlock
            | TagEnd::MetadataBlock(_)
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Superscript
            | TagEnd::Subscript => {}
        }
    }

    fn finish(mut self) -> Markdown {
        while self.stack.len() > 1 {
            self.close();
        }
        self.flush_loose_inline();
        Markdown {
            blocks: self.stack.pop().map(|(_, b)| b).unwrap_or_default(),
            sizes: Vec::new(),
        }
    }
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn callout(kind: BlockQuoteKind) -> Callout {
    match kind {
        BlockQuoteKind::Note => Callout::Note,
        BlockQuoteKind::Tip => Callout::Tip,
        BlockQuoteKind::Important => Callout::Important,
        BlockQuoteKind::Warning => Callout::Warning,
        BlockQuoteKind::Caution => Callout::Caution,
    }
}

fn alignment(a: Alignment) -> Align {
    match a {
        Alignment::None => Align::None,
        Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Inline {
        Inline::Text {
            text: s.into(),
            style: InlineStyle::default(),
            link: None,
        }
    }

    #[test]
    fn headings_paragraphs_and_styles() {
        let md = parse("# Título\n\nHola **fuerte** y *suave*\notra línea\n\n---\n");
        assert_eq!(md.blocks.len(), 3);
        assert_eq!(
            md.blocks[0],
            Block::Heading {
                level: 1,
                content: vec![text("Título")]
            }
        );
        let Block::Paragraph(p) = &md.blocks[1] else {
            panic!("párrafo")
        };
        assert_eq!(Inline::plain(p), "Hola fuerte y suave otra línea");
        assert!(matches!(&p[1], Inline::Text { style, .. } if style.strong));
        assert!(matches!(&p[3], Inline::Text { style, .. } if style.emphasis));
        assert_eq!(md.blocks[2], Block::Rule);
    }

    #[test]
    fn lists_tasks_and_nesting() {
        let src = "Intro\n\n- uno\n- [x] hecha\n  - [ ] anidada\n\n3. tres\n4. cuatro\n";
        let md = parse(src);
        let Block::List { start: None, items } = &md.blocks[1] else {
            panic!("lista: {:?}", md.blocks)
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task, None);
        assert_eq!(
            items[1].task,
            Some(Task {
                checked: true,
                line: 3
            })
        );
        let Block::List { items: inner, .. } = &items[1].blocks[1] else {
            panic!("anidada: {:?}", items[1].blocks)
        };
        assert_eq!(
            inner[0].task,
            Some(Task {
                checked: false,
                line: 4
            })
        );
        assert!(matches!(&md.blocks[2], Block::List { start: Some(3), items } if items.len() == 2));
    }

    #[test]
    fn code_math_tables_and_front_matter() {
        let src = "---\ntitle: x\n---\n\n```rust\nfn a() {}\n```\n\n$$\nx^2\n$$\n\n| a | b |\n|:-|-:|\n| 1 | `2` |\n";
        let md = parse(src);
        assert_eq!(md.blocks[0], Block::FrontMatter("title: x\n".into()));
        assert_eq!(
            md.blocks[1],
            Block::Code {
                lang: "rust".into(),
                code: "fn a() {}\n".into()
            }
        );
        assert_eq!(md.blocks[2], Block::Math("x^2".into()));
        let Block::Table(t) = &md.blocks[3] else {
            panic!("tabla: {:?}", md.blocks)
        };
        assert_eq!(t.align, [Align::Left, Align::Right]);
        assert_eq!(t.head.len(), 2);
        assert_eq!(Inline::plain(&t.rows[0][1]), "2");
    }

    #[test]
    fn links_images_wikilinks_and_callouts() {
        let md = parse(
            "[web](https://x.org) [[Otra nota|alias]] ![logo](img/a.png) ![[b.png]]\n\n> [!WARNING]\n> Cuidado $x$\n",
        );
        let Block::Paragraph(p) = &md.blocks[0] else {
            panic!()
        };
        let links: Vec<_> = p
            .iter()
            .filter_map(|i| match i {
                Inline::Text {
                    link: Some(l),
                    text,
                    ..
                } => Some((text.as_str(), l.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            links[0],
            (
                "web",
                Link {
                    target: "https://x.org".into(),
                    wiki: false
                }
            )
        );
        assert_eq!(
            links[1],
            (
                "alias",
                Link {
                    target: "Otra nota".into(),
                    wiki: true
                }
            )
        );
        let images: Vec<_> = p
            .iter()
            .filter_map(|i| match i {
                Inline::Image { src, alt, wiki } => Some((src.as_str(), alt.as_str(), *wiki)),
                _ => None,
            })
            .collect();
        assert_eq!(
            images,
            [("img/a.png", "logo", false), ("b.png", "b.png", true)]
        );
        let Block::Quote { callout, blocks } = &md.blocks[1] else {
            panic!("{:?}", md.blocks)
        };
        assert_eq!(*callout, Some(Callout::Warning));
        let Block::Paragraph(q) = &blocks[0] else {
            panic!()
        };
        assert!(matches!(&q[1], Inline::Text { style, text, .. } if style.math && text == "x"));
    }

    #[test]
    fn highlights_and_tags() {
        let md = parse("Un ==resaltado== y #etiqueta/sub, no #1 ni a#b. `#no`");
        let Block::Paragraph(p) = &md.blocks[0] else {
            panic!()
        };
        let styled: Vec<_> = p
            .iter()
            .filter_map(|i| match i {
                Inline::Text { text, style, .. } if style.highlight || style.tag => {
                    Some((text.as_str(), style.highlight))
                }
                _ => None,
            })
            .collect();
        assert_eq!(styled, [("resaltado", true), ("#etiqueta/sub", false)]);
        assert_eq!(
            Inline::plain(p),
            "Un resaltado y #etiqueta/sub, no #1 ni a#b. #no"
        );
    }

    #[test]
    fn footnotes_and_unclosed_constructs() {
        let md = parse("Texto[^1]\n\n[^1]: La nota.\n\n> cita sin cerrar\n- y lista");
        assert!(
            md.blocks
                .iter()
                .any(|b| matches!(b, Block::Footnote { label, .. } if label == "1"))
        );
        assert!(!md.blocks.is_empty());
        assert_eq!(parse(""), Markdown::default());
    }
}
