//! Diálogos de configuración (Ctrl+,) y de recuperación de borradores.
//! Los cambios de preferencias se aplican al momento.

use eframe::egui::{self, RichText, Ui};

use super::icons::Icon;
use super::widgets::{icon, primary_button, section_label};
use super::{Actions, View};
use crate::commands::Action;
use crate::core::VaultPath;
use crate::state::SettingsState;

const BUILTIN_THEMES: [(&str, &str); 3] = [
    ("sistema", "Sistema"),
    ("oscuro", "Oscuro"),
    ("claro", "Claro"),
];

pub fn settings(ui: &mut Ui, view: &View<'_>, state: &mut SettingsState, actions: &mut Actions) {
    let p = view.palette;
    ui.set_width(460.0);
    ui.label(
        RichText::new("Configuración")
            .strong()
            .size(16.0)
            .color(p.text),
    );
    ui.add_space(8.0);
    // Casillas y campos con marco: con el estilo general se confunden con el fondo.
    let inactive = &mut ui.visuals_mut().widgets.inactive;
    inactive.bg_fill = p.panel_bg;
    inactive.bg_stroke = egui::Stroke::new(1.0, p.border);
    let prefs = &mut state.prefs;

    section_label(ui, p, "Apariencia");
    let label = BUILTIN_THEMES
        .iter()
        .find(|(id, _)| *id == prefs.theme)
        .map_or(prefs.theme.as_str(), |(_, l)| l)
        .to_owned();
    ui.horizontal(|ui| {
        ui.label("Tema");
        egui::ComboBox::from_id_salt("settings-theme")
            .selected_text(label)
            .show_ui(ui, |ui| {
                for (id, label) in BUILTIN_THEMES {
                    ui.selectable_value(&mut prefs.theme, id.to_owned(), label);
                }
                for name in &state.themes {
                    ui.selectable_value(&mut prefs.theme, name.clone(), name);
                }
            });
    });
    ui.checkbox(&mut prefs.line_numbers, "Números de línea en el editor");

    ui.add_space(6.0);
    section_label(ui, p, "Guardado");
    ui.horizontal(|ui| {
        ui.checkbox(&mut prefs.autosave, "Autoguardado tras");
        ui.add_enabled(
            prefs.autosave,
            egui::DragValue::new(&mut prefs.autosave_delay_ms)
                .range(200..=60_000)
                .speed(50)
                .suffix(" ms"),
        );
    });
    ui.checkbox(&mut prefs.backups, "Copias de seguridad al guardar")
        .on_hover_text(
            "Antes de sobrescribir una nota se copia la versión anterior a \
             .rust-notes/backups (como mucho una cada 10 minutos, se guardan 10 por nota).",
        );

    ui.add_space(6.0);
    section_label(ui, p, "Archivos de configuración");
    let path_row = |ui: &mut Ui, what: &str, path: &Option<std::path::PathBuf>| {
        let text = path
            .as_ref()
            .map_or("—".to_owned(), |p| p.display().to_string());
        ui.label(RichText::new(what).small().color(p.text_muted));
        ui.add(egui::Label::new(RichText::new(text).monospace().color(p.text)).selectable(true));
    };
    path_row(
        ui,
        "Atajos (\"comando.id\" = \"Ctrl+Shift+K\"):",
        &state.keys_path,
    );
    path_row(ui, "Temas propios (<nombre>.toml):", &state.themes_dir);
    ui.label(
        RichText::new("Los cambios en estos archivos se aplican al reiniciar.")
            .small()
            .color(p.text_faint),
    );
    for err in &state.errors {
        ui.horizontal_wrapped(|ui| {
            icon(ui, Icon::Warning, 13.0, p.danger);
            ui.label(RichText::new(err).small().color(p.danger));
        });
    }

    if state.prefs != view.session.preferences {
        actions.push(Action::SetPreferences(state.prefs.clone()));
    }
    ui.add_space(12.0);
    if primary_button(ui, p, "  Cerrar  ").clicked() {
        ui.close();
    }
}

pub fn recovery(ui: &mut Ui, view: &View<'_>, paths: &[VaultPath], actions: &mut Actions) {
    let p = view.palette;
    ui.set_width(440.0);
    ui.horizontal(|ui| {
        icon(ui, Icon::Warning, 18.0, p.accent);
        ui.label(
            RichText::new("Hay cambios sin guardar de la última sesión")
                .strong()
                .size(16.0)
                .color(p.text),
        );
    });
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "Rust Notes no se cerró correctamente. Se conservaron borradores de estas notas:",
        )
        .color(p.text_muted),
    );
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .max_height(200.0)
        .show(ui, |ui| {
            for path in paths {
                ui.label(RichText::new(format!("• {path}")).color(p.text));
            }
        });
    ui.add_space(6.0);
    ui.label(
        RichText::new("Al recuperarlas se abren con el borrador como cambios sin guardar.")
            .small()
            .color(p.text_faint),
    );
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if primary_button(ui, p, "  Recuperar  ").clicked() {
            actions.push(Action::Recover(true));
        }
        if ui.button("Descartar").clicked() {
            actions.push(Action::Recover(false));
        }
    });
}
