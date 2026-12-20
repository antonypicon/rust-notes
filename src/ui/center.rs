//! Área central: pestañas y documento activo; sin pestañas, el resumen del
//! vault; sin vault, la bienvenida.

use std::time::SystemTime;

use eframe::egui::{self, Align, Layout, Rect, RichText, Stroke, Ui, UiBuilder, pos2};

use super::format;
use super::icons::Icon;
use super::image_cache::ImageCache;
use super::theme::Palette;
use super::widgets::{card, hairline, icon_button, primary_button, section_label};
use super::{Actions, editor, tabs};
use crate::commands::Action;
use crate::core::{EntryKind, TreeNode};
use crate::keymap::Keymap;
use crate::session::SessionState;
use crate::state::VaultState;
use crate::workspace::Workspace;

/// Ancho máximo de la columna de contenido de las páginas informativas.
const CONTENT_WIDTH: f32 = 720.0;
/// Margen lateral mínimo entre el contenido y los paneles.
const MIN_GUTTER: f32 = 28.0;

/// Datos del área central. A diferencia de [`super::View`], el espacio de
/// trabajo es mutable para el editor provisional.
pub struct CenterView<'a> {
    pub palette: &'a Palette,
    pub keymap: &'a Keymap,
    pub session: &'a SessionState,
    pub vault: Option<&'a VaultState>,
    pub workspace: &'a mut Workspace,
    pub editor_views: &'a mut editor::EditorViews,
    pub images: &'a ImageCache,
    pub doc_options: editor::DocOptions,
}

pub fn show(ui: &mut Ui, view: &mut CenterView<'_>, actions: &mut Actions) {
    let p = view.palette;
    let Some(state) = view.vault else {
        page(ui, |ui| welcome(ui, view, actions));
        return;
    };
    if state.graph_view.open {
        if !view.workspace.docs().is_empty() {
            tabs::show(ui, p, view.workspace, actions);
        }
        super::graph_view::show(ui, p, state, actions);
        return;
    }
    if view.workspace.docs().is_empty() {
        page(ui, |ui| vault_overview(ui, view, state, actions));
        return;
    }
    tabs::show(ui, p, view.workspace, actions);
    let Some((left, right)) = view.workspace.split() else {
        if let Some(id) = view.workspace.active_id() {
            show_doc(ui, view, state, id, actions);
        }
        return;
    };
    // Dos paneles a partes iguales; el que tiene el foco lleva una línea de acento.
    let rect = ui.available_rect_before_wrap();
    let mid = rect.center().x.round();
    let active = view.workspace.active_id();
    for (id, pane) in [
        (left, Rect::from_min_max(rect.min, pos2(mid, rect.max.y))),
        (
            right,
            Rect::from_min_max(pos2(mid + 1.0, rect.min.y), rect.max),
        ),
    ] {
        ui.scope_builder(UiBuilder::new().max_rect(pane), |ui| {
            ui.set_clip_rect(pane);
            show_doc(ui, view, state, id, actions);
        });
        let clicked = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|at| pane.contains(at))
        });
        if clicked && active != Some(id) {
            actions.push(Action::ActivateTab(id));
        }
        if active == Some(id) {
            let bar = Rect::from_min_max(pane.min, pos2(pane.max.x, pane.min.y + 2.0));
            ui.painter().rect_filled(bar, 0.0, p.accent);
        }
    }
    ui.painter()
        .vline(mid + 0.5, rect.y_range(), Stroke::new(1.0, p.border));
    ui.advance_cursor_after_rect(rect);
}

fn show_doc(
    ui: &mut Ui,
    view: &mut CenterView<'_>,
    state: &VaultState,
    id: crate::workspace::DocId,
    actions: &mut Actions,
) {
    let active = view.workspace.active_id() == Some(id);
    let Some(doc) = view.workspace.get_mut(id) else {
        return;
    };
    let node = state.tree.as_ref().and_then(|t| t.find(&doc.path));
    let context = editor::DocContext {
        node,
        resolver: Some(&state.resolver),
        images: view.images,
    };
    editor::show(
        ui,
        view.palette,
        doc,
        &context,
        view.editor_views,
        editor::DocOptions {
            active,
            ..view.doc_options
        },
        actions,
    );
}

/// Página desplazable con una columna centrada que se estrecha con la ventana.
fn page(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .id_salt("center-page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let available = ui.available_width();
            let width = (available - 2.0 * MIN_GUTTER).clamp(0.0, CONTENT_WIDTH);
            let margin = ((available - width) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(40.0);
                    add(ui);
                    ui.add_space(40.0);
                });
            });
        });
}

fn welcome(ui: &mut Ui, view: &CenterView<'_>, actions: &mut Actions) {
    let p = view.palette;
    ui.label(
        RichText::new("Rust Notes")
            .size(34.0)
            .strong()
            .color(p.text),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new("Tus notas en Markdown, enlazadas y siempre en tu disco.")
            .color(p.text_muted),
    );
    ui.add_space(24.0);

    ui.horizontal(|ui| {
        if primary_button(ui, p, "  Abrir carpeta como vault…  ").clicked() {
            actions.push(Action::OpenVaultDialog);
        }
        if let Some(s) = view
            .keymap
            .shortcut_text(ui.ctx(), &Action::OpenVaultDialog)
        {
            ui.label(RichText::new(s).small().color(p.text_faint));
        }
        if ui.button("Escribir la ruta…").clicked() {
            actions.push(Action::OpenVaultPathDialog);
        }
    });

    ui.add_space(32.0);
    section_label(ui, p, "Vaults recientes");
    ui.add_space(4.0);
    if view.session.recent_vaults.is_empty() {
        ui.label(RichText::new("Todavía no has abierto ningún vault.").color(p.text_faint));
        return;
    }
    card(ui, p, |ui| {
        ui.set_width(ui.available_width());
        for (i, path) in view.session.recent_vaults.iter().enumerate() {
            if i > 0 {
                hairline(ui, p);
            }
            ui.horizontal(|ui| {
                let exists = path.is_dir();
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                ui.vertical(|ui| {
                    let title = RichText::new(name).strong();
                    let title = if exists {
                        title.color(p.text)
                    } else {
                        title.color(p.text_faint)
                    };
                    if ui.add_enabled(exists, egui::Link::new(title)).clicked() {
                        actions.push(Action::OpenVault(path.clone()));
                    }
                    let mut detail = path.display().to_string();
                    if !exists {
                        detail.push_str("  (no encontrada)");
                    }
                    ui.label(RichText::new(detail).small().color(p.text_faint));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Close, "Quitar de recientes", false).clicked() {
                        actions.push(Action::ForgetRecentVault(path.clone()));
                    }
                });
            });
        }
    });
}

fn vault_overview(ui: &mut Ui, view: &CenterView<'_>, state: &VaultState, actions: &mut Actions) {
    let p = view.palette;
    ui.label(
        RichText::new(state.vault.name())
            .size(28.0)
            .strong()
            .color(p.text),
    );
    ui.label(
        RichText::new(state.vault.root().display().to_string())
            .small()
            .color(p.text_faint),
    );
    ui.add_space(20.0);

    let Some(tree) = &state.tree else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Leyendo el contenido del vault…").color(p.text_muted));
        });
        return;
    };

    let s = tree.stats;
    let stats = [
        (format::count(s.notes), "notas"),
        (format::count(s.folders), "carpetas"),
        (format::count(s.attachments), "adjuntos"),
        (format::bytes(s.total_bytes), "en disco"),
    ];
    responsive_grid(ui, 120.0, 10.0, &stats, |ui, (value, label)| {
        card(ui, p, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(value).size(22.0).strong().color(p.text));
            ui.label(RichText::new(*label).small().color(p.text_muted));
        });
    });

    ui.add_space(20.0);
    ui.horizontal(|ui| {
        if primary_button(ui, p, "  Nueva nota  ").clicked() {
            actions.push(Action::NewNote {
                parent: None,
                name: None,
            });
        }
        if let Some(s) = view
            .keymap
            .shortcut_text(ui.ctx(), &Action::OpenCommandPalette)
        {
            ui.label(
                RichText::new(format!("o pulsa {s} para buscar y ejecutar comandos"))
                    .small()
                    .color(p.text_faint),
            );
        }
    });

    ui.add_space(28.0);
    section_label(ui, p, "Modificadas recientemente");
    ui.add_space(4.0);
    let recent = recently_modified(&tree.root, 8);
    if recent.is_empty() {
        ui.label(RichText::new("No hay notas en este vault.").color(p.text_faint));
        return;
    }
    let now = SystemTime::now();
    card(ui, p, |ui| {
        ui.set_width(ui.available_width());
        for node in recent {
            ui.horizontal(|ui| {
                if ui
                    .link(RichText::new(node.display_name()).color(p.text))
                    .clicked()
                {
                    actions.push(Action::Open(node.path.clone()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(m) = node.modified {
                        ui.label(
                            RichText::new(format::relative_time(m, now))
                                .small()
                                .color(p.text_faint),
                        );
                    }
                });
            });
        }
    });
}

/// Rejilla que decide cuántas columnas caben según el ancho disponible.
/// (`horizontal_wrapped` no sirve aquí: no puede envolver `Frame`s, cuyo
/// tamaño no se conoce hasta después de pintarlos.)
fn responsive_grid<T>(
    ui: &mut Ui,
    min_cell: f32,
    gap: f32,
    items: &[T],
    mut cell: impl FnMut(&mut Ui, &T),
) {
    let width = ui.available_width();
    let columns =
        (((width + gap) / (min_cell + gap)).floor() as usize).clamp(1, items.len().max(1));
    let cell_width = (width - gap * (columns - 1) as f32) / columns as f32;
    for row in items.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for item in row {
                ui.vertical(|ui| {
                    ui.set_width(cell_width);
                    cell(ui, item);
                });
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

/// Las `n` notas modificadas más recientemente de todo el árbol.
fn recently_modified(root: &TreeNode, n: usize) -> Vec<&TreeNode> {
    fn collect<'a>(node: &'a TreeNode, out: &mut Vec<&'a TreeNode>) {
        for child in &node.children {
            match child.kind {
                EntryKind::Folder => collect(child, out),
                EntryKind::Note => out.push(child),
                EntryKind::Attachment => {}
            }
        }
    }
    let mut notes = Vec::new();
    collect(root, &mut notes);
    notes.sort_by_key(|n| std::cmp::Reverse(n.modified));
    notes.truncate(n);
    notes
}
