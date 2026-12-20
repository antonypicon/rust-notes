//! Barra superior: paneles, navegación atrás/adelante, menú del vault, ruta
//! de la nota activa y acceso a la paleta de comandos.

use eframe::egui::{self, Align, Layout, RichText, Ui};

use super::icons::Icon;
use super::widgets::icon_button;
use super::{Actions, View};
use crate::commands::Action;

pub fn show(ui: &mut Ui, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        button(
            ui,
            view,
            actions,
            Icon::SidebarLeft,
            Action::ToggleLeftPanel,
            view.panels.left,
            true,
        );
        ui.add_space(2.0);
        let history = &view.workspace.history;
        let current = view.workspace.active_path();
        button(
            ui,
            view,
            actions,
            Icon::ArrowLeft,
            Action::GoBack,
            false,
            history.can_go_back(current),
        );
        button(
            ui,
            view,
            actions,
            Icon::ArrowRight,
            Action::GoForward,
            false,
            history.can_go_forward(current),
        );
        ui.add_space(4.0);
        vault_menu(ui, view, actions);

        if let Some(doc) = view.workspace.active() {
            ui.add_space(8.0);
            ui.label(RichText::new("/").color(p.text_faint));
            let mut parts = doc.path.components().peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_none() {
                    ui.label(RichText::new(doc.title()).color(p.text));
                } else {
                    ui.label(RichText::new(part).color(p.text_muted));
                    ui.label(RichText::new("›").color(p.text_faint));
                }
            }
            if doc.is_dirty() {
                ui.label(RichText::new("•").color(p.accent))
                    .on_hover_text("Cambios sin guardar");
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            button(
                ui,
                view,
                actions,
                Icon::SidebarRight,
                Action::ToggleRightPanel,
                view.panels.right,
                true,
            );
            button(
                ui,
                view,
                actions,
                Icon::Search,
                Action::OpenCommandPalette,
                false,
                true,
            );
        });
    });
}

fn button(
    ui: &mut Ui,
    view: &View<'_>,
    actions: &mut Actions,
    icon: Icon,
    action: Action,
    active: bool,
    enabled: bool,
) {
    let label = view.registry.for_action(&action).map_or("", |c| c.label);
    let tip = match view.keymap.shortcut_text(ui.ctx(), &action) {
        Some(s) => format!("{label} ({s})"),
        None => label.to_owned(),
    };
    let clicked = ui
        .add_enabled_ui(enabled, |ui| {
            icon_button(ui, view.palette, icon, &tip, active).clicked()
        })
        .inner;
    if clicked {
        actions.push(action);
    }
}

fn vault_menu(ui: &mut Ui, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    let title = match view.vault {
        Some(v) => RichText::new(v.vault.name()).strong().color(p.text),
        None => RichText::new("Rust Notes").strong().color(p.text),
    };
    ui.menu_button(title, |ui| {
        ui.set_min_width(260.0);
        menu_item(ui, view, actions, Action::OpenVaultDialog);
        menu_item(ui, view, actions, Action::OpenVaultPathDialog);

        let recent: Vec<_> = view
            .session
            .recent_vaults
            .iter()
            .filter(|path| view.vault.is_none_or(|v| v.vault.root() != path.as_path()))
            .collect();
        ui.add_enabled_ui(!recent.is_empty(), |ui| {
            ui.menu_button("Vaults recientes", |ui| {
                for path in recent {
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    let response = ui.button(name).on_hover_text(path.display().to_string());
                    if response.clicked() {
                        actions.push(Action::OpenVault(path.clone()));
                    }
                }
            });
        });

        ui.separator();
        ui.add_enabled_ui(view.vault.is_some(), |ui| {
            menu_item(
                ui,
                view,
                actions,
                Action::NewNote {
                    parent: None,
                    name: None,
                },
            );
            menu_item(ui, view, actions, Action::NewFolderDialog(None));
            menu_item(ui, view, actions, Action::SaveAll);
            menu_item(ui, view, actions, Action::RescanVault);
            menu_item(ui, view, actions, Action::CloseVault);
        });
        ui.separator();
        let autosave = if view.session.preferences.autosave {
            "Autoguardado: activado"
        } else {
            "Autoguardado: desactivado"
        };
        if ui.button(autosave).clicked() {
            actions.push(Action::ToggleAutosave);
        }
        menu_item(ui, view, actions, Action::OpenCommandPalette);
        ui.separator();
        menu_item(ui, view, actions, Action::Quit);
    });
}

fn menu_item(ui: &mut Ui, view: &View<'_>, actions: &mut Actions, action: Action) {
    let label = view.registry.for_action(&action).map_or("?", |c| c.label);
    let mut button = egui::Button::new(label);
    if let Some(shortcut) = view.keymap.shortcut_text(ui.ctx(), &action) {
        button = button.shortcut_text(shortcut);
    }
    if ui.add(button).clicked() {
        actions.push(action);
    }
}
