//! Barra inferior: estado del vault y avisos a la izquierda; datos del
//! documento activo (modo, palabras, caracteres, líneas, formato, guardado)
//! a la derecha.

use eframe::egui::{Align, Layout, RichText, Ui};

use super::View;
use super::format;
use super::icons::Icon;
use super::widgets::icon;
use crate::state::{NoticeKind, ScanStatus};
use crate::workspace::{DiskState, DocKind, Document, ViewMode};

pub fn show(ui: &mut Ui, view: &View<'_>) {
    let p = view.palette;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        match view.vault {
            None => {
                ui.label(RichText::new("Sin vault").small().color(p.text_faint));
            }
            Some(state) => {
                match &state.scan {
                    ScanStatus::Scanning { .. } => {
                        ui.spinner();
                    }
                    ScanStatus::Failed(err) => {
                        icon(ui, Icon::Dot, 12.0, p.danger).on_hover_text(err);
                    }
                    ScanStatus::Ready { elapsed } => {
                        icon(ui, Icon::Dot, 12.0, p.success)
                            .on_hover_text(format!("Escaneado en {}", format::duration(*elapsed)));
                    }
                }
                if let Some(tree) = &state.tree {
                    let s = tree.stats;
                    ui.label(
                        RichText::new(format!(
                            "{} notas · {} carpetas",
                            format::count(s.notes),
                            format::count(s.folders)
                        ))
                        .small()
                        .color(p.text_muted),
                    );
                }
            }
        }

        if let Some(notice) = view.notice {
            let color = match notice.kind {
                NoticeKind::Info => p.text_muted,
                NoticeKind::Error => p.danger,
            };
            ui.label(RichText::new(&notice.text).small().color(color));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let Some(doc) = view.workspace.active() else {
                return;
            };
            let (state, color) = save_state(doc, view.session.preferences.autosave);
            let color = match color {
                StateColor::Ok => p.text_faint,
                StateColor::Pending => p.accent,
                StateColor::Bad => p.danger,
            };
            ui.label(RichText::new(state).small().color(color));
            if doc.kind == DocKind::Note && doc.is_ready() {
                let f = doc.format();
                let encoding = if f.bom { "UTF-8 BOM" } else { "UTF-8" };
                ui.label(
                    RichText::new(format!("{encoding} · {}", f.line_ending.label()))
                        .small()
                        .color(p.text_faint),
                );
                let s = doc.stats();
                ui.label(
                    RichText::new(format!(
                        "{} palabras · {} caracteres · {} líneas",
                        format::count(s.words),
                        format::count(s.chars),
                        format::count(s.lines)
                    ))
                    .small()
                    .color(p.text_muted),
                );
                let editor = doc.editor();
                let head = editor.selection().head;
                let line = editor.buffer().char_to_line(head);
                let col = head - editor.buffer().line_to_char(line) + 1;
                ui.label(
                    RichText::new(format!("Ln {}, Col {col}", format::count(line + 1)))
                        .small()
                        .color(p.text_muted),
                );
                let mode = match doc.mode {
                    ViewMode::Edit => "Edición",
                    ViewMode::Preview => "Vista previa",
                };
                ui.label(RichText::new(mode).small().color(p.text_faint));
            }
        });
    });
}

enum StateColor {
    Ok,
    Pending,
    Bad,
}

fn save_state(doc: &Document, autosave: bool) -> (&'static str, StateColor) {
    match doc.disk {
        DiskState::Conflict => return ("Conflicto con el disco", StateColor::Bad),
        DiskState::Deleted => return ("Eliminado en disco", StateColor::Bad),
        DiskState::InSync => {}
    }
    if doc.save_error().is_some() {
        ("Error al guardar", StateColor::Bad)
    } else if doc.is_saving() {
        ("Guardando…", StateColor::Pending)
    } else if doc.is_dirty() {
        if autosave {
            ("Sin guardar", StateColor::Pending)
        } else {
            ("Sin guardar (Ctrl+S)", StateColor::Pending)
        }
    } else {
        ("Guardado", StateColor::Ok)
    }
}
