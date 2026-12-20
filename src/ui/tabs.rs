//! Barra de pestañas del área central.
//!
//! Cada pestaña muestra el título de la nota; las modificadas muestran un
//! punto que se convierte en botón de cerrar al pasar el ratón. Clic central
//! también cierra.

use eframe::egui::{
    self, FontId, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2, text::LayoutJob, text::TextFormat,
};

use super::Actions;
use super::icons::{self, Icon};
use super::sidebar::attachment_icon;
use super::theme::Palette;
use super::widgets::icon_button;
use crate::commands::Action;
use crate::workspace::{DiskState, DocKind, Document, ViewMode, Workspace};

pub const TAB_BAR_HEIGHT: f32 = 34.0;
const MIN_TAB: f32 = 96.0;
const MAX_TAB: f32 = 220.0;

pub fn show(ui: &mut Ui, p: &Palette, workspace: &Workspace, actions: &mut Actions) {
    let (bar, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TAB_BAR_HEIGHT),
        Sense::hover(),
    );
    ui.painter().rect_filled(bar, 0.0, p.panel_bg);
    ui.painter().line_segment(
        [
            bar.left_bottom() - Vec2::Y * 0.5,
            bar.right_bottom() - Vec2::Y * 0.5,
        ],
        Stroke::new(1.0, p.border),
    );
    let mut strip = bar.shrink2(Vec2::new(6.0, 0.0));
    // Conmutador edición / vista previa de la nota activa, a la derecha.
    if let Some(doc) = workspace.active().filter(|d| d.kind == DocKind::Note) {
        strip.max.x -= 36.0;
        let slot = Rect::from_center_size(
            Pos2::new(bar.max.x - 22.0, bar.center().y),
            Vec2::splat(26.0),
        );
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(slot));
        let (icon, tip) = match doc.mode {
            ViewMode::Edit => (Icon::Eye, "Vista previa (Ctrl+E)"),
            ViewMode::Preview => (Icon::Pencil, "Editar (Ctrl+E)"),
        };
        if icon_button(&mut right, p, icon, tip, false).clicked() {
            actions.push(Action::ToggleViewMode);
        }
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(strip));
    egui::ScrollArea::horizontal()
        .id_salt("tab-bar")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for doc in workspace.docs() {
                    tab(ui, p, doc, workspace.active_id() == Some(doc.id), actions);
                }
            });
        });
}

fn tab(ui: &mut Ui, p: &Palette, doc: &Document, active: bool, actions: &mut Actions) {
    let font = FontId::proportional(13.0);
    let title_width = ui.fonts_mut(|f| {
        f.layout_no_wrap(doc.title().to_owned(), font.clone(), p.text)
            .size()
            .x
    });
    let width = (title_width + 56.0).clamp(MIN_TAB, MAX_TAB);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, TAB_BAR_HEIGHT - 4.0), Sense::click());
    let rect = rect.translate(Vec2::Y * 2.0);
    let close_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 16.0, rect.center().y),
        Vec2::splat(18.0),
    );
    let close = ui.interact(
        close_rect,
        Id::unique(("tab-close", doc.id)),
        Sense::click(),
    );

    if response.clicked() {
        actions.push(Action::ActivateTab(doc.id));
    }
    if response.middle_clicked() || close.clicked() {
        actions.push(Action::CloseTab(Some(doc.id)));
    }
    let response = response.on_hover_text(doc.path.as_str());

    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let hovered = response.hovered() || close.hovered();
    if active {
        painter.rect_filled(
            rect,
            egui::CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            },
            p.workspace_bg,
        );
        painter.line_segment(
            [
                rect.left_top() + Vec2::new(6.0, 0.5),
                rect.right_top() + Vec2::new(-6.0, 0.5),
            ],
            Stroke::new(2.0, p.accent),
        );
    } else if hovered {
        painter.rect_filled(rect.shrink(2.0), 6.0, p.hover);
    }

    let icon = match doc.kind {
        DocKind::Note => Icon::Note,
        DocKind::Attachment => attachment_icon(&doc.path),
    };
    let icon_color = if doc.disk == DiskState::InSync {
        p.text_faint
    } else {
        p.danger
    };
    icons::paint(
        painter,
        Rect::from_center_size(
            Pos2::new(rect.left() + 16.0, rect.center().y),
            Vec2::splat(13.0),
        ),
        icon,
        icon_color,
    );

    let color = if active { p.text } else { p.text_muted };
    let mut job =
        LayoutJob::single_section(doc.title().to_owned(), TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 56.0);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    painter.galley(
        Pos2::new(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );

    if close.hovered() {
        painter.rect_filled(close_rect.shrink(1.0), 4.0, p.hover);
    }
    if doc.is_dirty() && !hovered {
        painter.circle_filled(close_rect.center(), 3.5, p.accent);
    } else if hovered || active {
        let c = if close.hovered() {
            p.text
        } else {
            p.text_faint
        };
        icons::paint(painter, close_rect.shrink(4.0), Icon::Close, c);
    }
}
