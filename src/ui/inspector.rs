//! Panel derecho: conocimiento del documento activo (propiedades, etiquetas,
//! tabla de contenidos, enlaces salientes, backlinks, notas relacionadas),
//! información del documento y del vault.
//!
//! Los datos del documento vienen de su análisis en segundo plano (refleja
//! el texto sin guardar); los del vault, de la instantánea del índice.
//! Editar una propiedad emite [`Action::SetProperty`]: el texto de los
//! campos mientras se escribe vive en la memoria temporal de egui, como el
//! de cualquier campo de texto.

use std::collections::HashSet;
use std::time::SystemTime;

use eframe::egui::{self, Id, Key, RichText, Ui};

use super::format;
use super::icons::Icon;
use super::theme::Palette;
use super::widgets::{
    empty_hint, hairline, icon_button, list_row, panel_section, property_grid, section_label,
};
use super::{Actions, View};
use crate::commands::Action;
use crate::core::VaultPath;
use crate::core::analysis::{LinkKind, NoteAnalysis};
use crate::core::frontmatter::{FrontMatter, PropValue};
use crate::core::links::Resolution;
use crate::core::vault::is_image_name;
use crate::state::{IndexStatus, ScanStatus, VaultState};
use crate::workspace::{DocKind, Document};

/// Máximo de filas en listas potencialmente largas (enlaces rotos).
const MAX_ROWS: usize = 200;

pub fn show(ui: &mut Ui, view: &View<'_>, actions: &mut Actions) {
    let p = view.palette;
    egui::ScrollArea::vertical()
        .id_salt("inspector")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(10.0);
            let Some(state) = view.vault else {
                section_label(ui, p, "Información");
                ui.add_space(4.0);
                ui.label(RichText::new("Abre un vault para ver sus detalles.").color(p.text_faint));
                return;
            };
            match view.workspace.active() {
                None => {
                    section_label(ui, p, "Documento");
                    ui.add_space(4.0);
                    ui.label(RichText::new("Ninguna nota abierta").color(p.text_faint));
                    ui.add_space(10.0);
                }
                Some(doc) => {
                    if doc.kind == DocKind::Note && doc.is_ready() {
                        match doc.analysis() {
                            Some((_, analysis)) => knowledge(ui, p, state, doc, analysis, actions),
                            None => {
                                ui.add_space(8.0);
                                ui.vertical_centered(|ui| ui.spinner());
                            }
                        }
                    } else if doc.kind == DocKind::Attachment {
                        backlinks(ui, p, state, &doc.path, actions);
                    }
                    document_info(ui, p, state, doc, actions);
                }
            }
            ui.add_space(4.0);
            hairline(ui, p);
            ui.add_space(10.0);
            vault_info(ui, view, state, actions);
        });
}

fn knowledge(
    ui: &mut Ui,
    p: &Palette,
    state: &VaultState,
    doc: &Document,
    analysis: &NoteAnalysis,
    actions: &mut Actions,
) {
    let fm = analysis.frontmatter.as_ref();
    let count = fm.map_or(0, |f| f.properties.len());
    panel_section(ui, p, "props", "Propiedades", Some(count), |ui| {
        properties(ui, p, doc, fm, actions);
    });

    panel_section(
        ui,
        p,
        "tags",
        "Etiquetas",
        Some(analysis.tags.len()),
        |ui| {
            if analysis.tags.is_empty() {
                empty_hint(ui, p, "Sin etiquetas. Escribe #etiqueta o añade «tags».");
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                for tag in &analysis.tags {
                    let chip =
                        egui::Button::new(RichText::new(format!("#{tag}")).small().color(p.link))
                            .fill(p.tag_bg)
                            .corner_radius(10);
                    if ui
                        .add(chip)
                        .on_hover_text("Ver notas con esta etiqueta")
                        .clicked()
                    {
                        actions.push(Action::FilterByTag(Some(tag.clone())));
                    }
                }
            });
        },
    );

    panel_section(ui, p, "toc", "Tabla de contenidos", None, |ui| {
        if analysis.headings.is_empty() {
            empty_hint(ui, p, "Sin encabezados.");
        }
        for heading in &analysis.headings {
            ui.horizontal(|ui| {
                ui.add_space(f32::from(heading.level.saturating_sub(1)) * 12.0);
                let color = if heading.level <= 2 {
                    p.text
                } else {
                    p.text_muted
                };
                let label = egui::Label::new(RichText::new(&heading.text).color(color))
                    .truncate()
                    .sense(egui::Sense::click());
                let response = ui.add(label);
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() {
                    actions.push(Action::GoToHeading {
                        doc: doc.id,
                        line: heading.line,
                    });
                }
            });
        }
    });

    outgoing(ui, p, state, doc, analysis, actions);
    backlinks(ui, p, state, &doc.path, actions);

    if let Some(graph) = &state.graph {
        let props: Vec<(String, PropValue)> = fm
            .iter()
            .flat_map(|f| &f.properties)
            .map(|p| (p.key.clone(), p.value.clone()))
            .collect();
        let similar = graph.similar(&doc.path, &analysis.tags, &props, 8);
        panel_section(
            ui,
            p,
            "similar",
            "Notas relacionadas",
            Some(similar.len()),
            |ui| {
                if similar.is_empty() {
                    empty_hint(ui, p, "Ninguna nota comparte etiquetas ni propiedades.");
                }
                for s in &similar {
                    let response = list_row(
                        ui,
                        p,
                        Icon::Note,
                        p.text_faint,
                        s.path.file_stem(),
                        p.text,
                        Some(&format!("{}", s.score)),
                    )
                    .on_hover_text(format!(
                        "{}\nEn común: {}",
                        s.path,
                        s.shared.join(", ")
                    ));
                    if response.clicked() {
                        actions.push(Action::Open(s.path.clone()));
                    }
                }
            },
        );
    }
}

/// Enlaces de la nota sin repetir destino, con los rotos marcados.
fn outgoing(
    ui: &mut Ui,
    p: &Palette,
    state: &VaultState,
    doc: &Document,
    analysis: &NoteAnalysis,
    actions: &mut Actions,
) {
    let mut seen = HashSet::new();
    let rows: Vec<_> = analysis
        .links
        .iter()
        .filter_map(|link| {
            let resolved = state.resolver.resolve(&doc.path, link.kind, &link.target);
            let key = match resolved.best() {
                Some(path) => path.as_str().to_owned(),
                None => format!("\u{0}{}", link.target.to_lowercase()),
            };
            seen.insert(key).then_some((link, resolved))
        })
        .collect();
    panel_section(
        ui,
        p,
        "outgoing",
        "Enlaces salientes",
        Some(rows.len()),
        |ui| {
            if rows.is_empty() {
                empty_hint(ui, p, "Esta nota no enlaza a otras.");
            }
            for (link, resolved) in rows {
                let response = match resolved.best() {
                    Some(path) => {
                        let icon = if is_image_name(path.file_name()) {
                            Icon::Image
                        } else {
                            Icon::Note
                        };
                        let detail =
                            matches!(resolved, Resolution::Ambiguous(_)).then_some("ambiguo");
                        list_row(
                            ui,
                            p,
                            icon,
                            p.text_faint,
                            display_name(path),
                            p.text,
                            detail,
                        )
                        .on_hover_text(path.as_str())
                    }
                    None => list_row(
                        ui,
                        p,
                        Icon::Warning,
                        p.danger,
                        &link.target,
                        p.text_muted,
                        Some("no existe"),
                    )
                    .on_hover_text("Clic para crear la nota"),
                };
                if response.clicked() {
                    match resolved.best() {
                        Some(path) => actions.push(Action::Open(path.clone())),
                        None => actions.push(Action::OpenLink {
                            from: doc.id,
                            target: link.target.clone(),
                            wiki: link.kind == LinkKind::Wiki,
                        }),
                    }
                }
            }
        },
    );
}

fn backlinks(
    ui: &mut Ui,
    p: &Palette,
    state: &VaultState,
    path: &VaultPath,
    actions: &mut Actions,
) {
    let Some(graph) = &state.graph else {
        panel_section(ui, p, "backlinks", "Backlinks", None, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                empty_hint(ui, p, "Indexando el vault…");
            });
        });
        return;
    };
    let list = graph.backlinks(path);
    panel_section(ui, p, "backlinks", "Backlinks", Some(list.len()), |ui| {
        if list.is_empty() {
            empty_hint(ui, p, "Ninguna nota enlaza aquí.");
        }
        for b in list {
            let detail = (b.lines.len() > 1).then(|| format!("×{}", b.lines.len()));
            let response = list_row(
                ui,
                p,
                Icon::Note,
                p.text_faint,
                display_name(&b.source),
                p.text,
                detail.as_deref(),
            )
            .on_hover_text(format!("{} · línea {}", b.source, b.lines[0] + 1));
            if response.clicked() {
                actions.push(Action::OpenAt {
                    path: b.source.clone(),
                    line: b.lines[0],
                });
            }
        }
    });
}

fn display_name(path: &VaultPath) -> &str {
    if crate::core::vault::is_note_name(path.file_name()) {
        path.file_stem()
    } else {
        path.file_name()
    }
}

// ------------------------------------------------------------ propiedades

/// Claves cuyo valor es una lista aunque esté escrito como texto.
fn list_key(key: &str) -> bool {
    matches!(
        key.to_lowercase().as_str(),
        "tags" | "aliases" | "cssclasses"
    )
}

fn properties(
    ui: &mut Ui,
    p: &Palette,
    doc: &Document,
    fm: Option<&FrontMatter>,
    actions: &mut Actions,
) {
    /// Ancho de la columna de nombres.
    const KEY_WIDTH: f32 = 64.0;
    for prop in fm.iter().flat_map(|f| &f.properties) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.allocate_ui_with_layout(
                egui::vec2(KEY_WIDTH, 22.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(KEY_WIDTH);
                    ui.add(
                        egui::Label::new(RichText::new(&prop.key).small().color(p.text_faint))
                            .truncate(),
                    )
                    .on_hover_text(&prop.key);
                },
            );
            // El resto del ancho, menos el botón de quitar.
            let width = (ui.available_width() - 32.0).max(40.0);
            ui.allocate_ui(egui::vec2(width, 22.0), |ui| {
                ui.set_width(width);
                match &prop.value {
                    PropValue::Complex(raw) => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(raw).monospace().small().color(p.text_muted),
                            )
                            .truncate(),
                        )
                        .on_hover_text(format!(
                            "{raw}\n\n(Estructura que solo se edita en el texto)"
                        ));
                    }
                    value => {
                        let as_list = value.is_list() || list_key(&prop.key);
                        let id = Id::unique(("prop", doc.id, &prop.key));
                        if let Some(input) = value_field(ui, id, &value.display(), as_list) {
                            actions.push(Action::SetProperty {
                                doc: doc.id,
                                old_key: Some(prop.key.clone()),
                                key: prop.key.clone(),
                                value: PropValue::from_input(&input, as_list),
                            });
                        }
                    }
                }
            });
            if icon_button(ui, p, Icon::Close, "Quitar propiedad", false).clicked() {
                actions.push(Action::RemoveProperty {
                    doc: doc.id,
                    key: prop.key.clone(),
                });
            }
        });
    }
    new_property(ui, p, doc, actions);
}

/// Campo de una línea que confirma al pulsar Intro o salir y cancela con
/// Escape. Devuelve el texto confirmado si cambió.
fn value_field(ui: &mut Ui, id: Id, current: &str, as_list: bool) -> Option<String> {
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let hint = if as_list { "a, b, c" } else { "vacío" };
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
    if response.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if response.lost_focus() {
        ui.data_mut(|d| d.remove_temp::<String>(id));
        let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
        return (!cancelled && text.trim() != current).then_some(text);
    }
    if !response.has_focus() {
        // Sin edición en curso, el campo muestra siempre el valor actual.
        ui.data_mut(|d| d.remove_temp::<String>(id));
    }
    None
}

/// Fila para añadir una propiedad: nombre y valor.
fn new_property(ui: &mut Ui, p: &Palette, doc: &Document, actions: &mut Actions) {
    let id = Id::unique(("prop-new", doc.id));
    let Some((mut key, mut value)) = ui.data(|d| d.get_temp::<(String, String)>(id)) else {
        if ui
            .add(
                egui::Button::new(
                    RichText::new("+ Añadir propiedad")
                        .small()
                        .color(p.text_muted),
                )
                .frame(false),
            )
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(id, (String::new(), String::new())));
            ui.memory_mut(|m| m.request_focus(id.with("key")));
        }
        return;
    };
    let mut commit = false;
    let mut cancel = false;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 8.0) / 2.0;
        let k = ui.add(
            egui::TextEdit::singleline(&mut key)
                .id(id.with("key"))
                .hint_text("nombre")
                .desired_width(width),
        );
        let v = ui.add(
            egui::TextEdit::singleline(&mut value)
                .id(id.with("value"))
                .hint_text(if list_key(&key) { "a, b, c" } else { "valor" })
                .desired_width(width),
        );
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        cancel = ui.input(|i| i.key_pressed(Key::Escape)) && (k.lost_focus() || v.lost_focus());
        if k.lost_focus() && enter && !cancel {
            ui.memory_mut(|m| m.request_focus(id.with("value")));
        }
        commit = v.lost_focus() && enter && !key.trim().is_empty();
        // Clic fuera sin nombre: se descarta.
        let editing = k.has_focus() || v.has_focus() || k.lost_focus();
        cancel |= !editing && key.trim().is_empty() && !commit;
    });
    if commit {
        actions.push(Action::SetProperty {
            doc: doc.id,
            old_key: None,
            value: PropValue::from_input(&value, list_key(&key)),
            key: key.trim().to_owned(),
        });
    }
    if commit || cancel {
        ui.data_mut(|d| d.remove_temp::<(String, String)>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, (key, value)));
    }
}

// ------------------------------------------------------------ información

fn document_info(
    ui: &mut Ui,
    p: &Palette,
    state: &VaultState,
    doc: &Document,
    actions: &mut Actions,
) {
    panel_section(ui, p, "doc-info", "Información del documento", None, |ui| {
        let node = state.tree.as_ref().and_then(|t| t.find(&doc.path));
        let mut rows = vec![
            ("Nombre", doc.path.file_name().to_owned()),
            ("Ruta", doc.path.as_str().to_owned()),
        ];
        if doc.kind == DocKind::Note && doc.is_ready() {
            if let Some(title) = doc
                .analysis()
                .and_then(|(_, a)| a.title().map(str::to_owned))
            {
                rows.insert(0, ("Título", title));
            }
            let s = doc.stats();
            rows.push(("Palabras", format::count(s.words)));
            rows.push(("Caracteres", format::count(s.chars)));
            rows.push(("Líneas", format::count(s.lines)));
            let f = doc.format();
            let bom = if f.bom { " con BOM" } else { "" };
            rows.push(("Formato", format!("UTF-8{bom}, {}", f.line_ending.label())));
        }
        // La huella del documento refleja el último guardado; el árbol puede
        // ir un escaneo por detrás.
        let (size, modified) = match doc.fingerprint() {
            Some(fp) => (Some(fp.len), fp.modified),
            None => (node.map(|n| n.size), node.and_then(|n| n.modified)),
        };
        if let Some(size) = size {
            rows.push(("En disco", format::bytes(size)));
        }
        if let Some(m) = modified {
            rows.push(("Modificado", format::relative_time(m, SystemTime::now())));
        }
        property_grid(ui, p, "doc-props", &rows);
        if doc.kind == DocKind::Note && ui.link("Historial de copias…").clicked() {
            actions.push(Action::ShowBackups);
        }
    });
}

fn vault_info(ui: &mut Ui, view: &View<'_>, state: &VaultState, actions: &mut Actions) {
    let p = view.palette;
    panel_section(ui, p, "vault-info", "Vault", None, |ui| {
        let mut rows = vec![
            ("Nombre", state.vault.name().to_owned()),
            ("Ubicación", state.vault.root().display().to_string()),
        ];
        let scan = match &state.scan {
            ScanStatus::Scanning { .. } => "en curso…".to_owned(),
            ScanStatus::Ready { elapsed } => {
                format!("completado en {}", format::duration(*elapsed))
            }
            ScanStatus::Failed(_) => "fallido".to_owned(),
        };
        rows.push(("Escaneo", scan));
        if let Some(tree) = &state.tree {
            rows.push(("Notas", format::count(tree.stats.notes)));
            rows.push(("Adjuntos", format::count(tree.stats.attachments)));
            rows.push(("Tamaño", format::bytes(tree.stats.total_bytes)));
        }
        let index = match (&state.index, &state.graph) {
            (IndexStatus::Failed(err), _) => format!("no disponible: {err}"),
            (IndexStatus::Ready(report), Some(graph)) => {
                let place = if report.persistent {
                    ""
                } else {
                    " (en memoria)"
                };
                format!(
                    "{} notas, {} enlaces{place}",
                    format::count(graph.note_count()),
                    format::count(graph.link_count())
                )
            }
            _ => "indexando…".to_owned(),
        };
        rows.push(("Índice", index));
        if let Some(graph) = &state.graph {
            rows.push(("Etiquetas", format::count(graph.tags().len())));
        }
        let autosave = if view.session.preferences.autosave {
            format!(
                "cada {} s de inactividad",
                view.session.preferences.autosave_delay().as_secs_f32()
            )
        } else {
            "desactivado".to_owned()
        };
        rows.push(("Autoguardado", autosave));
        property_grid(ui, p, "vault-props", &rows);
    });

    if let Some(graph) = &state.graph {
        let broken = graph.broken_links();
        panel_section(ui, p, "broken", "Enlaces rotos", Some(broken.len()), |ui| {
            if broken.is_empty() {
                empty_hint(ui, p, "Todos los enlaces llevan a algún sitio.");
            }
            for b in broken.iter().take(MAX_ROWS) {
                let response = list_row(
                    ui,
                    p,
                    Icon::Warning,
                    p.danger,
                    &b.target,
                    p.text_muted,
                    Some(display_name(&b.source)),
                )
                .on_hover_text(format!("En {} · línea {}", b.source, b.line + 1));
                if response.clicked() {
                    actions.push(Action::OpenAt {
                        path: b.source.clone(),
                        line: b.line,
                    });
                }
            }
            if broken.len() > MAX_ROWS {
                empty_hint(ui, p, &format!("… y {} más", broken.len() - MAX_ROWS));
            }
        });
    }
}
