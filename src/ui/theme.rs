//! Paleta y estilo visual.
//!
//! La identidad propia de Rust Notes: grafito cálido con acento cobre
//! (en lugar del violeta habitual en este tipo de aplicaciones).
//! [`Palette`] es un conjunto de colores semánticos; [`apply`] lo traduce al
//! `Style` de egui. Hay una paleta oscura y una clara; un tema TOML parte de
//! una de ellas y cambia los colores que quiera ([`Palette::from_toml`]).

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    TextStyle, Theme, ThemePreference, Vec2,
};

/// Tipografía y geometría del tema (sección `[typography]` del TOML).
#[derive(Debug, Clone, PartialEq)]
pub struct Typography {
    /// Texto del editor y de la vista previa.
    pub editor_size: f32,
    /// Texto de la interfaz.
    pub ui_size: f32,
    /// Multiplica los espaciados y márgenes (1.0 = normal).
    pub spacing: f32,
    /// Radio de las esquinas de botones, campos y ventanas.
    pub radius: u8,
    /// Grosor de los bordes.
    pub border: f32,
    /// Fuentes propias ya leídas y validadas: proporcional y monoespaciada.
    pub font: Option<Arc<Vec<u8>>>,
    pub mono_font: Option<Arc<Vec<u8>>>,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            editor_size: 15.0,
            ui_size: 14.0,
            spacing: 1.0,
            radius: 6,
            border: 1.0,
            font: None,
            mono_font: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Palette {
    /// Paleta oscura (decide el modo de egui y el aspecto de sus widgets).
    pub dark: bool,
    pub typography: Typography,
    /// Fondo del área de trabajo central.
    pub workspace_bg: Color32,
    /// Fondo de las barras laterales.
    pub panel_bg: Color32,
    /// Fondo de las barras superior e inferior.
    pub bar_bg: Color32,
    /// Tarjetas y superficies elevadas.
    pub surface: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub selection_bg: Color32,
    pub folder: Color32,
    pub danger: Color32,
    pub success: Color32,
    // ---- Editor y vista previa
    /// Encabezados y negrita (más claros que el texto).
    pub text_strong: Color32,
    pub link: Color32,
    pub code: Color32,
    pub code_bg: Color32,
    pub tag_bg: Color32,
    pub highlight_bg: Color32,
    pub find_match_bg: Color32,
    pub find_current_bg: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            typography: Typography::default(),
            workspace_bg: Color32::from_rgb(0x1c, 0x1d, 0x21),
            panel_bg: Color32::from_rgb(0x17, 0x18, 0x1b),
            bar_bg: Color32::from_rgb(0x13, 0x14, 0x17),
            surface: Color32::from_rgb(0x24, 0x25, 0x2a),
            hover: Color32::from_rgb(0x2a, 0x2b, 0x31),
            border: Color32::from_rgb(0x2b, 0x2c, 0x32),
            text: Color32::from_rgb(0xdd, 0xde, 0xe3),
            text_muted: Color32::from_rgb(0x9b, 0x9d, 0xa8),
            text_faint: Color32::from_rgb(0x66, 0x68, 0x73),
            accent: Color32::from_rgb(0xe0, 0x8a, 0x52),
            accent_text: Color32::from_rgb(0x1a, 0x12, 0x0c),
            selection_bg: Color32::from_rgba_unmultiplied(0xe0, 0x8a, 0x52, 0x30),
            folder: Color32::from_rgb(0xc8, 0xa2, 0x78),
            danger: Color32::from_rgb(0xe0, 0x6c, 0x75),
            success: Color32::from_rgb(0x8f, 0xbf, 0x7f),
            text_strong: Color32::from_rgb(0xf4, 0xf4, 0xf7),
            link: Color32::from_rgb(0xe8, 0x9d, 0x6c),
            code: Color32::from_rgb(0xd9, 0xbd, 0x93),
            code_bg: Color32::from_rgb(0x26, 0x27, 0x2d),
            tag_bg: Color32::from_rgba_unmultiplied(0xe0, 0x8a, 0x52, 0x26),
            highlight_bg: Color32::from_rgba_unmultiplied(0xe6, 0xc3, 0x4f, 0x40),
            find_match_bg: Color32::from_rgba_unmultiplied(0xe6, 0xc3, 0x4f, 0x38),
            find_current_bg: Color32::from_rgba_unmultiplied(0xe6, 0xc3, 0x4f, 0x80),
        }
    }
}

impl Palette {
    /// Papel cálido con el mismo acento cobre, algo más oscuro para contraste.
    pub fn light() -> Self {
        let accent = |a| Color32::from_rgba_unmultiplied(0xb8, 0x61, 0x2a, a);
        let marker = |a| Color32::from_rgba_unmultiplied(0xe6, 0xb4, 0x28, a);
        Self {
            dark: false,
            typography: Typography::default(),
            workspace_bg: Color32::from_rgb(0xfb, 0xfa, 0xf7),
            panel_bg: Color32::from_rgb(0xf3, 0xf1, 0xec),
            bar_bg: Color32::from_rgb(0xea, 0xe7, 0xe0),
            surface: Color32::from_rgb(0xff, 0xff, 0xff),
            hover: Color32::from_rgb(0xe6, 0xe2, 0xda),
            border: Color32::from_rgb(0xdb, 0xd6, 0xcc),
            text: Color32::from_rgb(0x2a, 0x27, 0x24),
            text_muted: Color32::from_rgb(0x66, 0x61, 0x59),
            text_faint: Color32::from_rgb(0x98, 0x92, 0x88),
            accent: accent(0xff),
            accent_text: Color32::WHITE,
            selection_bg: accent(0x33),
            folder: Color32::from_rgb(0xa8, 0x73, 0x3f),
            danger: Color32::from_rgb(0xc2, 0x41, 0x4b),
            success: Color32::from_rgb(0x4f, 0x8a, 0x3c),
            text_strong: Color32::from_rgb(0x11, 0x10, 0x0f),
            link: Color32::from_rgb(0xa8, 0x50, 0x22),
            code: Color32::from_rgb(0x85, 0x55, 0x1c),
            code_bg: Color32::from_rgb(0xee, 0xea, 0xe2),
            tag_bg: accent(0x22),
            highlight_bg: marker(0x60),
            find_match_bg: marker(0x55),
            find_current_bg: marker(0xb0),
        }
    }

    /// Tema de usuario:
    ///
    /// ```toml
    /// base = "claro"          # o "oscuro"
    /// [colors]
    /// accent = "#3b82f6"      # #rrggbb o #rrggbbaa
    /// [typography]
    /// editor_size = 16        # 8–40
    /// ui_size = 13            # 9–24
    /// spacing = 1.2           # 0.5–2
    /// radius = 10             # 0–20
    /// border = 1.5            # 0–4
    /// font = "Inter.ttf"      # TTF/OTF; relativo a la carpeta de temas
    /// mono_font = "Iosevka.ttf"
    /// ```
    ///
    /// `load_font` lee un archivo de fuente (la E/S queda fuera de la UI).
    pub fn from_toml(
        text: &str,
        load_font: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| e.message().to_owned())?;
        let mut p = match table.get("base").and_then(|v| v.as_str()) {
            None | Some("oscuro" | "dark") => Self::dark(),
            Some("claro" | "light") => Self::light(),
            Some(other) => return Err(format!("base desconocida: {other}")),
        };
        if let Some(value) = table.get("typography") {
            let toml::Value::Table(t) = value else {
                return Err("[typography] debe ser una tabla".into());
            };
            p.typography = typography(t, &load_font)?;
        }
        let empty = toml::Table::new();
        let colors = match table.get("colors") {
            None => &empty,
            Some(toml::Value::Table(t)) => t,
            Some(_) => return Err("[colors] debe ser una tabla".into()),
        };
        for (name, value) in colors {
            let color = value
                .as_str()
                .and_then(parse_hex)
                .ok_or_else(|| format!("{name}: color no válido (usa #rrggbb o #rrggbbaa)"))?;
            *p.color_mut(name)
                .ok_or_else(|| format!("color desconocido: {name}"))? = color;
        }
        Ok(p)
    }

    fn color_mut(&mut self, name: &str) -> Option<&mut Color32> {
        Some(match name {
            "workspace_bg" => &mut self.workspace_bg,
            "panel_bg" => &mut self.panel_bg,
            "bar_bg" => &mut self.bar_bg,
            "surface" => &mut self.surface,
            "hover" => &mut self.hover,
            "border" => &mut self.border,
            "text" => &mut self.text,
            "text_muted" => &mut self.text_muted,
            "text_faint" => &mut self.text_faint,
            "accent" => &mut self.accent,
            "accent_text" => &mut self.accent_text,
            "selection_bg" => &mut self.selection_bg,
            "folder" => &mut self.folder,
            "danger" => &mut self.danger,
            "success" => &mut self.success,
            "text_strong" => &mut self.text_strong,
            "link" => &mut self.link,
            "code" => &mut self.code,
            "code_bg" => &mut self.code_bg,
            "tag_bg" => &mut self.tag_bg,
            "highlight_bg" => &mut self.highlight_bg,
            "find_match_bg" => &mut self.find_match_bg,
            "find_current_bg" => &mut self.find_current_bg,
            _ => return None,
        })
    }
}

fn typography(
    t: &toml::Table,
    load_font: &impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<Typography, String> {
    let mut ty = Typography::default();
    for (key, value) in t {
        let number = || {
            value
                .as_float()
                .or_else(|| value.as_integer().map(|i| i as f64))
                .map(|n| n as f32)
                .ok_or_else(|| format!("{key}: debe ser un número"))
        };
        let in_range = |n: f32, lo: f32, hi: f32| {
            if (lo..=hi).contains(&n) {
                Ok(n)
            } else {
                Err(format!("{key}: debe estar entre {lo} y {hi}"))
            }
        };
        match key.as_str() {
            "editor_size" => ty.editor_size = in_range(number()?, 8.0, 40.0)?,
            "ui_size" => ty.ui_size = in_range(number()?, 9.0, 24.0)?,
            "spacing" => ty.spacing = in_range(number()?, 0.5, 2.0)?,
            "radius" => ty.radius = in_range(number()?, 0.0, 20.0)?.round() as u8,
            "border" => ty.border = in_range(number()?, 0.0, 4.0)?,
            "font" | "mono_font" => {
                let file = value
                    .as_str()
                    .ok_or_else(|| format!("{key}: debe ser la ruta de un archivo"))?;
                let bytes = load_font(file).map_err(|e| format!("{key}: {e}"))?;
                // egui entra en pánico con una fuente que no puede leer: se
                // valida aquí para que el error llegue a Configuración.
                skrifa::FontRef::new(&bytes)
                    .map_err(|_| format!("{key}: «{file}» no es una fuente TTF/OTF válida"))?;
                let slot = if key == "font" {
                    &mut ty.font
                } else {
                    &mut ty.mono_font
                };
                *slot = Some(Arc::new(bytes));
            }
            _ => return Err(format!("[typography] clave desconocida: {key}")),
        }
    }
    Ok(ty)
}

/// Fuentes de egui más las del tema, delante para que tengan prioridad
/// (las de egui quedan de reserva para los glifos que falten).
fn fonts(ty: &Typography) -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    for (name, data, family) in [
        ("theme-ui", &ty.font, FontFamily::Proportional),
        ("theme-mono", &ty.mono_font, FontFamily::Monospace),
    ] {
        if let Some(data) = data {
            defs.font_data
                .insert(name.into(), Arc::new(FontData::from_owned(data.to_vec())));
            defs.families
                .entry(family)
                .or_default()
                .insert(0, name.into());
        }
    }
    defs
}

/// `#rrggbb` o `#rrggbbaa`.
fn parse_hex(text: &str) -> Option<Color32> {
    let hex = text.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        6 => Some(Color32::from_rgb(byte(0)?, byte(2)?, byte(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(
            byte(0)?,
            byte(2)?,
            byte(4)?,
            byte(6)?,
        )),
        _ => None,
    }
}

/// Aplica la paleta al estilo de egui (claro u oscuro según la paleta).
pub fn apply(ctx: &egui::Context, p: &Palette) {
    let ty = &p.typography;
    ctx.set_fonts(fonts(ty));
    let theme = if p.dark { Theme::Dark } else { Theme::Light };
    // Los tamaños de la interfaz se escalan desde el tamaño base (14).
    let size = |base: f32| base * ty.ui_size / 14.0;
    // Redondeado: con valores fraccionarios los widgets quedan entre píxeles.
    let gap = |base: f32| (base * ty.spacing).round();
    let margin = |base: f32| Margin::same(gap(base).round() as i8);
    ctx.style_mut_of(theme, |style| {
        style.text_styles = [
            (
                TextStyle::Small,
                FontId::new(size(11.5), FontFamily::Proportional),
            ),
            (
                TextStyle::Body,
                FontId::new(size(14.0), FontFamily::Proportional),
            ),
            (
                TextStyle::Button,
                FontId::new(size(13.5), FontFamily::Proportional),
            ),
            (
                TextStyle::Heading,
                FontId::new(size(22.0), FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(size(13.0), FontFamily::Monospace),
            ),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(gap(8.0), gap(6.0));
        s.button_padding = Vec2::new(gap(8.0), gap(4.0));
        s.interact_size.y = size(24.0).max(gap(24.0)).round();
        s.indent = gap(14.0);
        s.menu_margin = margin(6.0);
        s.window_margin = margin(10.0);

        let v = &mut style.visuals;
        v.dark_mode = p.dark;
        v.override_text_color = None;
        v.panel_fill = p.panel_bg;
        v.window_fill = p.surface;
        v.window_stroke = Stroke::new(ty.border, p.border);
        let outer = CornerRadius::same(ty.radius.saturating_add(2));
        v.window_corner_radius = outer;
        v.menu_corner_radius = outer;
        v.extreme_bg_color = p.bar_bg;
        v.faint_bg_color = p.surface;
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.selection_bg;
        v.selection.stroke = Stroke::new(1.0, p.accent);
        v.error_fg_color = p.danger;
        v.indent_has_left_vline = false;

        let radius = CornerRadius::same(ty.radius);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.panel_bg;
        w.noninteractive.weak_bg_fill = p.panel_bg;
        w.noninteractive.bg_stroke = Stroke::new(ty.border, p.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        w.noninteractive.corner_radius = radius;

        w.inactive.bg_fill = p.surface;
        w.inactive.weak_bg_fill = p.surface;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, p.text_muted);
        w.inactive.corner_radius = radius;

        w.hovered.bg_fill = p.hover;
        w.hovered.weak_bg_fill = p.hover;
        w.hovered.bg_stroke = Stroke::NONE;
        w.hovered.fg_stroke = Stroke::new(1.0, p.text);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = p.selection_bg;
        w.active.weak_bg_fill = p.selection_bg;
        w.active.bg_stroke = Stroke::NONE;
        w.active.fg_stroke = Stroke::new(1.0, p.text);
        w.active.corner_radius = radius;
        w.active.expansion = 0.0;

        w.open.bg_fill = p.hover;
        w.open.weak_bg_fill = p.hover;
        w.open.bg_stroke = Stroke::NONE;
        w.open.fg_stroke = Stroke::new(1.0, p.text);
        w.open.corner_radius = radius;
    });
    ctx.set_theme(if p.dark {
        ThemePreference::Dark
    } else {
        ThemePreference::Light
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sin archivos: «basura.ttf» devuelve bytes que no son una fuente.
    fn no_fonts(name: &str) -> Result<Vec<u8>, String> {
        match name {
            "basura.ttf" => Ok(b"no soy una fuente".to_vec()),
            _ => Err("no existe".into()),
        }
    }

    #[test]
    fn typography_from_toml() {
        let t = "[typography]\neditor_size = 18\nui_size = 12.5\nspacing = 1.5\nradius = 12\nborder = 2";
        let ty = Palette::from_toml(t, no_fonts).unwrap().typography;
        assert_eq!((ty.editor_size, ty.ui_size, ty.spacing), (18.0, 12.5, 1.5));
        assert_eq!((ty.radius, ty.border), (12, 2.0));
        // Una fuente real (la de egui) se acepta y se guarda.
        let inter = FontDefinitions::default()
            .font_data
            .values()
            .next()
            .map(|d| AsRef::<[u8]>::as_ref(&*d.font).to_vec())
            .unwrap();
        let ty = Palette::from_toml("[typography]\nfont = \"x.ttf\"", |_| Ok(inter.clone()))
            .unwrap()
            .typography;
        assert!(ty.font.is_some() && ty.mono_font.is_none());
    }

    #[test]
    fn toml_themes() {
        let p = Palette::from_toml(
            "base = \"claro\"\n[colors]\naccent = \"#3b82f6\"\ntag_bg = \"#3b82f633\"",
            no_fonts,
        )
        .unwrap();
        assert!(!p.dark);
        assert_eq!(p.accent, Color32::from_rgb(0x3b, 0x82, 0xf6));
        assert_eq!(
            p.tag_bg,
            Color32::from_rgba_unmultiplied(0x3b, 0x82, 0xf6, 0x33)
        );
        assert_eq!(p.text, Palette::light().text, "lo demás viene de la base");
        assert!(Palette::from_toml("", no_fonts).unwrap().dark);
        for bad in [
            "base = \"sepia\"",
            "[colors]\naccent = \"azul\"",
            "[colors]\nnope = \"#ffffff\"",
            "colors = 3",
            "no es toml",
            "[typography]\neditor_size = 100",
            "[typography]\nspacing = \"mucho\"",
            "[typography]\nfuente = 3",
            "[typography]\nfont = \"falta.ttf\"",
            "[typography]\nfont = \"basura.ttf\"",
        ] {
            assert!(Palette::from_toml(bad, no_fonts).is_err(), "{bad}");
        }
    }
}
