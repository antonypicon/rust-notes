//! Pestaña «Buscar» de la barra lateral: búsqueda global de texto completo.
//!
//! El campo emite [`Action::Search`] en cada cambio; los resultados llegan de
//! forma asíncrona (`VaultState::search`) y se pintan virtualizados. Cada
//! resultado muestra el título, la carpeta y la línea que mejor coincide, y
//! al pulsarlo abre la nota en esa línea.

use eframe::egui::{
    self, Align2, FontId, Key, RichText, Sense, Stroke, TextEdit, Ui, Vec2,
    text::{LayoutJob, TextFormat, TextWrapping},
};

use super::format;
use super::icons::{self, Icon};
use super::theme::Palette;
use super::widgets::empty_hint;
use super::{Actions, View};
use crate::commands::Action;
use crate::search::{SearchHit, Snippet};
use crate::state::VaultState;

const ROW_HEIGHT: f32 = 44.0;

const SYNTAX: &[(&str, &str)] = &[
    ("palabra otra", "todas deben aparecer"),
    ("\"frase exacta\"", "palabras seguidas"),
    ("-palabra", "excluir"),
    ("title:  path:", "solo en el título o la ruta"),
    ("tag:x  #x", "etiqueta (y sus anidadas)"),
    ("modified:7d", "últimos 7 días"),
    ("created:2024-03", "fecha, año o mes"),
    ("modified:>=2024-01-15", "también <, <=, > y a..b"),
];

pub fn show(ui: &mut Ui, view: &View<'_>, state: &VaultState, actions: &mut Actions) {
    let p = view.palette;
    let search = &state.search;

    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let mut text = search.text.clone();
        let field = ui.add(
            TextEdit::singleline(&mut text)
                .id_salt("global-search")
                .hint_text("Buscar en el vault…")
                .desired_width(ui.available_width() - 6.0)
                .margin(Vec2::new(8.0, 5.0)),
        );
        // Ctrl+Shift+F pide el foco incrementando un contador.
        let seen_id = field.id.with("focus-seen");
        let seen: u64 = ui.data(|d| d.get_temp(seen_id)).unwrap_or(0);
        if seen != search.focus {
            ui.data_mut(|d| d.insert_temp(seen_id, search.focus));
            field.request_focus();
        }
        if field.changed() {
            actions.push(Action::Search(text));
        }
        if field.lost_focus()
            && ui.input(|i| i.key_pressed(Key::Enter))
            && let Some(hit) = search.results.as_ref().and_then(|r| r.hits.first())
        {
            actions.push(open(hit));
        }
    });
    ui.add_space(4.0);

    if search.text.trim().is_empty() {
        syntax_help(ui, p);
        return;
    }

    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let status = match (&search.failure, &search.results) {
            (Some(err), _) => RichText::new(err).color(p.danger),
            (None, Some(r)) => {
                let shown = if r.total > r.hits.len() {
                    format!(" (se muestran {})", format::count(r.hits.len()))
                } else {
                    String::new()
                };
                let n = format::count(r.total);
                let noun = if r.total == 1 {
                    "resultado"
                } else {
                    "resultados"
                };
                RichText::new(format!(
                    "{n} {noun}{shown} · {}",
                    format::duration(r.elapsed)
                ))
                .color(p.text_faint)
            }
            (None, None) => RichText::new("Buscando…").color(p.text_faint),
        };
        ui.label(status.small());
        if search.pending {
            ui.add(egui::Spinner::new().size(10.0));
        }
    });
    for error in &search.errors {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(error).small().color(p.danger));
        });
    }
    if matches!(state.index, crate::state::IndexStatus::Starting) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            empty_hint(ui, p, "Indexando: puede que falten notas.");
        });
    }
    ui.add_space(4.0);

    let Some(results) = &search.results else {
        return;
    };
    if results.hits.is_empty() && !search.pending {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| empty_hint(ui, p, "Sin resultados"));
        return;
    }
    let active = view.workspace.active_path();
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("search-results")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, results.hits.len(), |ui, range| {
            for hit in &results.hits[range] {
                let response = result_row(ui, p, hit, active == Some(&hit.path));
                if response.clicked() {
                    actions.push(open(hit));
                }
            }
        });
}

fn open(hit: &SearchHit) -> Action {
    Action::OpenAt {
        path: hit.path.clone(),
        line: hit.snippet.as_ref().map_or(0, |s| s.line),
    }
}

fn syntax_help(ui: &mut Ui, p: &Palette) {
    ui.add_space(6.0);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            empty_hint(
                ui,
                p,
                "Busca en el título, el nombre y el contenido de las notas.",
            );
            ui.add_space(6.0);
            egui::Grid::new("search-syntax")
                .num_columns(2)
                .spacing(Vec2::new(10.0, 4.0))
                .show(ui, |ui| {
                    for (example, meaning) in SYNTAX {
                        ui.label(
                            RichText::new(*example)
                                .monospace()
                                .size(11.5)
                                .color(p.text_muted),
                        );
                        ui.label(RichText::new(*meaning).size(11.5).color(p.text_faint));
                        ui.end_row();
                    }
                });
        });
}

fn result_row(ui: &mut Ui, p: &Palette, hit: &SearchHit, active: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    if active {
        painter.rect_filled(rect.shrink2(Vec2::new(2.0, 1.0)), 5.0, p.selection_bg);
    } else if response.hovered() {
        painter.rect_filled(rect.shrink2(Vec2::new(2.0, 1.0)), 5.0, p.hover);
    }
    let left = rect.left() + 28.0;
    let right = rect.right() - 8.0;
    let top = rect.top() + 5.0;
    icons::paint(
        &painter,
        egui::Rect::from_min_size(egui::pos2(rect.left() + 9.0, top + 2.0), Vec2::splat(13.0)),
        Icon::Note,
        p.text_muted,
    );

    // Carpeta a la derecha (atenuada), título a la izquierda.
    let folder = hit
        .path
        .parent()
        .filter(|f| !f.is_root())
        .map(|f| f.as_str().to_owned());
    let mut title_right = right;
    if let Some(folder) = folder {
        let mut job =
            LayoutJob::simple_singleline(folder, FontId::proportional(11.0), p.text_faint);
        job.wrap = TextWrapping::truncate_at_width((right - left) * 0.45);
        let galley = painter.layout_job(job);
        let pos = egui::pos2(right - galley.size().x, top + 1.0);
        title_right = pos.x - 8.0;
        painter.galley(pos, galley, p.text_faint);
    }
    let title = if hit.title.is_empty() {
        hit.path.file_stem()
    } else {
        &hit.title
    };
    let mut job =
        LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(13.0), p.text);
    job.wrap = TextWrapping::truncate_at_width((title_right - left).max(10.0));
    painter.galley(egui::pos2(left, top), painter.layout_job(job), p.text);

    match &hit.snippet {
        Some(snippet) => {
            let mut job = snippet_job(p, snippet);
            job.wrap = TextWrapping::truncate_at_width((right - left).max(10.0));
            painter.galley(
                egui::pos2(left, top + 19.0),
                painter.layout_job(job),
                p.text_muted,
            );
        }
        None => {
            painter.text(
                egui::pos2(left, top + 19.0),
                Align2::LEFT_TOP,
                "Nota vacía",
                FontId::proportional(11.5),
                p.text_faint,
            );
        }
    }
    if let Some(modified) = hit.modified {
        response.on_hover_text(format!(
            "{}\nModificada: {}",
            hit.path,
            crate::core::date::format_date(modified)
        ))
    } else {
        response.on_hover_text(hit.path.as_str())
    }
}

/// Fragmento con las coincidencias resaltadas.
fn snippet_job(p: &Palette, snippet: &Snippet) -> LayoutJob {
    let font = FontId::proportional(11.5);
    let plain = TextFormat::simple(font.clone(), p.text_muted);
    let marked = TextFormat {
        color: p.text_strong,
        background: p.highlight_bg,
        underline: Stroke::NONE,
        ..TextFormat::simple(font, p.text_strong)
    };
    let mut job = LayoutJob::default();
    let text = &snippet.text;
    let mut at = 0;
    for range in &snippet.highlights {
        if range.start < at || range.end > text.len() {
            continue;
        }
        job.append(&text[at..range.start], 0.0, plain.clone());
        job.append(&text[range.clone()], 0.0, marked.clone());
        at = range.end;
    }
    job.append(&text[at..], 0.0, plain);
    job
}
