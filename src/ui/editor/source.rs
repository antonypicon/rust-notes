//! Widget del modo edición: pinta el texto fuente resaltado y traduce teclado,
//! ratón, portapapeles e IME a [`EditorCommand`]s.
//!
//! Virtualización: solo se maquetan las líneas visibles (más la del cursor
//! cuando hace falta). Las alturas del resto son estimaciones guardadas en un
//! [`HeightIndex`] que se corrigen al verlas, y que se actualiza con los
//! [`crate::editor::LineSplice`] del editor en vez de recalcularse. Con ello
//! el coste por frame depende del alto de la ventana, no del tamaño del
//! archivo. La maquetación de cada línea la cachea egui por contenido.

use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{
    self, Align2, CursorIcon, Event, EventFilter, FontId, Galley, Id, ImeEvent, Key, Modifiers,
    Pos2, Rect, ScrollArea, Sense, Ui, pos2, text::CCursor, vec2,
};

use super::style::{Metrics, line_job};
use crate::commands::Action;
use crate::editor::{Editor, EditorCommand, Motion, Selection, syntax::highlight_line};
use crate::ui::Actions;
use crate::ui::theme::Palette;
use crate::ui::virtual_list::HeightIndex;
use crate::workspace::{DocId, Document};

/// Ancho máximo de la columna de texto, para una longitud de línea legible.
pub const TEXT_COLUMN: f32 = 760.0;
const PAD_TOP: f32 = 20.0;

pub fn editor_id(doc: DocId) -> Id {
    Id::unique(("rust-notes-editor", doc))
}

/// Estado de presentación de un documento en modo edición (cachés y
/// detalles de interacción que no pertenecen al modelo).
#[derive(Debug, Default)]
pub struct SourceViewState {
    heights: HeightIndex,
    /// La altura de la línea es real (medida con el ancho actual).
    measured: Vec<bool>,
    /// (ancho de ajuste, alto de fila) con el que se estimó todo.
    layout_key: Option<(u32, u32)>,
    /// Versión del texto que reflejan las alturas.
    seen_version: Option<u64>,
    /// Columna visual a mantener al subir y bajar.
    goal_x: Option<f32>,
    /// Texto en composición del método de entrada (no está en el buffer).
    preedit: String,
    last_selection: Selection,
    last_interaction: f64,
}

impl SourceViewState {
    /// Pone las alturas al día con el texto y el ancho actuales.
    fn sync(&mut self, editor: &Editor, m: &Metrics, wrap: f32) {
        let key = (wrap.to_bits(), m.row_height.to_bits());
        let lines = editor.buffer().len_lines();
        let splices = self
            .seen_version
            .filter(|_| self.layout_key == Some(key) && self.heights.len() == self.measured.len())
            .and_then(|v| editor.splices_since(v));
        match splices {
            Some(splices) => {
                for s in splices {
                    let estimates = (s.line..s.line + s.inserted)
                        .map(|l| {
                            m.estimate(editor.buffer().line(l.min(lines - 1)).len_chars(), wrap)
                        })
                        .collect::<Vec<_>>();
                    self.heights.splice(s.line, s.removed, estimates);
                    let end = (s.line + s.removed).min(self.measured.len());
                    self.measured
                        .splice(s.line.min(end)..end, std::iter::repeat_n(false, s.inserted));
                }
            }
            None => {
                self.heights.reset(
                    editor
                        .buffer()
                        .rope()
                        .lines()
                        .map(|l| m.estimate(l.len_chars(), wrap)),
                );
                self.measured = vec![false; lines];
                self.layout_key = Some(key);
            }
        }
        // Red de seguridad: nunca desalinear índices de línea.
        if self.heights.len() != lines {
            self.seen_version = None;
            return self.sync(editor, m, wrap);
        }
        self.seen_version = Some(editor.version());
    }

    fn record(&mut self, line: usize, height: f32) {
        self.heights.set(line, height);
        if let Some(m) = self.measured.get_mut(line) {
            *m = true;
        }
    }
}

pub struct SourceOptions {
    pub line_numbers: bool,
    /// Pedir el foco del teclado (al abrir, tras cerrar la búsqueda…).
    pub request_focus: bool,
}

/// Contexto de maquetación de un frame.
struct Layout<'a> {
    ctx: egui::Context,
    p: &'a Palette,
    m: Metrics,
    wrap: f32,
    /// Esquina superior izquierda del texto (coordenadas de pantalla) para y = 0.
    origin: Pos2,
}

impl Layout<'_> {
    fn galley(
        &self,
        editor: &mut Editor,
        line: usize,
        preedit: Option<(usize, &str)>,
    ) -> Arc<Galley> {
        let state = editor.block_state(line);
        let text = editor.buffer().line_text(line);
        let runs = highlight_line(&text, state, line == 0);
        let job = line_job(&text, &runs, self.p, &self.m, self.wrap, preedit);
        self.ctx.fonts_mut(|f| f.layout_job(job))
    }

    fn line_top(&self, state: &mut SourceViewState, line: usize) -> f32 {
        self.origin.y + state.heights.top(line)
    }

    /// Carácter del documento bajo un punto de la pantalla.
    fn hit(&self, editor: &mut Editor, state: &mut SourceViewState, pos: Pos2) -> usize {
        let line = state.heights.index_at(pos.y - self.origin.y);
        let galley = self.galley(editor, line, None);
        let top = self.line_top(state, line);
        let cursor = galley.cursor_from_pos(pos - pos2(self.origin.x, top));
        let buf = editor.buffer();
        buf.line_to_char(line) + cursor.index.0.min(buf.line(line).len_chars())
    }

    /// Rectángulo del cursor en `pos` (pantalla) y la galería de su línea.
    fn caret_rect(&self, editor: &mut Editor, state: &mut SourceViewState, pos: usize) -> Rect {
        let line = editor.buffer().char_to_line(pos);
        let col = pos - editor.buffer().line_to_char(line);
        let galley = self.galley(editor, line, None);
        let top = self.line_top(state, line);
        galley
            .pos_from_cursor(ccursor(col))
            .translate(vec2(self.origin.x, top))
    }

    /// Destino de ↑/↓ por filas visuales, manteniendo `goal_x`.
    fn vertical(
        &self,
        editor: &mut Editor,
        head: usize,
        up: bool,
        goal_x: &mut Option<f32>,
    ) -> usize {
        let buf_len = editor.buffer().len_chars();
        let line = editor.buffer().char_to_line(head);
        let col = head - editor.buffer().line_to_char(line);
        let galley = self.galley(editor, line, None);
        let cursor = ccursor(col);
        let x = *goal_x.get_or_insert_with(|| galley.pos_from_cursor(cursor).center().x);
        let row = galley.layout_from_cursor(cursor).row;
        let within = if up {
            row > 0
        } else {
            row + 1 < galley.rows.len()
        };
        if within {
            let (c, _) = if up {
                galley.cursor_up_one_row(&cursor, Some(x))
            } else {
                galley.cursor_down_one_row(&cursor, Some(x))
            };
            return editor.buffer().line_to_char(line) + c.index.0;
        }
        let target = if up {
            match line.checked_sub(1) {
                Some(l) => l,
                None => return 0,
            }
        } else if line + 1 < editor.buffer().len_lines() {
            line + 1
        } else {
            return buf_len;
        };
        let galley = self.galley(editor, target, None);
        let row = if up {
            galley.rows.last()
        } else {
            galley.rows.first()
        };
        let y = row.map_or(0.0, |r| r.rect().center().y);
        let c = galley.cursor_from_pos(vec2(x, y));
        let len = editor.buffer().line(target).len_chars();
        editor.buffer().line_to_char(target) + c.index.0.min(len)
    }
}

fn ccursor(col: usize) -> CCursor {
    CCursor {
        index: col.into(),
        prefer_next_row: true,
    }
}

/// Rectángulos (relativos a la galería) que cubren los caracteres
/// `[start, end)` de una línea. `through_newline`: la selección continúa en
/// la línea siguiente, así que se marca también el salto de línea.
fn range_rects(
    galley: &Galley,
    start: usize,
    end: usize,
    through_newline: bool,
    newline_w: f32,
) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut row_start = 0usize;
    let rows = galley.rows.len();
    for (i, row) in galley.rows.iter().enumerate() {
        let count = row.char_count_excluding_newline().0;
        let row_end = row_start + count;
        let (a, b) = (start.max(row_start), end.min(row_end));
        let newline = through_newline && i + 1 == rows && start <= row_end;
        if a < b || newline {
            let x = |col: usize| row.pos.x + row.x_offset((col - row_start).into());
            let x0 = x(a.min(row_end));
            let mut x1 = if a < b { x(b) } else { x0 };
            if newline {
                x1 = x(row_end) + newline_w;
            }
            if x1 > x0 {
                let r = row.rect();
                out.push(Rect::from_min_max(pos2(x0, r.min.y), pos2(x1, r.max.y)));
            }
        }
        row_start = row_end;
    }
    out
}

pub fn show(
    ui: &mut Ui,
    p: &Palette,
    doc: &mut Document,
    state: &mut SourceViewState,
    options: SourceOptions,
    actions: &mut Actions,
) {
    let id = editor_id(doc.id);
    let ctx = ui.ctx().clone();
    let m = Metrics::measure(&ctx, p.typography.editor_size);
    let lines = doc.editor().buffer().len_lines();
    let gutter = if options.line_numbers {
        let digits = lines.to_string().len().max(3) as f32;
        digits * m.mono_char_width + 24.0
    } else {
        0.0
    };
    let available = ui.available_width();
    let wrap = (available - 56.0 - gutter).clamp(160.0, TEXT_COLUMN);
    let margin = ((available - wrap - gutter) / 2.0).max(8.0);
    state.sync(doc.editor(), &m, wrap);

    if options.request_focus {
        ui.memory_mut(|mem| mem.request_focus(id));
    }
    let has_focus = ui.memory(|mem| mem.has_focus(id));
    if has_focus {
        ui.memory_mut(|mem| {
            mem.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            );
        });
    }

    ScrollArea::vertical()
        .id_salt(("editor-scroll", doc.id))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let content_origin = ui.max_rect().min;
            let layout = Layout {
                ctx: ctx.clone(),
                p,
                m,
                wrap,
                origin: content_origin + vec2(margin + gutter, PAD_TOP),
            };
            let pad_bottom = (viewport.height() * 0.4).max(m.row_height * 2.0);
            let content_height =
                (PAD_TOP + state.heights.total() + pad_bottom).max(viewport.height());
            let content_rect =
                Rect::from_min_size(content_origin, vec2(ui.max_rect().width(), content_height));
            let response = ui
                .interact(content_rect, id, Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::Text);
            let editor = doc.editor_mut();
            let now = Instant::now();
            let mut keyboard_moved = false;

            // ---------------------------------------------------------- ratón
            if let Some(pointer) = response.interact_pointer_pos() {
                let pos = layout.hit(editor, state, pointer);
                let shift = ui.input(|i| i.modifiers.shift);
                let command = if response.triple_clicked() {
                    Some(EditorCommand::SelectLineAt(pos))
                } else if response.double_clicked() {
                    Some(EditorCommand::SelectWordAt(pos))
                } else if ui.input(|i| i.pointer.primary_pressed()) {
                    ui.memory_mut(|mem| {
                        mem.request_focus(id);
                        mem.interrupt_ime();
                    });
                    state.preedit.clear();
                    let sel = editor.selection();
                    Some(EditorCommand::Select(if shift {
                        Selection::new(sel.anchor, pos)
                    } else {
                        Selection::caret(pos)
                    }))
                } else if response.dragged() {
                    Some(EditorCommand::Select(Selection::new(
                        editor.selection().anchor,
                        pos,
                    )))
                } else {
                    None
                };
                if let Some(command) = command {
                    editor.apply(command, now);
                    state.goal_x = None;
                }
                // Arrastrar fuera de la vista desplaza el contenido.
                if response.dragged() {
                    let clip = ui.clip_rect();
                    let dy = if pointer.y < clip.top() {
                        (clip.top() - pointer.y).min(60.0)
                    } else if pointer.y > clip.bottom() {
                        -(pointer.y - clip.bottom()).min(60.0)
                    } else {
                        0.0
                    };
                    if dy != 0.0 {
                        ui.scroll_with_delta(vec2(0.0, dy));
                        ctx.request_repaint();
                    }
                }
            }

            // -------------------------------------------------------- teclado
            if has_focus {
                let events = ui.input(|i| {
                    i.filtered_events(&EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    })
                });
                let mac = ctx.os() == egui::os::OperatingSystem::Mac;
                for event in events {
                    let mut vertical = false;
                    let command = match event {
                        Event::Text(text) if !text.is_empty() && text != "\n" && text != "\r" => {
                            Some(EditorCommand::Insert(text))
                        }
                        Event::Paste(text) if !text.is_empty() => Some(EditorCommand::Paste(text)),
                        Event::Copy => {
                            if !editor.selection().is_empty() {
                                ctx.copy_text(editor.selected_text());
                            }
                            None
                        }
                        Event::Cut => {
                            if editor.selection().is_empty() {
                                None
                            } else {
                                ctx.copy_text(editor.selected_text());
                                Some(EditorCommand::Cut)
                            }
                        }
                        Event::Ime(ImeEvent::Preedit { text, .. }) => {
                            state.preedit = text;
                            None
                        }
                        Event::Ime(ImeEvent::Commit(text)) => {
                            state.preedit.clear();
                            (!text.is_empty() && text != "\n" && text != "\r")
                                .then_some(EditorCommand::Insert(text))
                        }
                        Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } => key_command(
                            key,
                            modifiers,
                            mac,
                            &layout,
                            editor,
                            state,
                            viewport.height(),
                            &mut vertical,
                            actions,
                        ),
                        _ => None,
                    };
                    if let Some(command) = command {
                        let applied = editor.apply(command, now);
                        keyboard_moved |= applied.selection_changed || applied.text_changed;
                    }
                    if !vertical {
                        state.goal_x = None;
                    }
                }
            }

            // Las ediciones de este frame (teclado o acciones previas) pueden
            // haber cambiado líneas: alturas al día antes de pintar.
            state.sync(editor, &m, wrap);
            let selection = editor.selection();
            if selection != state.last_selection {
                state.last_selection = selection;
                state.last_interaction = ui.input(|i| i.time);
                // Cambios que no vienen del ratón (teclado, deshacer, búsqueda,
                // comandos de la paleta) llevan el cursor a la vista.
                keyboard_moved |= response.interact_pointer_pos().is_none();
            }

            paint(
                ui,
                &layout,
                editor,
                state,
                viewport,
                has_focus,
                options.line_numbers,
            );

            let caret = layout.caret_rect(editor, state, selection.head);
            if keyboard_moved {
                ui.scroll_to_rect(caret.expand2(vec2(0.0, m.row_height)), None);
            }
            if has_focus {
                let to_global = ctx
                    .layer_transform_to_global(ui.layer_id())
                    .unwrap_or_default();
                ui.output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        rect: to_global * ui.clip_rect(),
                        cursor_rect: to_global * caret,
                        should_interrupt_composition: false,
                    });
                });
            }
            ui.set_min_size(vec2(
                content_rect.width(),
                PAD_TOP + state.heights.total() + pad_bottom,
            ));
        });
}

/// Traduce una tecla a un comando. Las combinaciones con modificador que
/// son comandos de la aplicación (Ctrl+B, Ctrl+Z…) ya las consumió el mapa
/// de teclas antes de llegar aquí.
#[allow(clippy::too_many_arguments)]
fn key_command(
    key: Key,
    modifiers: Modifiers,
    mac: bool,
    layout: &Layout<'_>,
    editor: &mut Editor,
    state: &mut SourceViewState,
    page: f32,
    vertical: &mut bool,
    actions: &mut Actions,
) -> Option<EditorCommand> {
    let extend = modifiers.shift;
    let word = if mac { modifiers.alt } else { modifiers.ctrl };
    let line_jump = mac && modifiers.mac_cmd;
    let mv = |motion| Some(EditorCommand::Move { motion, extend });
    let head = editor.selection().head;
    match key {
        Key::ArrowLeft if line_jump => mv(Motion::LineStart),
        Key::ArrowRight if line_jump => mv(Motion::LineEnd),
        Key::ArrowLeft if word => mv(Motion::WordLeft),
        Key::ArrowRight if word => mv(Motion::WordRight),
        Key::ArrowLeft => mv(Motion::Left),
        Key::ArrowRight => mv(Motion::Right),
        Key::ArrowUp if line_jump => mv(Motion::DocStart),
        Key::ArrowDown if line_jump => mv(Motion::DocEnd),
        Key::ArrowUp | Key::ArrowDown => {
            *vertical = true;
            let target = layout.vertical(editor, head, key == Key::ArrowUp, &mut state.goal_x);
            Some(EditorCommand::Select(
                editor.selection().moved_to(target, extend),
            ))
        }
        Key::PageUp | Key::PageDown => {
            *vertical = true;
            let caret = layout.caret_rect(editor, state, head);
            let dy = if key == Key::PageUp { -page } else { page } * 0.9;
            let x = *state.goal_x.get_or_insert(caret.center().x);
            let target = layout.hit(editor, state, pos2(x, caret.center().y + dy));
            Some(EditorCommand::Select(
                editor.selection().moved_to(target, extend),
            ))
        }
        Key::Home if modifiers.command => mv(Motion::DocStart),
        Key::End if modifiers.command => mv(Motion::DocEnd),
        Key::Home => mv(Motion::LineStart),
        Key::End => mv(Motion::LineEnd),
        Key::Backspace if word => Some(EditorCommand::DeleteWordBackward),
        Key::Delete if word => Some(EditorCommand::DeleteWordForward),
        Key::Backspace => Some(EditorCommand::Backspace),
        Key::Delete => Some(EditorCommand::Delete),
        Key::Enter if modifiers.shift => Some(EditorCommand::Paste("\n".into())),
        Key::Enter if !modifiers.command => Some(EditorCommand::Newline),
        Key::Tab if modifiers.shift => Some(EditorCommand::Outdent),
        Key::Tab if !modifiers.command => Some(EditorCommand::Indent),
        Key::A if modifiers.command => Some(EditorCommand::SelectAll),
        Key::Escape => {
            if editor.find.open {
                actions.push(Action::CloseFind);
            }
            None
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(
    ui: &Ui,
    layout: &Layout<'_>,
    editor: &mut Editor,
    state: &mut SourceViewState,
    viewport: Rect,
    has_focus: bool,
    line_numbers: bool,
) {
    let p = layout.p;
    let m = &layout.m;
    let painter = ui.painter();
    let lines = editor.buffer().len_lines();
    let selection = editor.selection();
    let caret_line = editor.buffer().char_to_line(selection.head);
    let caret_col = selection.head - editor.buffer().line_to_char(caret_line);
    let newline_w = m.avg_char_width * 0.6;
    let selection_color = if has_focus {
        p.selection_bg
    } else {
        p.selection_bg.gamma_multiply(0.5)
    };
    if editor.find.open {
        editor.refresh_find();
    }
    let matches = if editor.find.open {
        editor.find.matches().to_vec()
    } else {
        Vec::new()
    };
    let current_match = editor.find.current_match().filter(|_| editor.find.open);

    let first = state.heights.index_at(viewport.min.y - PAD_TOP);
    let mut y = layout.line_top(state, first);
    let visible_bottom = ui.clip_rect().max.y;
    let number_font = FontId::monospace(m.mono * 0.9);

    let mut line = first;
    while line < lines && y < visible_bottom {
        let preedit = (line == caret_line && !state.preedit.is_empty()).then(|| {
            let text = editor.buffer().line_text(line);
            let byte = text
                .char_indices()
                .nth(caret_col)
                .map_or(text.len(), |(b, _)| b);
            (byte, state.preedit.clone())
        });
        let galley = layout.galley(
            editor,
            line,
            preedit.as_ref().map(|(b, s)| (*b, s.as_str())),
        );
        let height = galley.size().y.max(m.row_height);
        state.record(line, height);
        let origin = pos2(layout.origin.x, y);
        let line_range = editor.buffer().line_range(line);
        let has_newline = line + 1 < lines;

        for found in &matches {
            if found.end < line_range.start || found.start > line_range.end {
                continue;
            }
            let color = if current_match.as_ref() == Some(found) {
                p.find_current_bg
            } else {
                p.find_match_bg
            };
            let s = found.start.max(line_range.start) - line_range.start;
            let e = found.end.min(line_range.end) - line_range.start;
            for r in range_rects(&galley, s, e, false, 0.0) {
                painter.rect_filled(r.translate(origin.to_vec2()), 2.0, color);
            }
        }
        if !selection.is_empty()
            && selection.start() <= line_range.end
            && selection.end() > line_range.start
        {
            let s = selection.start().max(line_range.start) - line_range.start;
            let e = selection.end().min(line_range.end) - line_range.start;
            let through_newline = has_newline && selection.end() > line_range.end;
            for r in range_rects(&galley, s, e, through_newline, newline_w) {
                painter.rect_filled(r.translate(origin.to_vec2()), 0.0, selection_color);
            }
        }
        if line_numbers {
            let row = galley.rows.first().map_or(Rect::ZERO, |r| r.rect());
            let color = if line == caret_line {
                p.text_muted
            } else {
                p.text_faint
            };
            painter.text(
                pos2(layout.origin.x - 14.0, y + row.max.y - 3.0),
                Align2::RIGHT_BOTTOM,
                (line + 1).to_string(),
                number_font.clone(),
                color,
            );
        }
        painter.galley(origin, galley, p.text);
        y += height;
        line += 1;
    }

    if lines == 1 && editor.buffer().len_chars() == 0 && state.preedit.is_empty() {
        painter.text(
            layout.origin,
            Align2::LEFT_TOP,
            "Empieza a escribir en Markdown…",
            FontId::proportional(m.body),
            p.text_faint,
        );
    }

    if has_focus {
        let mut caret = layout.caret_rect(editor, state, selection.head);
        if !state.preedit.is_empty() {
            caret = caret.translate(vec2(
                ui.ctx().fonts_mut(|f| {
                    f.layout_no_wrap(state.preedit.clone(), FontId::proportional(m.body), p.text)
                        .size()
                        .x
                }),
                0.0,
            ));
        }
        let since = ui.input(|i| i.time) - state.last_interaction;
        egui::text_selection::visuals::paint_text_cursor(ui, painter, caret, since);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Maqueta texto real con las fuentes por defecto, sin ventana.
    fn galley(text: &str, wrap: f32) -> Arc<Galley> {
        let ctx = egui::Context::default();
        let mut out = None;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            out = Some(ui.ctx().fonts_mut(|f| {
                f.layout(
                    text.to_owned(),
                    FontId::proportional(15.0),
                    egui::Color32::WHITE,
                    wrap,
                )
            }));
        });
        output.textures_delta.clear();
        out.expect("el frame se ejecuta")
    }

    #[test]
    fn selection_rects_follow_wrapped_rows() {
        let g = galley(
            "una línea bastante larga que se parte en varias filas",
            80.0,
        );
        assert!(g.rows.len() > 2);
        let all = range_rects(&g, 0, 53, false, 0.0);
        assert_eq!(all.len(), g.rows.len(), "un rectángulo por fila");
        let first_row = g.rows[0].char_count_excluding_newline().0;
        let inside = range_rects(&g, 1, 3, false, 0.0);
        assert_eq!(inside.len(), 1);
        assert!(inside[0].width() > 0.0);
        let across = range_rects(&g, first_row - 1, first_row + 1, false, 0.0);
        assert_eq!(across.len(), 2, "cruza el ajuste de línea");
        assert!(
            range_rects(&g, 5, 5, false, 0.0).is_empty(),
            "sin selección no hay nada"
        );
        let empty = galley("", 80.0);
        assert_eq!(
            range_rects(&empty, 0, 0, true, 6.0).len(),
            1,
            "línea vacía seleccionada: el salto"
        );
    }

    /// Criterio de aceptación de la Fase 3: un documento de 5 MB se abre y
    /// se edita con frames por debajo de 16 ms. Ejecutar en release:
    /// `cargo test --release -- --ignored --nocapture large_document`.
    #[test]
    #[ignore = "medición de rendimiento; ejecutar en release"]
    fn large_document_frames() {
        use crate::core::VaultPath;
        use crate::core::{Fingerprint, LoadedNote, TextFormat};
        use crate::workspace::{DocId, DocKind};
        use std::time::Duration;

        let block = "## Sección\n\nTexto con **negrita**, *cursiva*, `código` y un \
                     [enlace](https://example.org) a [[Otra nota]] #etiqueta.\n\
                     - [ ] Tarea pendiente con algo de texto\n- Elemento de lista\n\n\
                     ```rust\nfn main() { println!(\"hola\"); }\n```\n\n";
        let text = block.repeat(5 * 1024 * 1024 / block.len() + 1);
        assert!(text.len() >= 5 * 1024 * 1024);
        let mut doc = Document::new(
            DocId(1),
            VaultPath::parse("grande.md").unwrap(),
            DocKind::Note,
        );
        let loaded = LoadedNote {
            fingerprint: Fingerprint::of(text.as_bytes(), None),
            text,
            format: TextFormat::default(),
        };
        let start = Instant::now();
        let loaded = crate::workspace::LoadedDoc::from(loaded);
        let prepare = start.elapsed();
        let start = Instant::now();
        doc.finish_load(Ok(loaded));
        let install = start.elapsed();

        let ctx = egui::Context::default();
        let p = Palette::dark();
        let mut state = SourceViewState::default();
        let mut time = 0.0;
        let mut frame =
            |events: Vec<Event>, focus: bool, doc: &mut Document, state: &mut SourceViewState| {
                time += 1.0 / 60.0;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                };
                let start = Instant::now();
                let mut output = ctx.run_ui(input, |ui| {
                    let mut actions = Vec::new();
                    let options = SourceOptions {
                        line_numbers: true,
                        request_focus: focus,
                    };
                    show(ui, &p, doc, state, options, &mut actions);
                });
                let elapsed = start.elapsed();
                output.textures_delta.clear();
                elapsed
            };
        let key = |key: Key, modifiers: Modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };

        let open = frame(vec![], true, &mut doc, &mut state);
        // Calentar la caché de fuentes y galerías.
        for _ in 0..3 {
            frame(vec![], false, &mut doc, &mut state);
        }
        let mut worst = Duration::ZERO;
        let mut total = Duration::ZERO;
        let mut n = 0u32;
        let mut measure = |d: Duration| {
            if d > Duration::from_millis(5) {
                eprintln!("frame {n}: {d:?}");
            }
            worst = worst.max(d);
            total += d;
            n += 1;
        };
        // Búsqueda abierta durante toda la edición: las coincidencias se
        // actualizan con cada cambio sin recorrer el documento.
        doc.editor_mut().find.query = "tarea".into();
        let start = Instant::now();
        doc.editor_mut().refresh_find();
        let find = start.elapsed();
        let found = doc.editor().find.matches().len();
        eprintln!("buscar en 5 MB: {find:?}, {found} coincidencias");
        // Escribir al principio, saltar al final (Ctrl+End) y escribir allí,
        // pasar páginas y deshacer.
        for c in "Hola mundo ".chars() {
            measure(frame(
                vec![Event::Text(c.to_string())],
                false,
                &mut doc,
                &mut state,
            ));
        }
        measure(frame(
            vec![key(Key::End, Modifiers::COMMAND)],
            false,
            &mut doc,
            &mut state,
        ));
        for c in "fin del documento".chars() {
            measure(frame(
                vec![Event::Text(c.to_string())],
                false,
                &mut doc,
                &mut state,
            ));
        }
        measure(frame(
            vec![key(Key::Enter, Modifiers::NONE)],
            false,
            &mut doc,
            &mut state,
        ));
        for _ in 0..10 {
            measure(frame(
                vec![key(Key::PageUp, Modifiers::NONE)],
                false,
                &mut doc,
                &mut state,
            ));
        }
        measure(frame(
            vec![key(Key::Home, Modifiers::COMMAND)],
            false,
            &mut doc,
            &mut state,
        ));
        doc.editor_mut().refresh_find();
        assert_eq!(
            doc.editor().find.matches().len(),
            found,
            "la búsqueda sigue al día"
        );
        let typed = doc.editor().text();
        assert!(typed.starts_with("Hola mundo ## Sección"));
        assert!(typed.ends_with("fin del documento\n"));
        let mean = total / n;
        eprintln!(
            "5 MB: preparar (hilo de fondo) {prepare:?}, instalar {install:?}, primer frame {open:?}, peor frame {worst:?}, media {mean:?} ({n} frames)"
        );
        if !cfg!(debug_assertions) {
            assert!(worst < Duration::from_millis(16), "peor frame {worst:?}");
            assert!(
                install + open < Duration::from_millis(16),
                "apertura {install:?} + {open:?}"
            );
            assert!(find < Duration::from_millis(16), "búsqueda {find:?}");
        }
    }
}
