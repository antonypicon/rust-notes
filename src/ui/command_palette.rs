//! Paleta de comandos (Ctrl+P): ejecuta comandos, abre notas y crea notas.
//! Navegación con ↑/↓, Intro para ejecutar y Esc para cerrar.

use eframe::egui::{self, Align, Key, Layout, Modifiers, RichText, Sense, Ui, Vec2};

use super::icons::Icon;
use super::widgets::icon;
use super::{Actions, View};
use crate::commands::Action;
use crate::commands::palette::{self, PaletteItem};
use crate::state::PaletteState;

const ROW_HEIGHT: f32 = 30.0;
const MAX_LIST_HEIGHT: f32 = 380.0;

pub fn show(
    ui: &mut Ui,
    state: &mut PaletteState,
    fresh: bool,
    view: &View<'_>,
    actions: &mut Actions,
) {
    let p = view.palette;
    ui.set_width(560.0);

    let output = egui::TextEdit::singleline(&mut state.query)
        .id(egui::Id::unique("palette-input"))
        .hint_text("Escribe un comando o el nombre de una nota…")
        .desired_width(f32::INFINITY)
        .margin(egui::Margin::symmetric(10, 8))
        .show(ui);
    if fresh {
        output.response.request_focus();
    }

    if state.computed_for.as_deref() != Some(state.query.as_str()) {
        let notes = view
            .vault
            .and_then(|v| v.tree.as_ref())
            .map(|t| t.notes())
            .unwrap_or_default();
        state.results = palette::search(&state.query, view.registry, &notes);
        state.computed_for = Some(state.query.clone());
        state.selected = 0;
    }

    let (down, up, enter) = ui.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::Enter),
        )
    });
    let len = state.results.len();
    if len > 0 {
        if down {
            state.selected = (state.selected + 1) % len;
        }
        if up {
            state.selected = (state.selected + len - 1) % len;
        }
    }
    let moved = down || up;
    let mut chosen = enter.then_some(state.selected);

    ui.add_space(6.0);
    if state.results.is_empty() {
        ui.label(RichText::new("Sin resultados").color(p.text_faint));
    }
    egui::ScrollArea::vertical()
        .max_height(MAX_LIST_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, item) in state.results.iter().enumerate() {
                let selected = i == state.selected;
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), ROW_HEIGHT),
                    Sense::click(),
                );
                if selected {
                    ui.painter().rect_filled(rect, 6.0, p.selection_bg);
                    if moved {
                        response.scroll_to_me(None);
                    }
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 6.0, p.hover);
                }
                if response.clicked() {
                    chosen = Some(i);
                }
                let mut row = ui
                    .new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(10.0, 0.0))));
                row.horizontal_centered(|ui| item_row(ui, view, item));
            }
        });

    if let Some(index) = chosen
        && let Some(action) = state
            .results
            .get(index)
            .and_then(|i| i.action(view.registry))
    {
        actions.push(Action::CloseOverlay);
        actions.push(action);
    }
}

fn item_row(ui: &mut Ui, view: &View<'_>, item: &PaletteItem) {
    let p = view.palette;
    match item {
        PaletteItem::Command(index) => {
            let Some(command) = view.registry.commands().get(*index) else {
                return;
            };
            ui.label(RichText::new(format!("{}:", command.category.label())).color(p.text_faint));
            ui.label(RichText::new(command.label).color(p.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(s) = command.shortcut() {
                    ui.label(
                        RichText::new(ui.ctx().format_shortcut(&s))
                            .small()
                            .color(p.text_faint),
                    );
                }
            });
        }
        PaletteItem::Note(path) => {
            icon(ui, Icon::Note, 14.0, p.text_faint);
            ui.label(RichText::new(path.file_stem()).color(p.text));
            if let Some(parent) = path.parent().filter(|p| !p.is_root()) {
                ui.label(RichText::new(parent.as_str()).small().color(p.text_faint));
            }
        }
        PaletteItem::CreateNote(name) => {
            icon(ui, Icon::NotePlus, 14.0, p.accent);
            ui.label(RichText::new(format!("Crear nota «{name}»")).color(p.accent));
        }
    }
}
