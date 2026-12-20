//! Traducción de los estilos del resaltador ([`Style`]) a formato de texto
//! de egui, y métricas tipográficas del editor.

use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, text::LayoutJob, text::TextFormat};

use super::super::theme::Palette;
use crate::editor::{Run, Style};

/// Tamaño base del texto del editor.
pub const BODY_SIZE: f32 = 15.0;
/// Interlineado relativo al tamaño de letra.
const LINE_SPACING: f32 = 1.6;
/// Escala de los encabezados por nivel (índice 0 = sin encabezado).
const HEADING_SCALE: [f32; 7] = [1.0, 1.7, 1.45, 1.27, 1.13, 1.05, 1.0];

#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    pub body: f32,
    pub mono: f32,
    /// Alto de una fila de texto normal.
    pub row_height: f32,
    /// Ancho medio de carácter, para estimar el ajuste de líneas no visibles.
    pub avg_char_width: f32,
    pub mono_char_width: f32,
}

impl Metrics {
    pub fn measure(ctx: &egui::Context) -> Self {
        let body = BODY_SIZE;
        let mono = BODY_SIZE * 0.88;
        let (avg_char_width, mono_char_width) = ctx.fonts_mut(|f| {
            let font = FontId::proportional(body);
            let sample = "etaoin shrdlu cmfwyp ETAOIN";
            let total: f32 = sample.chars().map(|c| f.glyph_width(&font, c)).sum();
            (
                total / sample.chars().count() as f32,
                f.glyph_width(&FontId::monospace(mono), '0'),
            )
        });
        Self {
            body,
            mono,
            row_height: (body * LINE_SPACING).round(),
            avg_char_width,
            mono_char_width,
        }
    }

    /// Altura estimada de una línea de `chars` caracteres.
    pub fn estimate(&self, chars: usize, wrap_width: f32) -> f32 {
        let per_row = (wrap_width / self.avg_char_width).max(1.0);
        let rows = (chars as f32 / per_row).ceil().max(1.0);
        rows * self.row_height
    }
}

/// Formato egui de un estilo del resaltador.
pub fn text_format(style: Style, p: &Palette, m: &Metrics) -> TextFormat {
    let level = style.heading_level();
    let monospace = style.intersects(
        Style::CODE | Style::CODE_BLOCK | Style::FENCE | Style::MATH | Style::FRONT_MATTER,
    );
    let size = if monospace {
        m.mono
    } else {
        m.body * HEADING_SCALE[usize::from(level)]
    };
    let family = if monospace {
        FontFamily::Monospace
    } else {
        FontFamily::Proportional
    };
    let mut color = p.text;
    let mut background = Color32::TRANSPARENT;
    let mut italics = false;
    let mut strikethrough = Stroke::NONE;
    let mut underline = Stroke::NONE;

    if level > 0 || style.contains(Style::STRONG) {
        color = p.text_strong;
    }
    if style.contains(Style::EMPHASIS) {
        italics = true;
    }
    if style.contains(Style::QUOTE) {
        color = p.text_muted;
    }
    if style.intersects(Style::LINK | Style::WIKILINK) {
        color = p.link;
    }
    if style.contains(Style::URL) {
        color = p.text_muted;
    }
    if style.intersects(Style::CODE | Style::CODE_BLOCK | Style::FENCE) {
        color = p.code;
        background = p.code_bg;
    }
    if style.contains(Style::MATH) {
        color = p.code;
    }
    if style.contains(Style::TAG) {
        color = p.link;
        background = p.tag_bg;
    }
    if style.contains(Style::HIGHLIGHT) {
        background = p.highlight_bg;
    }
    if style.contains(Style::STRIKE) {
        strikethrough = Stroke::new(1.0, p.text_muted);
    }
    if style.contains(Style::TASK_DONE) {
        color = p.text_faint;
        strikethrough = Stroke::new(1.0, p.text_faint);
    }
    if style.intersects(Style::LIST_MARKER | Style::TASK) {
        color = p.accent;
    }
    if style.contains(Style::FRONT_MATTER) {
        color = p.text_muted;
    }
    if style.contains(Style::FRONT_MATTER_KEY) {
        color = p.link;
    }
    if style.contains(Style::COMMENT) {
        color = p.text_faint;
        italics = true;
    }
    if style.intersects(Style::MARKUP | Style::RULE) {
        color = p.text_faint;
    }
    if style.contains(Style::LINK) && !style.contains(Style::MARKUP) {
        underline = Stroke::new(1.0, p.link.gamma_multiply(0.4));
    }
    TextFormat {
        font_id: FontId::new(size, family),
        // Todas las filas del editor tienen el alto de una fila normal salvo
        // los encabezados, que necesitan más.
        line_height: Some(if level > 0 {
            (size * 1.35).max(m.row_height)
        } else {
            m.row_height
        }),
        color,
        background,
        italics,
        strikethrough,
        underline,
        valign: egui::Align::BOTTOM,
        ..Default::default()
    }
}

/// Trabajo de maquetación de una línea con su resaltado. `preedit` inserta
/// (solo para mostrar) el texto en composición de un método de entrada.
pub fn line_job(
    text: &str,
    runs: &[Run],
    p: &Palette,
    m: &Metrics,
    wrap_width: f32,
    preedit: Option<(usize, &str)>,
) -> LayoutJob {
    let mut job = LayoutJob {
        wrap: egui::text::TextWrapping::wrap_at_width(wrap_width),
        keep_trailing_whitespace: true,
        ..Default::default()
    };
    let base = text_format(Style::PLAIN, p, m);
    if text.is_empty() && preedit.is_none() {
        // Una línea vacía conserva la altura de una fila.
        job.append("", 0.0, base);
        return job;
    }
    let push = |job: &mut LayoutJob, s: &str, style: Style| {
        if !s.is_empty() {
            job.append(s, 0.0, text_format(style, p, m));
        }
    };
    for run in runs {
        let s = &text[run.range.clone()];
        match preedit {
            Some((at, pre)) if run.range.start <= at && at < run.range.end => {
                let split = at - run.range.start;
                push(&mut job, &s[..split], run.style);
                append_preedit(&mut job, pre, p, m);
                push(&mut job, &s[split..], run.style);
            }
            _ => push(&mut job, s, run.style),
        }
    }
    if let Some((at, pre)) = preedit
        && at >= text.len()
    {
        append_preedit(&mut job, pre, p, m);
    }
    job
}

fn append_preedit(job: &mut LayoutJob, text: &str, p: &Palette, m: &Metrics) {
    let mut format = text_format(Style::PLAIN, p, m);
    format.underline = Stroke::new(1.0, p.accent);
    job.append(text, 0.0, format);
}
