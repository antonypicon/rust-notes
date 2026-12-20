//! Barra lateral izquierda: acciones de archivo y explorador del vault.
//!
//! El explorador está virtualizado: se aplana solo la parte expandida del árbol
//! y `ScrollArea::show_rows` pinta únicamente las filas visibles.
//! Admite arrastrar y soltar: una entrada soltada sobre una carpeta se mueve
//! dentro; soltada sobre un archivo, a la carpeta de ese archivo.

use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Id, LayerId, Layout, Order, Pos2, Rect, RichText,
    Sense, Stroke, Ui, Vec2, text::LayoutJob, text::TextFormat,
};

use super::icons::{self, Icon};
use super::theme::Palette;
use super::widgets::{empty_hint, icon_button, list_row, primary_button, section_label};
use super::{Actions, View};
use crate::commands::Action;
use crate::core::vault::is_image_name;
use crate::core::{EntryKind, TreeNode, VaultPath};
use crate::session::SidebarTab;
use crate::state::VaultState;

const ROW_HEIGHT: f32 = 24.0;
const INDENT: f32 = 14.0;

/// Carga útil de arrastre: la entrada que se mueve.
#[derive(Debug, Clone)]
struct DragEntry(VaultPath);

pub fn show(ui: &mut Ui, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    let Some(state) = view.vault else {
        no_vault(ui, view, actions);
        return;
    };

    ui.add_space(8.0);
    tab_strip(ui, view, actions);
    ui.add_space(6.0);
    match view.session.sidebar_tab {
        SidebarTab::Files => {}
        SidebarTab::Tags => return tags_view(ui, p, state, actions),
        SidebarTab::Bookmarks => return bookmarks_view(ui, view, state, actions),
        SidebarTab::Search => return super::search::show(ui, view, state, actions),
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(4.0);
        section_label(ui, p, "Explorador");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(
                ui,
                p,
                Icon::Refresh,
                &tip(view, ui, &Action::RescanVault, "Volver a escanear"),
                false,
            )
            .clicked()
            {
                actions.push(Action::RescanVault);
            }
            if icon_button(ui, p, Icon::CollapseAll, "Contraer todo", false).clicked() {
                actions.push(Action::CollapseAll);
            }
            if icon_button(ui, p, Icon::FolderPlus, "Nueva carpeta", false).clicked() {
                actions.push(Action::NewFolderDialog(None));
            }
            let new_note = Action::NewNote {
                parent: None,
                name: None,
            };
            if icon_button(
                ui,
                p,
                Icon::NotePlus,
                &tip(view, ui, &new_note, "Nueva nota"),
                false,
            )
            .clicked()
            {
                actions.push(new_note);
            }
        });
    });
    ui.add_space(2.0);

    let Some(tree) = &state.tree else {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            if state.is_scanning() {
                ui.spinner();
                ui.label(RichText::new("Leyendo vault…").color(p.text_muted));
            } else {
                ui.label(RichText::new("No se pudo leer el vault").color(p.danger));
            }
        });
        return;
    };

    if tree.root.children.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("El vault está vacío").color(p.text_muted));
            ui.add_space(6.0);
            if primary_button(ui, p, "Crear una nota").clicked() {
                actions.push(Action::NewNote {
                    parent: None,
                    name: None,
                });
            }
        });
        return;
    }

    let rows = tree.visible_rows(|path| state.expanded.contains(path));
    let active = view.workspace.active_path();
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("explorer")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
            for &(depth, node) in &rows[range] {
                let expanded = node.is_folder() && state.expanded.contains(&node.path);
                let selected = active == Some(&node.path);
                let response = tree_row(ui, p, node, depth, expanded, selected);
                if response.clicked() {
                    actions.push(if node.is_folder() {
                        Action::ToggleFolder(node.path.clone())
                    } else {
                        Action::Open(node.path.clone())
                    });
                }
                handle_drag_and_drop(ui, p, node, &response, actions);
                response.context_menu(|ui| row_menu(ui, view, node, expanded, actions));
            }
        });
}

fn tip(view: &View<'_>, ui: &Ui, action: &Action, label: &str) -> String {
    match view.keymap.shortcut_text(ui.ctx(), action) {
        Some(s) => format!("{label} ({s})"),
        None => label.to_owned(),
    }
}

fn no_vault(ui: &mut Ui, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("Ningún vault abierto").color(p.text_muted));
        ui.add_space(8.0);
        if primary_button(ui, p, "Abrir vault…").clicked() {
            actions.push(Action::OpenVaultDialog);
        }
    });
}

fn handle_drag_and_drop(
    ui: &Ui,
    p: &Palette,
    node: &TreeNode,
    response: &egui::Response,
    actions: &mut Actions,
) {
    response.dnd_set_drag_payload(DragEntry(node.path.clone()));
    if response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if let Some(pointer) = ui.ctx().pointer_interact_pos() {
            let painter = ui
                .ctx()
                .layer_painter(LayerId::new(Order::Tooltip, Id::unique("explorer-drag")));
            let text = painter.layout_no_wrap(
                node.display_name().to_owned(),
                FontId::proportional(13.0),
                p.text,
            );
            let rect = Rect::from_min_size(
                pointer + Vec2::new(14.0, 6.0),
                text.size() + Vec2::new(16.0, 8.0),
            );
            painter.rect_filled(rect, 6.0, p.surface);
            painter.rect_stroke(
                rect,
                6.0,
                Stroke::new(1.0, p.accent),
                egui::StrokeKind::Inside,
            );
            painter.galley(rect.min + Vec2::new(8.0, 4.0), text, p.text);
        }
    }
    // Destino: la propia carpeta, o la carpeta que contiene el archivo.
    let target = if node.is_folder() {
        node.path.clone()
    } else {
        node.path.parent().unwrap_or_else(VaultPath::root)
    };
    if let Some(dragged) = response.dnd_hover_payload::<DragEntry>()
        && dragged.0 != node.path
    {
        ui.painter().rect_stroke(
            response.rect.shrink(1.0),
            5.0,
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(dragged) = response.dnd_release_payload::<DragEntry>() {
        let source = &dragged.0;
        let current_parent = source.parent().unwrap_or_else(VaultPath::root);
        if *source != target && current_parent != target {
            actions.push(Action::Move {
                path: source.clone(),
                to_folder: target,
            });
        }
    }
}

fn row_menu(ui: &mut Ui, view: &View<'_>, node: &TreeNode, expanded: bool, actions: &mut Actions) {
    let p = view.palette;
    ui.set_min_width(200.0);
    let mut item = |ui: &mut Ui, label: &str, action: Action| {
        if ui.button(label).clicked() {
            actions.push(action);
        }
    };
    if node.is_folder() {
        item(
            ui,
            if expanded { "Contraer" } else { "Expandir" },
            Action::ToggleFolder(node.path.clone()),
        );
        ui.separator();
        item(
            ui,
            "Nueva nota aquí",
            Action::NewNote {
                parent: Some(node.path.clone()),
                name: None,
            },
        );
        item(
            ui,
            "Nueva carpeta aquí…",
            Action::NewFolderDialog(Some(node.path.clone())),
        );
    } else {
        item(ui, "Abrir", Action::Open(node.path.clone()));
        let favorite = view
            .vault
            .and_then(|s| view.session.bookmarks.get(s.vault.root()))
            .is_some_and(|b| b.is_favorite(&node.path));
        item(
            ui,
            if favorite {
                "Quitar de favoritos"
            } else {
                "Añadir a favoritos"
            },
            Action::ToggleFavorite(Some(node.path.clone())),
        );
    }
    ui.separator();
    item(
        ui,
        "Renombrar…",
        Action::RenameDialog(Some(node.path.clone())),
    );
    item(ui, "Mover a…", Action::MoveDialog(Some(node.path.clone())));
    if ui.button("Copiar ruta relativa").clicked() {
        ui.ctx().copy_text(node.path.as_str().to_owned());
    }
    ui.separator();
    if ui
        .button(RichText::new("Eliminar…").color(p.danger))
        .clicked()
    {
        actions.push(Action::DeleteDialog(Some(node.path.clone())));
    }
}

/// Fila del árbol pintada a mano: guías de sangría, chevron, icono y nombre
/// truncado con elipsis.
fn tree_row(
    ui: &mut Ui,
    p: &Palette,
    node: &TreeNode,
    depth: usize,
    expanded: bool,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_HEIGHT),
        Sense::click_and_drag(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    let row = rect.shrink2(Vec2::new(4.0, 1.0));
    if selected {
        painter.rect_filled(row, 5.0, p.selection_bg);
    } else if response.hovered() {
        painter.rect_filled(row, 5.0, p.hover);
    }

    let base_x = rect.left() + 10.0;
    for level in 0..depth {
        let x = base_x + level as f32 * INDENT + 4.0;
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0, p.border),
        );
    }

    let x = base_x + depth as f32 * INDENT;
    let cy = rect.center().y;
    if node.is_folder() {
        let chevron = if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let r = Rect::from_center_size(Pos2::new(x + 4.0, cy), Vec2::splat(12.0));
        icons::paint(&painter, r, chevron, p.text_faint);
    }

    let (icon, icon_color) = icon_for(node, expanded, p);
    let r = Rect::from_center_size(Pos2::new(x + 20.0, cy), Vec2::splat(14.0));
    icons::paint(&painter, r, icon, icon_color);

    let text_x = x + 36.0;
    let text_color = if selected { p.text } else { p.text_muted };
    let mut job = LayoutJob::single_section(
        node.display_name().to_owned(),
        TextFormat::simple(FontId::proportional(13.5), text_color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - text_x - 8.0).max(0.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let pos = Pos2::new(text_x, cy - galley.size().y / 2.0);
    painter.galley(pos, galley, text_color);

    response.on_hover_text_at_pointer(node.path.as_str())
}

pub(super) fn icon_for(node: &TreeNode, expanded: bool, p: &Palette) -> (Icon, Color32) {
    match node.kind {
        EntryKind::Folder if expanded => (Icon::FolderOpen, p.folder),
        EntryKind::Folder => (Icon::Folder, p.folder),
        EntryKind::Note => (Icon::Note, p.text_faint),
        EntryKind::Attachment => (attachment_icon(&node.path), p.text_faint),
    }
}

pub(super) fn attachment_icon(path: &VaultPath) -> Icon {
    if is_image_name(path.file_name()) || path.extension().as_deref() == Some("svg") {
        Icon::Image
    } else {
        Icon::File
    }
}

// ------------------------------------------------------------ pestañas

fn tab_strip(ui: &mut Ui, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    let current = view.session.sidebar_tab;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(4.0);
        // La búsqueda va como icono para que las cuatro pestañas quepan en
        // una barra estrecha.
        let searching = current == SidebarTab::Search;
        let tooltip = tip(view, ui, &Action::ShowSearch, "Buscar en el vault");
        let (rect, response) = ui.allocate_exact_size(Vec2::new(28.0, 24.0), Sense::click());
        if searching || response.hovered() {
            ui.painter()
                .rect_filled(rect, 6.0, if searching { p.surface } else { p.hover });
        }
        let color = if searching { p.text } else { p.text_muted };
        icons::paint(ui.painter(), rect.shrink(6.0), Icon::Search, color);
        if response.on_hover_text(tooltip).clicked() {
            actions.push(Action::ShowSearch);
        }
        for (tab, label) in [
            (SidebarTab::Files, "Archivos"),
            (SidebarTab::Tags, "Etiquetas"),
            (SidebarTab::Bookmarks, "Favoritos"),
        ] {
            let active = tab == current;
            let text =
                RichText::new(label)
                    .size(12.5)
                    .color(if active { p.text } else { p.text_muted });
            let button = egui::Button::new(text)
                .fill(if active {
                    p.surface
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(Stroke::NONE)
                .corner_radius(6);
            if ui.add(button).clicked() && !active {
                actions.push(Action::SetSidebarTab(tab));
            }
        }
    });
}

/// Lista de etiquetas del vault o, con un filtro, las notas que la llevan.
fn tags_view(ui: &mut Ui, p: &Palette, state: &VaultState, actions: &mut Actions) {
    let Some(graph) = &state.graph else {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.spinner();
            ui.label(RichText::new("Indexando…").color(p.text_muted));
        });
        return;
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    match &state.tag_filter {
        None => {
            let tags = graph.tags();
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                section_label(ui, p, &format!("Etiquetas  {}", tags.len()));
            });
            ui.add_space(4.0);
            if tags.is_empty() {
                ui.add_space(4.0);
                empty_hint(ui, p, "  Ninguna nota tiene etiquetas todavía.");
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("tags")
                .auto_shrink([false, false])
                .show_rows(ui, ROW_HEIGHT, tags.len(), |ui, range| {
                    for tag in &tags[range] {
                        let response = list_row(
                            ui,
                            p,
                            Icon::Dot,
                            p.link,
                            &format!("#{}", tag.name),
                            p.text,
                            Some(&tag.count.to_string()),
                        );
                        if response.clicked() {
                            actions.push(Action::FilterByTag(Some(tag.key.clone())));
                        }
                    }
                });
        }
        Some(key) => {
            let notes = graph.notes_with_tag(key);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                if icon_button(ui, p, Icon::ArrowLeft, "Todas las etiquetas", false).clicked() {
                    actions.push(Action::FilterByTag(None));
                }
                ui.label(RichText::new(format!("#{key}")).color(p.link).strong());
                ui.label(
                    RichText::new(format!("{} notas", notes.len()))
                        .small()
                        .color(p.text_faint),
                );
            });
            ui.add_space(4.0);
            if notes.is_empty() {
                empty_hint(ui, p, "  Ninguna nota tiene esta etiqueta.");
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt(("tag-notes", key))
                .auto_shrink([false, false])
                .show_rows(ui, ROW_HEIGHT, notes.len(), |ui, range| {
                    for path in &notes[range] {
                        let folder = path.parent().filter(|f| !f.is_root());
                        let response = list_row(
                            ui,
                            p,
                            Icon::Note,
                            p.text_faint,
                            path.file_stem(),
                            p.text,
                            folder.as_ref().map(VaultPath::as_str),
                        )
                        .on_hover_text(path.as_str());
                        if response.clicked() {
                            actions.push(Action::Open((*path).clone()));
                        }
                    }
                });
        }
    }
}

/// Favoritos y notas abiertas recientemente (las que ya no existen se omiten).
fn bookmarks_view(ui: &mut Ui, view: &View<'_>, state: &VaultState, actions: &mut Actions) {
    let p = view.palette;
    let bookmarks = view.session.bookmarks.get(state.vault.root());
    let exists = |path: &&VaultPath| state.tree.as_ref().is_none_or(|t| t.find(path).is_some());
    let favorites: Vec<&VaultPath> = bookmarks
        .map(|b| b.favorites.iter().filter(exists).collect())
        .unwrap_or_default();
    let recent: Vec<&VaultPath> = bookmarks
        .map(|b| b.recent.iter().filter(exists).collect())
        .unwrap_or_default();
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("bookmarks")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (title, list, hint) in [
                (
                    "Favoritos",
                    &favorites,
                    "  Clic derecho en una nota › Añadir a favoritos.",
                ),
                ("Recientes", &recent, "  Aún no has abierto ninguna nota."),
            ] {
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    section_label(ui, p, title);
                });
                ui.add_space(4.0);
                if list.is_empty() {
                    empty_hint(ui, p, hint);
                }
                for path in list.iter() {
                    let icon = if is_image_name(path.file_name()) {
                        Icon::Image
                    } else {
                        Icon::Note
                    };
                    let name = if crate::core::vault::is_note_name(path.file_name()) {
                        path.file_stem()
                    } else {
                        path.file_name()
                    };
                    let response = list_row(ui, p, icon, p.text_faint, name, p.text, None)
                        .on_hover_text(path.as_str());
                    if response.clicked() {
                        actions.push(Action::Open((*path).clone()));
                    }
                    response.context_menu(|ui| {
                        if ui.button("Abrir").clicked() {
                            actions.push(Action::Open((*path).clone()));
                        }
                        let label = if favorites.contains(path) {
                            "Quitar de favoritos"
                        } else {
                            "Añadir a favoritos"
                        };
                        if ui.button(label).clicked() {
                            actions.push(Action::ToggleFavorite(Some((*path).clone())));
                        }
                    });
                }
                ui.add_space(12.0);
            }
        });
}
