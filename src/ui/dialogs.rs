//! Ventanas modales: paleta de comandos y diálogos de archivo/confirmación.
//! Solo hay una abierta a la vez ([`Overlay`]). Esc o clic fuera la cierran.

use eframe::egui::{self, Color32, Id, Key, Modifiers, RichText, Ui, Vec2};

use super::icons::Icon;
use super::widgets::{icon, primary_button};
use super::{Actions, View, command_palette, settings};
use crate::commands::Action;
use crate::core::{VaultPath, fuzzy, store};
use crate::state::{Overlay, OverlayKind, Transition};
use crate::workspace::is_within;

pub fn show(ctx: &egui::Context, overlay: &mut Overlay, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    let fresh = overlay.fresh;
    let frame = egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.border))
        .corner_radius(10)
        .inner_margin(16);
    let response = egui::Modal::new(Id::unique("overlay"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(110))
        .show(ctx, |ui| match &mut overlay.kind {
            OverlayKind::Palette(state) => command_palette::show(ui, state, fresh, view, actions),
            OverlayKind::NewFolder { parent, name } => {
                let title = format!("Nueva carpeta en «{parent}»");
                if let Some(name) = name_prompt(ui, view, &title, name, fresh, "Crear", "") {
                    actions.push(Action::CloseOverlay);
                    actions.push(Action::CreateFolder {
                        parent: parent.clone(),
                        name,
                    });
                }
            }
            OverlayKind::Rename { path, name } => {
                let title = format!("Renombrar «{}»", path.file_name());
                let suffix = if path.extension().is_some_and(|e| e == "md" || e == "markdown") {
                    ".md se conserva automáticamente"
                } else {
                    ""
                };
                if let Some(new_name) = name_prompt(ui, view, &title, name, fresh, "Renombrar", suffix) {
                    actions.push(Action::CloseOverlay);
                    actions.push(Action::Rename {
                        path: path.clone(),
                        new_name,
                    });
                }
            }
            OverlayKind::Move { path, filter } => move_dialog(ui, view, path, filter, fresh, actions),
            OverlayKind::ConfirmDelete {
                path,
                is_folder,
                unsaved,
            } => {
                let what = if *is_folder { "la carpeta y todo su contenido" } else { "la nota" };
                let mut body = format!(
                    "Se moverá {what} a la papelera del vault (.rust-notes/trash). \
                     Podrás recuperarla desde ahí."
                );
                if *unsaved > 0 {
                    body.push_str(&format!("\n\n{unsaved} documento(s) abiertos tienen cambios sin guardar que se perderán."));
                }
                confirm(
                    ui,
                    view,
                    &format!("¿Eliminar «{}»?", path.file_name()),
                    &body,
                    "Eliminar",
                    Action::Delete(path.clone()),
                    actions,
                );
            }
            OverlayKind::ConfirmCloseTab { doc, title, reason } => confirm(
                ui,
                view,
                &format!("«{title}» tiene cambios sin guardar"),
                &format!("No se han podido guardar: {reason}\n\nSi cierras la pestaña se perderán."),
                "Cerrar sin guardar",
                Action::ForceCloseTab(*doc),
                actions,
            ),
            OverlayKind::UnsavedChanges { transition, problems } => {
                let verb = match transition {
                    Transition::Quit => "Salir",
                    Transition::CloseVault => "Cerrar el vault",
                    Transition::OpenVault(_) => "Cambiar de vault",
                };
                let body = format!(
                    "Estos documentos tienen cambios que no se han podido guardar:\n\n• {}",
                    problems.join("\n• ")
                );
                confirm(
                    ui,
                    view,
                    "Hay cambios sin guardar",
                    &body,
                    &format!("{verb} sin guardar"),
                    Action::DiscardAndContinue,
                    actions,
                );
            }
            OverlayKind::Settings(state) => settings::settings(ui, view, state, actions),
            OverlayKind::Backups {
                doc,
                title,
                entries,
                enabled,
            } => settings::backups(ui, view, (*doc, title, entries, *enabled), actions),
            OverlayKind::OpenPath(text) => open_path(ui, view, text, fresh, actions),
            OverlayKind::Recovery(paths) => settings::recovery(ui, view, paths, actions),
        });
    overlay.fresh = false;
    if response.should_close() {
        actions.push(Action::CloseOverlay);
    }
}

/// Campo de nombre con validación en vivo. Devuelve el nombre al confirmar.
fn name_prompt(
    ui: &mut Ui,
    view: &View<'_>,
    title: &str,
    name: &mut String,
    fresh: bool,
    submit_label: &str,
    hint: &str,
) -> Option<String> {
    let p = view.palette;
    ui.set_width(420.0);
    ui.label(RichText::new(title).strong().size(16.0).color(p.text));
    ui.add_space(10.0);
    let id = Id::unique("dialog-name");
    let output = egui::TextEdit::singleline(name)
        .id(id)
        .desired_width(f32::INFINITY)
        .margin(egui::Margin::symmetric(8, 6))
        .show(ui);
    if fresh {
        output.response.request_focus();
        let mut state = output.state;
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str(name)));
        state.store(ui.ctx(), id);
    }
    let validation = store::validate_name(name.trim());
    match &validation {
        Err(store::StoreError::InvalidName { reason, .. }) if !name.is_empty() => {
            ui.label(
                RichText::new(format!("Nombre no válido: {reason}"))
                    .small()
                    .color(p.danger),
            );
        }
        _ if !hint.is_empty() => {
            ui.label(RichText::new(hint).small().color(p.text_faint));
        }
        _ => {}
    }
    ui.add_space(12.0);
    let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    let mut submit = false;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(validation.is_ok(), |ui| {
            submit = primary_button(ui, p, &format!("  {submit_label}  ")).clicked();
        });
        if ui.button("Cancelar").clicked() {
            ui.close();
        }
    });
    if (submit || enter) && validation.is_ok() {
        return Some(name.trim().to_owned());
    }
    None
}

/// Ruta del vault escrita a mano: para cuando no hay selector de carpetas
/// nativo (Linux sin `xdg-desktop-portal`) o para crear un vault nuevo.
fn open_path(ui: &mut Ui, view: &View<'_>, text: &mut String, fresh: bool, actions: &mut Actions) {
    let p = view.palette;
    ui.set_width(480.0);
    ui.label(
        RichText::new("Abrir o crear vault")
            .strong()
            .size(16.0)
            .color(p.text),
    );
    ui.add_space(10.0);
    let id = Id::unique("dialog-vault-path");
    let output = egui::TextEdit::singleline(text)
        .id(id)
        .hint_text("/home/usuario/Notas  o  ~/Notas")
        .desired_width(f32::INFINITY)
        .margin(egui::Margin::symmetric(8, 6))
        .show(ui);
    if fresh {
        output.response.request_focus();
        let mut state = output.state;
        let end = egui::text::CCursor::new(text.chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }
    ui.label(
        RichText::new("Si la carpeta no existe, se crea vacía.")
            .small()
            .color(p.text_faint),
    );
    ui.add_space(12.0);
    let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    let valid = !text.trim().is_empty();
    let mut submit = false;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(valid, |ui| {
            submit = primary_button(ui, p, "  Abrir  ").clicked();
        });
        if ui.button("Cancelar").clicked() {
            ui.close();
        }
    });
    if (submit || enter) && valid {
        actions.push(Action::CloseOverlay);
        actions.push(Action::CreateOrOpenVault(text.trim().into()));
    }
}

fn confirm(
    ui: &mut Ui,
    view: &View<'_>,
    title: &str,
    body: &str,
    danger_label: &str,
    action: Action,
    actions: &mut Actions,
) {
    let p = view.palette;
    ui.set_width(440.0);
    ui.horizontal(|ui| {
        icon(ui, Icon::Warning, 18.0, p.danger);
        ui.label(RichText::new(title).strong().size(16.0).color(p.text));
    });
    ui.add_space(8.0);
    ui.label(RichText::new(body).color(p.text_muted));
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let danger = egui::Button::new(RichText::new(danger_label).color(Color32::WHITE).strong())
            .fill(p.danger.gamma_multiply(0.85))
            .min_size(Vec2::new(0.0, 30.0));
        if ui.add(danger).clicked() {
            actions.push(Action::CloseOverlay);
            actions.push(action);
        }
        if ui.button("Cancelar").clicked() {
            ui.close();
        }
    });
}

fn move_dialog(
    ui: &mut Ui,
    view: &View<'_>,
    path: &VaultPath,
    filter: &mut String,
    fresh: bool,
    actions: &mut Actions,
) {
    let p = view.palette;
    ui.set_width(460.0);
    ui.label(
        RichText::new(format!("Mover «{}» a…", path.file_name()))
            .strong()
            .size(16.0)
            .color(p.text),
    );
    ui.add_space(10.0);
    let output = egui::TextEdit::singleline(filter)
        .id(Id::unique("move-filter"))
        .hint_text("Filtrar carpetas…")
        .desired_width(f32::INFINITY)
        .margin(egui::Margin::symmetric(8, 6))
        .show(ui);
    if fresh {
        output.response.request_focus();
    }
    ui.add_space(6.0);

    let current_parent = path.parent().unwrap_or_else(VaultPath::root);
    let mut folders = vec![VaultPath::root()];
    if let Some(tree) = view.vault.and_then(|v| v.tree.as_ref()) {
        folders.extend(tree.folder_paths());
    }
    let mut candidates: Vec<(i32, VaultPath)> = folders
        .into_iter()
        .filter(|f| *f != current_parent && !is_within(f, path))
        .filter_map(|f| {
            let label = if f.is_root() {
                "/ (raíz del vault)".to_owned()
            } else {
                f.as_str().to_owned()
            };
            fuzzy::score(filter, &label).map(|s| (s, f))
        })
        .collect();
    if !filter.trim().is_empty() {
        candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    }

    let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if enter && let Some((_, first)) = candidates.first() {
        actions.push(Action::CloseOverlay);
        actions.push(Action::Move {
            path: path.clone(),
            to_folder: first.clone(),
        });
        return;
    }
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            if candidates.is_empty() {
                ui.label(RichText::new("No hay carpetas que coincidan").color(p.text_faint));
            }
            for (_, folder) in candidates {
                let label = if folder.is_root() {
                    "/ (raíz del vault)".to_owned()
                } else {
                    folder.as_str().to_owned()
                };
                let response = ui
                    .horizontal(|ui| {
                        icon(ui, Icon::Folder, 14.0, p.folder);
                        ui.add(egui::Button::new(RichText::new(label).color(p.text)).frame(false))
                    })
                    .inner;
                if response.clicked() {
                    actions.push(Action::CloseOverlay);
                    actions.push(Action::Move {
                        path: path.clone(),
                        to_folder: folder,
                    });
                }
            }
        });
}
