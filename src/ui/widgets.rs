//! Piezas visuales reutilizables con el estilo de Rust Notes.

use eframe::egui::{self, Color32, Response, RichText, Sense, Stroke, Ui, Vec2};

use super::icons::{self, Icon};
use super::theme::Palette;

/// Botón de icono sin marco, con tooltip. Muestra fondo solo al pasar el ratón.
pub fn icon_button(ui: &mut Ui, p: &Palette, icon: Icon, tooltip: &str, active: bool) -> Response {
    let color = if active { p.accent } else { p.text_muted };
    let size = Vec2::splat(26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter().rect_filled(rect, 6.0, p.hover);
        }
        let color = if response.hovered() { p.text } else { color };
        icons::paint(ui.painter(), rect.shrink(5.0), icon, color);
    }
    response.on_hover_text(tooltip)
}

/// Rótulo de sección en mayúsculas pequeñas ("EXPLORADOR").
pub fn section_label(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .small()
            .strong()
            .color(p.text_faint),
    );
}

/// Icono decorativo (no interactivo) de `size` píxeles.
pub fn icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        icons::paint(ui.painter(), rect, icon, color);
    }
    response
}

/// Tabla "clave  valor" para paneles de propiedades. Los valores largos se
/// truncan con elipsis y muestran el texto completo al pasar el ratón.
pub fn property_grid(ui: &mut Ui, p: &Palette, id: &str, rows: &[(&str, String)]) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([12.0, 6.0])
        .min_col_width(72.0)
        .show(ui, |ui| {
            for (key, value) in rows {
                ui.label(RichText::new(*key).color(p.text_faint).small());
                ui.add(egui::Label::new(RichText::new(value).color(p.text)).truncate())
                    .on_hover_text(value);
                ui.end_row();
            }
        });
}

/// Tarjeta con fondo de superficie y borde sutil.
pub fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(8)
        .inner_margin(14)
        .show(ui, add)
        .inner
}

/// Botón de acción principal con el color de acento.
pub fn primary_button(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(p.accent_text).strong())
            .fill(p.accent)
            .corner_radius(6)
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

/// Línea separadora de 1 px con el color de borde.
pub fn hairline(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.border);
}

/// Fila pulsable de una lista del panel (backlinks, etiquetas, recientes):
/// icono, texto principal truncado y un detalle opcional a la derecha.
pub fn list_row(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    icon_color: Color32,
    text: &str,
    text_color: Color32,
    detail: Option<&str>,
) -> Response {
    let height = 24.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        if response.hovered() {
            painter.rect_filled(rect, 5.0, p.hover);
        }
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 12.0, rect.center().y),
            Vec2::splat(14.0),
        );
        icons::paint(&painter, icon_rect, icon, icon_color);
        let font = egui::FontId::proportional(13.0);
        let mut right = rect.right() - 6.0;
        if let Some(detail) = detail {
            let galley = painter.layout_no_wrap(
                detail.to_owned(),
                egui::FontId::proportional(11.5),
                p.text_faint,
            );
            right -= galley.size().x;
            painter.galley(
                egui::pos2(right, rect.center().y - galley.size().y / 2.0),
                galley,
                p.text_faint,
            );
            right -= 8.0;
        }
        let left = rect.left() + 26.0;
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, text_color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(10.0));
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        painter.galley(
            egui::pos2(left, rect.center().y - galley.size().y / 2.0),
            galley,
            text_color,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Sección plegable del panel con título en versalitas y contador.
pub fn panel_section(
    ui: &mut Ui,
    p: &Palette,
    id: &str,
    title: &str,
    count: Option<usize>,
    add: impl FnOnce(&mut Ui),
) {
    let label = match count {
        Some(n) => format!("{}  {n}", title.to_uppercase()),
        None => title.to_uppercase(),
    };
    egui::CollapsingHeader::new(RichText::new(label).small().strong().color(p.text_faint))
        .id_salt(id)
        .default_open(true)
        .show_unindented(ui, |ui| {
            ui.add_space(2.0);
            add(ui);
            ui.add_space(6.0);
        });
}

/// Texto atenuado para listas vacías.
pub fn empty_hint(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).small().color(p.text_faint));
}
