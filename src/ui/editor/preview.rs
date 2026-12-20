//! Vista previa: pinta el [`Markdown`] analizado de un documento.
//!
//! Virtualizada por bloques de primer nivel: solo se construyen los que
//! están a la vista. La altura de los demás se estima y se corrige al
//! mostrarlos (igual que las líneas del editor, ver [`HeightIndex`]).
//!
//! Interacción: los enlaces abren notas o URLs ([`Action::OpenLink`]), las
//! casillas de tarea modifican el texto ([`Action::ToggleTaskInPreview`]) y
//! las imágenes que faltan se piden con [`Action::LoadImage`].

use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Rect, RichText,
    Sense, Stroke, Ui, UiBuilder, Vec2, text::LayoutJob, vec2,
};

use super::style::{Metrics, text_format};
use super::{DocContext, TEXT_COLUMN};
use crate::commands::Action;
use crate::core::VaultPath;
use crate::core::analysis::LinkKind;
use crate::core::links::{self, Resolution};
use crate::editor::Style;
use crate::markdown::{
    Align as CellAlign, Block, Callout, Inline, InlineStyle, Link, ListItem, Markdown, SizeHint,
    Table,
};
use crate::ui::Actions;
use crate::ui::image_cache::ImageEntry;
use crate::ui::theme::Palette;
use crate::ui::virtual_list::HeightIndex;
use crate::workspace::{DocId, Document};

const PAD_TOP: f32 = 24.0;
/// Separación vertical entre bloques de primer nivel.
const BLOCK_GAP: f32 = 12.0;

/// Alturas de los bloques del último documento mostrado.
#[derive(Default)]
pub struct PreviewState {
    heights: HeightIndex,
    /// (documento analizado, ancho) con el que se calcularon las alturas.
    key: Option<(usize, u32, u32)>,
    /// Encabezado de primer nivel al que desplazarse (tabla de contenidos).
    pub(super) reveal: Option<Option<usize>>,
}

/// Datos compartidos por todos los bloques de un frame.
struct Ctx<'a> {
    p: &'a Palette,
    m: Metrics,
    doc: DocId,
    path: &'a VaultPath,
    version: u64,
    context: &'a DocContext<'a>,
}

pub fn show(
    ui: &mut Ui,
    p: &Palette,
    doc: &Document,
    context: &DocContext<'_>,
    state: &mut PreviewState,
    actions: &mut Actions,
) {
    let Some((version, markdown)) = doc.preview() else {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| ui.spinner());
        return;
    };
    let markdown: Arc<Markdown> = Arc::clone(markdown);
    let m = Metrics::measure(ui.ctx(), p.typography.editor_size);
    let available = ui.available_width();
    let width = (available - 56.0).clamp(160.0, TEXT_COLUMN);
    let margin = ((available - width) / 2.0).max(8.0);

    let key = (
        Arc::as_ptr(&markdown) as usize,
        width.to_bits(),
        m.body.to_bits(),
    );
    if state.key != Some(key) {
        state.heights.reset(
            markdown
                .sizes
                .iter()
                .map(|s| estimate(s, &m, width) + BLOCK_GAP),
        );
        state.key = Some(key);
    }
    let cx = Ctx {
        p,
        m,
        doc: doc.id,
        path: &doc.path,
        version,
        context,
    };

    egui::ScrollArea::vertical()
        .id_salt(("preview-scroll", doc.id))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min + vec2(margin, PAD_TOP);
            if markdown.blocks.is_empty() {
                ui.put(
                    Rect::from_min_size(origin, vec2(width, m.row_height)),
                    egui::Label::new(RichText::new("Nota vacía").color(p.text_faint)),
                );
                return;
            }
            if let Some(target) = state.reveal.take() {
                let block = target.and_then(|n| {
                    markdown
                        .blocks
                        .iter()
                        .enumerate()
                        .filter(|(_, b)| matches!(b, Block::Heading { .. }))
                        .nth(n)
                        .map(|(i, _)| i)
                });
                let top = block.map_or(0.0, |i| state.heights.top(i));
                ui.scroll_to_rect(
                    Rect::from_min_size(
                        origin + vec2(0.0, top - 8.0),
                        vec2(width, viewport.height()),
                    ),
                    Some(Align::TOP),
                );
            }
            let first = state.heights.index_at((viewport.min.y - PAD_TOP).max(0.0));
            let mut changed = false;
            for i in first..markdown.blocks.len() {
                let top = state.heights.top(i);
                if top + PAD_TOP > viewport.max.y {
                    break;
                }
                let rect = Rect::from_min_size(origin + vec2(0.0, top), vec2(width, f32::INFINITY));
                let mut child = ui.new_child(
                    UiBuilder::new()
                        .max_rect(rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                child.set_width(width);
                block(&mut child, &cx, &markdown.blocks[i], actions);
                let height = child.min_rect().height() + BLOCK_GAP;
                if (state.heights.get(i) - height).abs() > 0.5 {
                    state.heights.set(i, height);
                    changed = true;
                }
            }
            if changed {
                ui.ctx().request_repaint();
            }
            let total = PAD_TOP + state.heights.total() + 80.0;
            ui.set_min_size(vec2(ui.max_rect().width(), total));
        });
}

/// Altura aproximada de un bloque aún no medido.
fn estimate(size: &SizeHint, m: &Metrics, width: f32) -> f32 {
    let per_row = (width / m.avg_char_width).max(1.0);
    let rows = (size.text as f32 / per_row)
        .ceil()
        .max(size.paragraphs as f32);
    rows * m.row_height + size.mono_lines as f32 * m.mono * 1.4 + size.images as f32 * 200.0
}

fn block(ui: &mut Ui, cx: &Ctx<'_>, item: &Block, actions: &mut Actions) {
    let p = cx.p;
    match item {
        Block::Heading { level, content } => {
            ui.add_space(if *level <= 2 { 8.0 } else { 4.0 });
            rich_text(ui, cx, true, content, Style::heading(*level), actions);
            if *level <= 2 {
                ui.add_space(4.0);
                let y = ui.min_rect().max.y;
                let x = ui.max_rect().x_range();
                ui.painter().hline(x, y, Stroke::new(1.0, p.border));
                ui.add_space(4.0);
            }
        }
        Block::Paragraph(inlines) => paragraph(ui, cx, inlines, Style::PLAIN, actions),
        Block::Quote { callout, blocks } => quote(ui, cx, *callout, blocks, actions),
        Block::List { start, items } => list(ui, cx, *start, items, actions),
        Block::Code { lang, code } => code_block(ui, cx, lang, code),
        Block::Math(src) => {
            // Sin motor de composición matemática: se muestra la fuente LaTeX
            // con formato propio y centrada.
            Frame::new()
                .fill(p.code_bg)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(src).monospace().size(cx.m.mono).color(p.code));
                    });
                });
        }
        Block::Table(table) => table_block(ui, cx, table, actions),
        Block::Rule => {
            ui.add_space(6.0);
            let y = ui.min_rect().max.y;
            ui.painter()
                .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, p.border));
            ui.add_space(6.0);
        }
        Block::Html(src) => {
            ui.label(
                RichText::new(src.trim_end())
                    .monospace()
                    .size(cx.m.mono)
                    .color(p.text_faint),
            );
        }
        Block::FrontMatter(src) => {
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Propiedades").small().color(p.text_faint));
                    ui.label(
                        RichText::new(src.trim_end())
                            .monospace()
                            .size(cx.m.mono)
                            .color(p.text_muted),
                    );
                });
        }
        Block::Footnote { label, blocks } => {
            ui.horizontal_top(|ui| {
                ui.label(
                    RichText::new(format!("{label}."))
                        .small()
                        .color(p.text_faint),
                );
                ui.vertical(|ui| {
                    for b in blocks {
                        block(ui, cx, b, actions);
                    }
                });
            });
        }
    }
}

fn quote(
    ui: &mut Ui,
    cx: &Ctx<'_>,
    callout: Option<Callout>,
    blocks: &[Block],
    actions: &mut Actions,
) {
    let p = cx.p;
    let color = match callout {
        Some(Callout::Warning | Callout::Caution) => p.danger,
        Some(Callout::Tip) => p.success,
        Some(Callout::Note | Callout::Important) => p.accent,
        None => p.border,
    };
    let fill = if callout.is_some() {
        color.gamma_multiply(0.08)
    } else {
        Color32::TRANSPARENT
    };
    let response = Frame::new()
        .fill(fill)
        .inner_margin(Margin {
            left: 16,
            right: 10,
            top: 6,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(callout) = callout {
                ui.label(RichText::new(callout.label()).strong().color(color));
            }
            for (i, b) in blocks.iter().enumerate() {
                if i > 0 {
                    ui.add_space(6.0);
                }
                block(ui, cx, b, actions);
            }
        })
        .response;
    let r = response.rect;
    ui.painter()
        .vline(r.min.x + 1.5, r.y_range(), Stroke::new(3.0, color));
}

fn list(ui: &mut Ui, cx: &Ctx<'_>, start: Option<u64>, items: &[ListItem], actions: &mut Actions) {
    let p = cx.p;
    for (n, item) in items.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let marker_width = 18.0;
            match (item.task, start) {
                (Some(task), _) => {
                    let mut checked = task.checked;
                    let response = ui.add_sized(
                        vec2(marker_width, cx.m.row_height),
                        egui::Checkbox::without_text(&mut checked),
                    );
                    if response.clicked() {
                        actions.push(Action::ToggleTaskInPreview {
                            doc: cx.doc,
                            line: task.line,
                            version: cx.version,
                        });
                    }
                }
                (None, Some(first)) => {
                    let label = format!("{}.", first + n as u64);
                    ui.add_sized(
                        vec2(marker_width.max(label.len() as f32 * 8.0), cx.m.row_height),
                        egui::Label::new(RichText::new(label).size(cx.m.body).color(p.accent)),
                    );
                }
                (None, None) => {
                    ui.add_sized(
                        vec2(marker_width, cx.m.row_height),
                        egui::Label::new(RichText::new("•").size(cx.m.body).color(p.accent)),
                    );
                }
            }
            ui.vertical(|ui| {
                let done = item.task.is_some_and(|t| t.checked);
                for (i, b) in item.blocks.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(4.0);
                    }
                    match b {
                        // Tareas hechas: texto tachado y atenuado.
                        Block::Paragraph(inlines) if done => {
                            paragraph(ui, cx, inlines, Style::TASK_DONE, actions);
                        }
                        b => block(ui, cx, b, actions),
                    }
                }
            });
        });
    }
}

fn code_block(ui: &mut Ui, cx: &Ctx<'_>, lang: &str, code: &str) {
    let p = cx.p;
    Frame::new()
        .fill(p.code_bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !lang.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.label(RichText::new(lang).small().color(p.text_faint));
                });
            }
            let mut job = LayoutJob::single_section(
                code.trim_end_matches('\n').to_owned(),
                egui::TextFormat::simple(FontId::monospace(cx.m.mono), p.code),
            );
            job.wrap.max_width = ui.available_width();
            ui.label(job);
        });
}

fn table_block(ui: &mut Ui, cx: &Ctx<'_>, table: &Table, actions: &mut Actions) {
    egui::ScrollArea::horizontal()
        .id_salt(ui.next_auto_id())
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new(ui.next_auto_id())
                .striped(true)
                .spacing(vec2(18.0, 8.0))
                .show(ui, |ui| {
                    let cell = |ui: &mut Ui,
                                inlines: &[Inline],
                                align: CellAlign,
                                style: Style,
                                actions: &mut Actions| {
                        let layout = match align {
                            CellAlign::Right => Layout::right_to_left(Align::Center),
                            CellAlign::Center => Layout::top_down(Align::Center),
                            CellAlign::Left | CellAlign::None => {
                                Layout::left_to_right(Align::Center)
                            }
                        };
                        ui.with_layout(layout, |ui| {
                            rich_text(ui, cx, false, inlines, style, actions)
                        });
                    };
                    for (i, head) in table.head.iter().enumerate() {
                        let align = table.align.get(i).copied().unwrap_or(CellAlign::None);
                        cell(ui, head, align, Style::STRONG, actions);
                    }
                    ui.end_row();
                    for row in &table.rows {
                        for (i, inlines) in row.iter().enumerate() {
                            let align = table.align.get(i).copied().unwrap_or(CellAlign::None);
                            cell(ui, inlines, align, Style::PLAIN, actions);
                        }
                        ui.end_row();
                    }
                });
        });
}

/// Párrafo: texto con formato y, entre medias, imágenes como bloques.
fn paragraph(ui: &mut Ui, cx: &Ctx<'_>, inlines: &[Inline], base: Style, actions: &mut Actions) {
    let mut rest = inlines;
    while !rest.is_empty() {
        let split = rest
            .iter()
            .position(|i| matches!(i, Inline::Image { .. }))
            .unwrap_or(rest.len());
        let (text, tail) = rest.split_at(split);
        if text
            .iter()
            .any(|i| !matches!(i, Inline::Text { text, .. } if text.trim().is_empty()))
        {
            rich_text(ui, cx, true, text, base, actions);
        }
        if let Some((Inline::Image { src, alt, wiki }, tail)) = tail.split_first() {
            image(ui, cx, src, alt, *wiki, actions);
            rest = tail;
        } else {
            rest = tail;
        }
    }
}

fn inline_style(style: InlineStyle, link: Option<&Link>) -> Style {
    let mut s = Style::PLAIN;
    for (on, flag) in [
        (style.strong, Style::STRONG),
        (style.emphasis, Style::EMPHASIS),
        (style.strike, Style::STRIKE),
        (style.code, Style::CODE),
        (style.math, Style::MATH),
        (style.muted, Style::FRONT_MATTER),
        (style.highlight, Style::HIGHLIGHT),
        (style.tag, Style::TAG),
    ] {
        if on {
            s |= flag;
        }
    }
    match link {
        Some(l) if l.wiki => s | Style::WIKILINK,
        Some(_) => s | Style::LINK,
        None => s,
    }
}

/// Texto en línea con enlaces pulsables. Sin `wrap` no se parte en filas
/// (celdas de tabla, que se desplazan en horizontal).
fn rich_text(
    ui: &mut Ui,
    cx: &Ctx<'_>,
    wrap: bool,
    inlines: &[Inline],
    base: Style,
    actions: &mut Actions,
) {
    let mut job = LayoutJob::default();
    // (rango de caracteres, enlace)
    let mut links: Vec<(std::ops::Range<usize>, &Link, bool)> = Vec::new();
    let mut chars = 0usize;
    for inline in inlines {
        let (text, style, link) = match inline {
            Inline::Text { text, style, link } => (text.as_str(), *style, link.as_ref()),
            Inline::Break => ("\n", InlineStyle::default(), None),
            Inline::Image { alt, .. } => (alt.as_str(), InlineStyle::default(), None),
        };
        let mut format = text_format(base | inline_style(style, link), cx.p, &cx.m);
        if !(style.code || style.highlight || style.tag) {
            format.background = Color32::TRANSPARENT;
        }
        let broken = link.is_some_and(|l| is_broken(cx, l));
        if broken {
            // Enlace a una nota que no existe: atenuado, como en Obsidian.
            format.color = format.color.gamma_multiply(0.55);
        }
        job.append(text, 0.0, format);
        let n = text.chars().count();
        if let Some(link) = link {
            links.push((chars..chars + n, link, broken));
        }
        chars += n;
    }
    job.wrap.max_width = if wrap {
        ui.available_width()
    } else {
        f32::INFINITY
    };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let sense = if links.is_empty() {
        Sense::hover()
    } else {
        Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(galley.size(), sense);
    let hovered_link = response.hover_pos().and_then(|pos| {
        // El cursor más cercano queda entre dos caracteres: el que está bajo
        // el puntero es el anterior si el puntero queda a su izquierda.
        let local = pos - rect.min;
        let cursor = galley.cursor_from_pos(local);
        let x = galley.pos_from_cursor(cursor).min.x;
        let index = if local.x < x {
            cursor.index.0.saturating_sub(1)
        } else {
            cursor.index.0
        };
        links
            .iter()
            .find(|(range, ..)| range.contains(&index))
            .map(|(_, link, broken)| (*link, *broken))
    });
    if let Some((link, broken)) = hovered_link {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let hint = if broken {
            format!("{} — no existe; clic para crearla", link.target)
        } else {
            link.target.clone()
        };
        response.clone().on_hover_text(hint);
        if response.clicked() {
            actions.push(Action::OpenLink {
                from: cx.doc,
                target: link.target.clone(),
                wiki: link.wiki,
            });
        }
    }
    ui.painter().galley(rect.min, galley, cx.p.text);
}

/// Imagen local del vault. Las remotas no se descargan (privacidad y sin
/// red): se muestra su dirección.
fn image(ui: &mut Ui, cx: &Ctx<'_>, src: &str, alt: &str, wiki: bool, actions: &mut Actions) {
    let p = cx.p;
    let placeholder = |ui: &mut Ui, text: String| {
        Frame::new()
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.label(RichText::new(text).small().color(p.text_muted));
            });
    };
    if !wiki && links::is_external(src) {
        placeholder(ui, format!("Imagen remota no cargada: {src}"));
        return;
    }
    let path = match resolve_image(cx, src, wiki) {
        Some(path) => path,
        None => {
            placeholder(ui, format!("Imagen no encontrada: {src}"));
            return;
        }
    };
    match cx.context.images.get(&path) {
        None => {
            actions.push(Action::LoadImage(path));
            loading_box(ui, p);
        }
        Some(ImageEntry::Loading) => loading_box(ui, p),
        Some(ImageEntry::Failed(err)) => {
            placeholder(ui, format!("No se pudo mostrar {path}: {err}"))
        }
        Some(ImageEntry::Ready { texture, size }) => {
            let max = ui.available_width();
            let scale = (max / size.x).min(1.0);
            let response = ui.add(
                egui::Image::new((texture.id(), *size * scale))
                    .corner_radius(CornerRadius::same(4)),
            );
            if !alt.is_empty() && alt != src {
                response.on_hover_text(alt);
            }
        }
    }
}

fn loading_box(ui: &mut Ui, p: &Palette) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().min(320.0), 120.0), Sense::hover());
    ui.painter().rect_filled(rect, 6.0, p.surface);
    let spinner = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
    ui.put(spinner, egui::Spinner::new());
}

fn resolve_image(cx: &Ctx<'_>, src: &str, wiki: bool) -> Option<VaultPath> {
    let resolver = cx.context.resolver?;
    if wiki {
        let (name, _) = links::split_wikilink(src);
        return resolver.resolve_name(cx.path, name).best().cloned();
    }
    resolver
        .resolve(cx.path, LinkKind::Markdown, src)
        .best()
        .cloned()
}

/// ¿El enlace apunta a algo que no existe en el vault? (Las URL y los
/// anclas de la propia nota no cuentan.) Sin índice de nombres, no se marca.
fn is_broken(cx: &Ctx<'_>, link: &Link) -> bool {
    let Some(resolver) = cx.context.resolver else {
        return false;
    };
    let (kind, target) = if link.wiki {
        (LinkKind::Wiki, links::split_wikilink(&link.target).0)
    } else if links::is_external(&link.target) || link.target.starts_with('#') {
        return false;
    } else {
        (LinkKind::Markdown, link.target.as_str())
    };
    !target.is_empty() && resolver.resolve(cx.path, kind, target) == Resolution::Missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Fingerprint, LoadedNote, TextFormat};
    use crate::ui::image_cache::ImageCache;
    use crate::workspace::{DocKind, LoadedDoc};
    use std::time::{Duration, Instant};

    /// La vista previa de un documento de 5 MB: análisis (en segundo plano)
    /// y frames de la UI. `cargo test --release -- --ignored --nocapture preview_large`.
    #[test]
    #[ignore = "medición de rendimiento; ejecutar en release"]
    fn preview_large_document() {
        let block = "## Sección\n\nTexto con **negrita**, *cursiva*, `código` y un \
                     [enlace](https://example.org) a [[Otra nota]] #etiqueta.\n\
                     - [ ] Tarea pendiente con algo de texto\n- Elemento de lista\n\n\
                     ```rust\nfn main() { println!(\"hola\"); }\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n";
        let text = block.repeat(5 * 1024 * 1024 / block.len() + 1);
        let start = Instant::now();
        let markdown = Arc::new(crate::markdown::parse(&text));
        let parse = start.elapsed();

        let mut doc = Document::new(
            DocId(1),
            VaultPath::parse("grande.md").unwrap(),
            DocKind::Note,
        );
        doc.finish_load(Ok(LoadedDoc::from(LoadedNote {
            fingerprint: Fingerprint::of(text.as_bytes(), None),
            text,
            format: TextFormat::default(),
        })));
        let (version, _) = doc.begin_preview().expect("necesita análisis");
        doc.finish_preview(version, markdown);

        let ctx = egui::Context::default();
        let p = Palette::dark();
        let images = ImageCache::default();
        let context = DocContext {
            node: None,
            resolver: None,
            images: &images,
        };
        let mut state = PreviewState::default();
        // Primer frame del contexto (carga de fuentes) fuera de la medida.
        let mut warmup = ctx.run_ui(Default::default(), |ui| {
            ui.label("calentar");
        });
        warmup.textures_delta.clear();
        let mut worst = Duration::ZERO;
        let mut first = Duration::ZERO;
        for frame in 0..40 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
                time: Some(frame as f64 / 60.0),
                events: if frame > 5 {
                    vec![
                        egui::Event::PointerMoved(egui::pos2(600.0, 400.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Page,
                            delta: vec2(0.0, -3.0),
                            modifiers: egui::Modifiers::NONE,
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                        },
                    ]
                } else {
                    vec![]
                },
                ..Default::default()
            };
            let start = Instant::now();
            let mut output = ctx.run_ui(input, |ui| {
                let mut actions = Vec::new();
                show(ui, &p, &doc, &context, &mut state, &mut actions);
            });
            output.textures_delta.clear();
            let elapsed = start.elapsed();
            if frame == 0 {
                first = elapsed;
            } else {
                worst = worst.max(elapsed);
            }
        }
        eprintln!(
            "vista previa 5 MB: análisis {parse:?}, primer frame {first:?}, peor frame {worst:?}"
        );
        if !cfg!(debug_assertions) {
            assert!(first < Duration::from_millis(16), "primer frame {first:?}");
            assert!(worst < Duration::from_millis(16), "peor frame {worst:?}");
        }
    }
}
