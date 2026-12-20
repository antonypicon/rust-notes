//! Barra de búsqueda y reemplazo dentro del documento.
//!
//! Edita directamente el [`FindState`](crate::editor::FindState) del editor
//! (consulta, reemplazo y opciones son estado de UI del documento) y aplica
//! los comandos de navegación al momento, como el propio editor.

use std::time::Instant;

use eframe::egui::{
    self, EventFilter, Frame, Id, Key, Margin, Modifiers, RichText, Stroke, TextEdit, Ui, Vec2,
    text::{CCursor, CCursorRange},
};

use crate::commands::Action;
use crate::editor::{EditorCommand, Selection, find::MAX_MATCHES};
use crate::ui::Actions;
use crate::ui::icons::Icon;
use crate::ui::theme::Palette;
use crate::ui::widgets::icon_button;
use crate::workspace::Document;

const FIELD_WIDTH: f32 = 260.0;

/// Los campos retienen Tab (lo gestiona la barra) para que egui no mueva
/// el foco a los botones.
const FIELD_FILTER: EventFilter = EventFilter {
    tab: true,
    horizontal_arrows: true,
    vertical_arrows: false,
    escape: false,
};

pub fn show(ui: &mut Ui, p: &Palette, doc: &mut Document, actions: &mut Actions) {
    let query_id = Id::unique(("find-query", doc.id));
    let replace_id = Id::unique(("find-replace", doc.id));
    let editor = doc.editor_mut();
    let now = Instant::now();

    // Enter y Escape se interpretan antes de que el campo de texto los use
    // para soltar el foco.
    // Tab alterna entre los dos campos en lugar de recorrer los botones.
    let focused = ui.memory(|m| m.focused());
    let query_focused = focused == Some(query_id);
    let replace_focused = focused == Some(replace_id);
    if focused.is_none() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        actions.push(Action::CloseFind);
    }
    if query_focused || replace_focused {
        let (escape, shift_enter, enter, tab) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::SHIFT, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Tab)
                    || i.consume_key(Modifiers::SHIFT, Key::Tab),
            )
        });
        if escape {
            actions.push(Action::CloseFind);
        } else if tab {
            if query_focused {
                editor.find.show_replace = true;
                ui.memory_mut(|m| m.request_focus(replace_id));
            } else {
                ui.memory_mut(|m| m.request_focus(query_id));
            }
        } else if query_focused && (enter || shift_enter) {
            let command = if shift_enter {
                EditorCommand::FindPrevious
            } else {
                EditorCommand::FindNext
            };
            editor.apply(command, now);
        } else if replace_focused && enter {
            editor.apply(EditorCommand::ReplaceCurrent, now);
            editor.apply(EditorCommand::FindNext, now);
        }
    }

    if std::mem::take(&mut editor.find.focus_request) {
        ui.memory_mut(|m| m.request_focus(query_id));
        let mut state =
            egui::text_edit::TextEditState::load(ui.ctx(), query_id).unwrap_or_default();
        let len = editor.find.query.chars().count();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(len))));
        state.store(ui.ctx(), query_id);
    }

    Frame::new()
        .fill(p.bar_bg)
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            ui.horizontal(|ui| {
                let toggle = icon_button(
                    ui,
                    p,
                    Icon::Replace,
                    "Mostrar reemplazo (Ctrl+H)",
                    editor.find.show_replace,
                );
                if toggle.clicked() {
                    editor.find.show_replace = !editor.find.show_replace;
                }
                let response = ui.add(
                    TextEdit::singleline(&mut editor.find.query)
                        .id(query_id)
                        .event_filter(FIELD_FILTER)
                        .hint_text("Buscar en la nota")
                        .desired_width(FIELD_WIDTH),
                );
                if response.changed() {
                    // Con cada tecla, seleccionar la primera coincidencia
                    // desde el inicio de la selección actual.
                    let start = editor.selection().start();
                    editor.apply(EditorCommand::Select(Selection::caret(start)), now);
                    editor.apply(EditorCommand::FindNext, now);
                }
                editor.refresh_find();
                let found = editor.find.matches().len();
                let status = match (editor.find.current(), found) {
                    _ if editor.find.query.is_empty() => String::new(),
                    (_, 0) => "Sin resultados".to_owned(),
                    (Some(i), n) if n < MAX_MATCHES => format!("{} de {n}", i + 1),
                    (Some(i), n) => format!("{} de {n}+", i + 1),
                    (None, n) => n.to_string(),
                };
                let color = if found == 0 && !editor.find.query.is_empty() {
                    p.danger
                } else {
                    p.text_muted
                };
                ui.add_sized(
                    Vec2::new(92.0, 20.0),
                    egui::Label::new(RichText::new(status).small().color(color)),
                );
                if icon_button(ui, p, Icon::ChevronUp, "Anterior (Mayús+F3)", false).clicked() {
                    editor.apply(EditorCommand::FindPrevious, now);
                }
                if icon_button(ui, p, Icon::ChevronDown, "Siguiente (F3)", false).clicked() {
                    editor.apply(EditorCommand::FindNext, now);
                }
                let options = &mut editor.find.options;
                ui.toggle_value(&mut options.case_sensitive, "Aa")
                    .on_hover_text("Distinguir mayúsculas");
                ui.toggle_value(&mut options.whole_word, "ab")
                    .on_hover_text("Solo palabras completas");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Close, "Cerrar (Esc)", false).clicked() {
                        actions.push(Action::CloseFind);
                    }
                });
            });
            if editor.find.show_replace {
                ui.horizontal(|ui| {
                    ui.add_space(32.0);
                    ui.add(
                        TextEdit::singleline(&mut editor.find.replacement)
                            .id(replace_id)
                            .event_filter(FIELD_FILTER)
                            .hint_text("Reemplazar por")
                            .desired_width(FIELD_WIDTH),
                    );
                    let any = !editor.find.matches().is_empty();
                    if ui
                        .add_enabled(any, egui::Button::new("Reemplazar"))
                        .clicked()
                    {
                        editor.apply(EditorCommand::ReplaceCurrent, now);
                        editor.apply(EditorCommand::FindNext, now);
                    }
                    if ui
                        .add_enabled(any, egui::Button::new("Reemplazar todo"))
                        .clicked()
                    {
                        editor.apply(EditorCommand::ReplaceAll, now);
                    }
                });
            }
        });
}
