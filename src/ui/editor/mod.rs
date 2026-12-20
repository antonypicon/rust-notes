//! Vista de un documento abierto: avisos sobre el disco, estados de carga y,
//! según el modo, el editor de código fuente ([`source`]) o la vista previa.
//!
//! El estado de presentación por documento (alturas de línea, posición de la
//! columna visual…) vive en [`EditorViews`], fuera del modelo, porque depende
//! del ancho de la ventana y de las fuentes.

mod find_bar;
mod preview;
mod source;
mod style;

use std::collections::HashMap;
use std::time::SystemTime;

use eframe::egui::{self, Frame, Margin, RichText, Stroke, Ui, Vec2};

pub use source::{SourceOptions, TEXT_COLUMN, editor_id};

use super::Actions;
use super::format;
use super::icons::Icon;
use super::image_cache::{ImageCache, ImageEntry};
use super::theme::Palette;
use super::widgets::{card, icon};
use crate::commands::Action;
use crate::core::TreeNode;
use crate::core::links::LinkResolver;
use crate::core::vault::is_image_name;
use crate::workspace::{DiskState, DocId, DocKind, Document, LoadState, ViewMode};

/// Estado de presentación de los editores abiertos.
#[derive(Debug, Default)]
pub struct EditorViews {
    source: HashMap<DocId, source::SourceViewState>,
    preview: HashMap<DocId, preview::PreviewState>,
    /// Dar el foco al editor activo en cuanto se muestre (una nota grande
    /// puede tardar varios frames en cargar).
    focus_pending: bool,
}

impl EditorViews {
    pub fn request_focus(&mut self) {
        self.focus_pending = true;
    }

    /// Desplaza la vista previa de `doc` hasta su encabezado de primer nivel
    /// número `ordinal` (`None`: al principio).
    pub fn reveal_in_preview(&mut self, doc: DocId, ordinal: Option<usize>) {
        self.preview.entry(doc).or_default().reveal = Some(ordinal);
    }

    /// Olvida el estado de los documentos que ya no están abiertos.
    pub fn retain(&mut self, is_open: impl Fn(DocId) -> bool) {
        self.source.retain(|id, _| is_open(*id));
        self.preview.retain(|id, _| is_open(*id));
    }
}

impl std::fmt::Debug for preview::PreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PreviewState")
    }
}

/// Datos del vault que necesita la vista de un documento.
pub struct DocContext<'a> {
    /// Entrada del árbol del documento (tamaño, fecha) si ya se escaneó.
    pub node: Option<&'a TreeNode>,
    /// Nombres del vault, para resolver enlaces e imágenes.
    pub resolver: Option<&'a LinkResolver>,
    pub images: &'a ImageCache,
}

/// Opciones del área de documento para este frame.
#[derive(Debug, Clone, Copy)]
pub struct DocOptions {
    pub line_numbers: bool,
    /// Es el documento activo (con el área dividida se pintan dos): solo
    /// él atiende las peticiones de foco.
    pub active: bool,
}

pub fn show(
    ui: &mut Ui,
    p: &Palette,
    doc: &mut Document,
    context: &DocContext<'_>,
    views: &mut EditorViews,
    options: DocOptions,
    actions: &mut Actions,
) {
    let active = options.active;
    banners(ui, p, doc, actions);
    // La petición de foco es del documento activo (con el área dividida se
    // pintan dos) y solo espera mientras la nota carga.
    let editing = doc.kind == DocKind::Note && doc.mode == ViewMode::Edit;
    if active && (!editing || matches!(doc.load, LoadState::Failed(_))) {
        views.focus_pending = false;
    }
    match &doc.load {
        LoadState::Loading => {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(RichText::new("Abriendo…").color(p.text_muted));
            });
        }
        LoadState::Failed(err) => {
            let err = err.clone();
            padded(ui, |ui| {
                card(ui, p, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Warning, 16.0, p.danger);
                        ui.label(
                            RichText::new("No se pudo abrir el documento")
                                .strong()
                                .color(p.text),
                        );
                    });
                    ui.label(RichText::new(err).color(p.text_muted));
                    ui.add_space(6.0);
                    if ui.button("Cerrar pestaña").clicked() {
                        actions.push(Action::ForceCloseTab(doc.id));
                    }
                });
            });
        }
        LoadState::Ready => match (doc.kind, doc.mode) {
            (DocKind::Attachment, _) => attachment(ui, p, doc, context, actions),
            (DocKind::Note, ViewMode::Edit) => {
                if doc.editor().find.open {
                    find_bar::show(ui, p, doc, actions);
                }
                let state = views.source.entry(doc.id).or_default();
                let options = SourceOptions {
                    line_numbers: options.line_numbers,
                    request_focus: active && std::mem::take(&mut views.focus_pending),
                };
                source::show(ui, p, doc, state, options, actions);
            }
            (DocKind::Note, ViewMode::Preview) => {
                let state = views.preview.entry(doc.id).or_default();
                preview::show(ui, p, doc, context, state, actions);
            }
        },
    }
}

fn attachment(
    ui: &mut Ui,
    p: &Palette,
    doc: &Document,
    context: &DocContext<'_>,
    actions: &mut Actions,
) {
    padded(ui, |ui| {
        ui.label(RichText::new(doc.title()).size(26.0).strong().color(p.text));
        ui.add_space(6.0);
        let mut meta = vec!["Adjunto".to_owned()];
        if let Some(node) = context.node {
            meta.push(format::bytes(node.size));
            if let Some(m) = node.modified {
                meta.push(format!(
                    "modificado {}",
                    format::relative_time(m, SystemTime::now())
                ));
            }
        }
        if let Some(ImageEntry::Ready { size, .. }) = context.images.get(&doc.path) {
            meta.push(format!("{} × {} px", size.x, size.y));
        }
        ui.label(
            RichText::new(meta.join("  ·  "))
                .small()
                .color(p.text_muted),
        );
        ui.add_space(16.0);
        if !is_image_name(doc.path.file_name()) {
            card(ui, p, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(
                        "No hay vista previa para este tipo de archivo. Está en tu vault y \
                         puedes moverlo, renombrarlo o eliminarlo desde el explorador.",
                    )
                    .color(p.text_muted),
                );
            });
            return;
        }
        match context.images.get(&doc.path) {
            None => {
                actions.push(Action::LoadImage(doc.path.clone()));
                ui.spinner();
            }
            Some(ImageEntry::Loading) => {
                ui.spinner();
            }
            Some(ImageEntry::Failed(err)) => {
                ui.label(
                    RichText::new(format!("No se pudo mostrar la imagen: {err}")).color(p.danger),
                );
            }
            Some(ImageEntry::Ready { texture, size }) => {
                let scale = (ui.available_width() / size.x).min(1.0);
                ui.add(egui::Image::new((texture.id(), *size * scale)));
            }
        }
    });
}

fn padded(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin::symmetric(32, 28))
        .show(ui, |ui| {
            ui.set_max_width(TEXT_COLUMN);
            add(ui);
        });
}

/// Avisos sobre el estado del documento respecto al disco.
fn banners(ui: &mut Ui, p: &Palette, doc: &Document, actions: &mut Actions) {
    let id = doc.id;
    let (color, text, buttons): (_, String, Vec<(&str, Action)>) =
        match (doc.disk, doc.save_error()) {
            (DiskState::Conflict, _) => (
                p.danger,
                "Este archivo cambió fuera de Rust Notes y tienes cambios sin guardar.".into(),
                vec![
                    ("Recargar desde disco", Action::ReloadFromDisk(id)),
                    ("Conservar mi versión", Action::KeepMine(id)),
                ],
            ),
            (DiskState::Deleted, _) => (
                p.danger,
                "El archivo se eliminó o se movió fuera de la aplicación.".into(),
                vec![
                    ("Guardar de nuevo", Action::KeepMine(id)),
                    ("Cerrar pestaña", Action::ForceCloseTab(id)),
                ],
            ),
            (DiskState::InSync, Some(err)) => (
                p.danger,
                format!("No se pudo guardar: {err}"),
                vec![("Reintentar", Action::Save)],
            ),
            _ => return,
        };
    Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.5)))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                icon(ui, Icon::Warning, 16.0, color);
                ui.label(RichText::new(text).color(p.text));
                for (label, action) in buttons {
                    if ui.button(label).clicked() {
                        actions.push(action);
                    }
                }
            });
        });
}
