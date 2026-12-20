//! Propiedades YAML al principio de una nota (*frontmatter*).
//!
//! ```markdown
//! ---
//! title: Ideas
//! tags: [rust, egui]
//! status: borrador
//! aliases:
//!   - ideas sueltas
//! ---
//! ```
//!
//! Se interpreta el subconjunto de YAML que usan las propiedades de una
//! nota: un mapa plano cuyos valores son escalares (texto, número, fecha,
//! booleano: se conservan como texto) o listas (en línea `[a, b]` o en
//! bloque `- a`). Cualquier otra estructura (mapas anidados, bloques `|`)
//! se muestra como [`PropValue::Complex`] y no se edita.
//!
//! Decisión: no se usa una biblioteca YAML porque al editar hay que
//! **conservar el texto del usuario** (orden, comentarios, estilo) y solo
//! reescribir la propiedad modificada; un serializador completo
//! reformatearía todo el bloque. Ver ARCHITECTURE §9.

use std::ops::Range;

use super::tags::clean_tag;
use super::text::TextEdit;

/// Valor de una propiedad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropValue {
    Text(String),
    List(Vec<String>),
    /// Estructura que no se interpreta (texto original, solo lectura).
    Complex(String),
}

impl PropValue {
    /// Valores individuales (vacío para `Complex` y texto vacío).
    pub fn items(&self) -> Vec<&str> {
        match self {
            Self::Text(t) if t.is_empty() => Vec::new(),
            Self::Text(t) => vec![t.as_str()],
            Self::List(items) => items.iter().map(String::as_str).collect(),
            Self::Complex(_) => Vec::new(),
        }
    }

    /// Representación en una línea (las listas separadas por comas).
    pub fn display(&self) -> String {
        match self {
            Self::Text(t) | Self::Complex(t) => t.clone(),
            Self::List(items) => items.join(", "),
        }
    }

    /// Valor escrito por el usuario en un campo de texto: si es lista, los
    /// elementos van separados por comas.
    pub fn from_input(input: &str, as_list: bool) -> Self {
        if as_list {
            Self::List(
                input
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        } else {
            Self::Text(input.trim().to_owned())
        }
    }

    pub fn is_list(&self) -> bool {
        matches!(self, Self::List(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub key: String,
    pub value: PropValue,
    /// Bytes de la propiedad en el texto (líneas completas, con su `\n`).
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatter {
    /// Bloque completo, delimitadores incluidos.
    pub range: Range<usize>,
    /// Contenido entre los delimitadores.
    pub body: Range<usize>,
    pub properties: Vec<Property>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PropertyError {
    #[error("nombre de propiedad no válido: «{0}»")]
    InvalidKey(String),
    #[error("ya existe una propiedad «{0}»")]
    Duplicate(String),
    #[error("la propiedad «{0}» tiene una estructura que no se puede editar aquí")]
    NotEditable(String),
}

impl FrontMatter {
    pub fn get(&self, key: &str) -> Option<&Property> {
        self.properties.iter().find(|p| p.key == key)
    }

    /// Etiquetas declaradas en `tags` (o `tag`): lista o texto separado por
    /// comas o espacios; el `#` inicial es opcional.
    pub fn tags(&self) -> Vec<&str> {
        self.properties
            .iter()
            .filter(|p| matches!(p.key.to_lowercase().as_str(), "tags" | "tag"))
            .flat_map(|p| p.value.items())
            .flat_map(|item| item.split([',', ' ']))
            .filter_map(clean_tag)
            .collect()
    }

    /// Título declarado (`title`), si no está vacío.
    pub fn title(&self) -> Option<&str> {
        match &self.get("title")?.value {
            PropValue::Text(t) if !t.is_empty() => Some(t),
            _ => None,
        }
    }
}

/// Analiza el frontmatter de `text`, si lo hay.
pub fn parse(text: &str) -> Option<FrontMatter> {
    let mut lines = lines_with_offsets(text);
    let (_, first) = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let body_start = first.len();
    let (close_at, close) = lines.find(|(_, l)| matches!(l.trim_end(), "---" | "..."))?;
    let body = body_start..close_at;
    Some(FrontMatter {
        range: 0..close_at + close.len(),
        properties: parse_body(text, body.clone()),
        body,
    })
}

/// Líneas con su desplazamiento; cada línea conserva su `\n`.
fn lines_with_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |at, line| {
        let start = *at;
        *at += line.len();
        Some((start, line))
    })
}

/// Propiedad en construcción: línea de la clave y líneas de continuación.
struct Raw<'a> {
    key: &'a str,
    inline: &'a str,
    start: usize,
    end: usize,
    continuation: Vec<&'a str>,
}

fn parse_body(text: &str, body: Range<usize>) -> Vec<Property> {
    let mut raws: Vec<Raw<'_>> = Vec::new();
    for (offset, line) in lines_with_offsets(&text[body.clone()]) {
        let start = body.start + offset;
        let content = line.trim_end();
        let trimmed = content.trim_start();
        if trimmed.is_empty() || (trimmed.starts_with('#') && content == trimmed) {
            continue;
        }
        let indented =
            content.len() != trimmed.len() || trimmed == "-" || trimmed.starts_with("- ");
        let head = (!indented).then(|| split_key(content)).flatten();
        match (head, raws.last_mut()) {
            (Some((key, inline)), _) => raws.push(Raw {
                key,
                inline,
                start,
                end: start + line.len(),
                continuation: Vec::new(),
            }),
            (None, Some(raw)) => {
                raw.continuation.push(content);
                raw.end = start + line.len();
            }
            (None, None) => {}
        }
    }
    raws.into_iter()
        .map(|raw| Property {
            key: raw.key.to_owned(),
            value: value_of(raw.inline, &raw.continuation),
            span: raw.start..raw.end,
        })
        .collect()
}

/// `clave: resto`. La clave no puede estar vacía.
fn split_key(line: &str) -> Option<(&str, &str)> {
    let colon = line
        .char_indices()
        .find(|&(i, c)| {
            c == ':'
                && line[i + 1..]
                    .chars()
                    .next()
                    .is_none_or(|n| n == ' ' || n == '\t')
        })?
        .0;
    let key = line[..colon].trim();
    (!key.is_empty()).then(|| (key, line[colon + 1..].trim()))
}

fn value_of(inline: &str, continuation: &[&str]) -> PropValue {
    let raw = || {
        std::iter::once(inline)
            .chain(continuation.iter().map(|l| l.trim()))
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    if !inline.is_empty() {
        if !continuation.is_empty() || inline.starts_with(['|', '>', '{', '&', '*', '!']) {
            return PropValue::Complex(raw());
        }
        if let Some(flow) = inline.strip_prefix('[') {
            return match flow.trim_end().strip_suffix(']') {
                Some(items) => PropValue::List(
                    split_flow(items)
                        .into_iter()
                        .map(scalar)
                        .filter(|s| !s.is_empty())
                        .collect(),
                ),
                None => PropValue::Complex(raw()),
            };
        }
        return PropValue::Text(scalar(inline));
    }
    if continuation.is_empty() {
        return PropValue::Text(String::new());
    }
    let items: Option<Vec<String>> = continuation
        .iter()
        .map(|l| {
            let l = l.trim();
            if l == "-" {
                Some(String::new())
            } else {
                l.strip_prefix("- ").map(scalar)
            }
        })
        .collect();
    match items {
        Some(items) => PropValue::List(items.into_iter().filter(|s| !s.is_empty()).collect()),
        None => PropValue::Complex(raw()),
    }
}

/// Separa los elementos de una lista en línea respetando las comillas.
fn split_flow(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quote: Option<char> = None;
    let mut start = 0;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if c == '\\' => escaped = true,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == ',' => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            None => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// Escalar YAML: entre comillas (con escapes) o plano (sin comentario final).
fn scalar(s: &str) -> String {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return out,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => {}
                },
                c => out.push(c),
            }
        }
        return out;
    }
    if let Some(rest) = s.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    return out;
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    let plain = match s.find(" #") {
        Some(i) => &s[..i],
        None => s,
    };
    plain.trim().to_owned()
}

// ---------------------------------------------------------------- escritura

/// Escalar seguro para escribir: plano si no cambia de significado, si no
/// entre comillas dobles.
fn render_scalar(s: &str) -> String {
    let needs_quotes = s.is_empty()
        || s != s.trim()
        || s.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%',
            '@', '`',
        ])
        || s.contains(": ")
        || s.contains(" #")
        || s.ends_with(':')
        || s.contains(['\n', '\t', '\\']);
    if !needs_quotes {
        return s.to_owned();
    }
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn render_property(key: &str, value: &PropValue) -> Result<String, PropertyError> {
    Ok(match value {
        PropValue::Text(t) if t.is_empty() => format!("{key}:\n"),
        PropValue::Text(t) => format!("{key}: {}\n", render_scalar(t)),
        PropValue::List(items) if items.is_empty() => format!("{key}: []\n"),
        PropValue::List(items) => {
            let mut out = format!("{key}:\n");
            for item in items {
                out.push_str("  - ");
                out.push_str(&render_scalar(item));
                out.push('\n');
            }
            out
        }
        PropValue::Complex(_) => return Err(PropertyError::NotEditable(key.to_owned())),
    })
}

fn validate_key(key: &str) -> Result<(), PropertyError> {
    let valid = !key.is_empty()
        && key == key.trim()
        && !key.contains([':', '\n', '\r', '#', '"', '\''])
        && !key.starts_with(['-', '[', '{', '&', '*', '!', '|', '>', '?', '%', '@', '`']);
    if valid {
        Ok(())
    } else {
        Err(PropertyError::InvalidKey(key.to_owned()))
    }
}

/// Edición que crea o modifica una propiedad. `old_key` es la propiedad que
/// se edita (puede cambiar de nombre); `None` añade una nueva. Si la nota no
/// tiene frontmatter, se crea al principio.
pub fn set_property(
    text: &str,
    old_key: Option<&str>,
    key: &str,
    value: &PropValue,
) -> Result<TextEdit, PropertyError> {
    let key = key.trim();
    validate_key(key)?;
    let rendered = render_property(key, value)?;
    let Some(fm) = parse(text) else {
        return Ok(TextEdit::new(0..0, format!("---\n{rendered}---\n")));
    };
    if old_key != Some(key) && fm.get(key).is_some() {
        return Err(PropertyError::Duplicate(key.to_owned()));
    }
    if let Some(old) = old_key.and_then(|k| fm.get(k)) {
        if let PropValue::Complex(_) = old.value {
            return Err(PropertyError::NotEditable(old.key.clone()));
        }
        return Ok(TextEdit::new(old.span.clone(), rendered));
    }
    // El delimitador de cierre ocupa su propia línea, así que el cuerpo
    // termina siempre en `\n`: se añade justo antes del cierre.
    Ok(TextEdit::new(fm.body.end..fm.body.end, rendered))
}

/// Edición que elimina una propiedad (o `None` si no existe).
pub fn remove_property(text: &str, key: &str) -> Option<TextEdit> {
    let fm = parse(text)?;
    let prop = fm.get(key)?;
    Some(TextEdit::new(prop.span.clone(), ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::text::apply_edits;

    const NOTE: &str = "---\ntitle: \"Ideas: sueltas\"\ntags: [rust, \"egui, ui\", '#gui']\nstatus: borrador # comentario\n# comentario de línea\naliases:\n  - uno\n  - 'dos'\n\nanidado:\n  a: 1\nvacío:\ncuerpo: |\n  línea\n---\n# Texto\n";

    fn fm() -> FrontMatter {
        parse(NOTE).unwrap()
    }

    #[test]
    fn parses_obsidian_properties() {
        let fm = fm();
        let keys: Vec<_> = fm.properties.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "title", "tags", "status", "aliases", "anidado", "vacío", "cuerpo"
            ]
        );
        assert_eq!(fm.title(), Some("Ideas: sueltas"));
        assert_eq!(
            fm.get("tags").unwrap().value,
            PropValue::List(vec!["rust".into(), "egui, ui".into(), "#gui".into()])
        );
        assert_eq!(
            fm.get("status").unwrap().value,
            PropValue::Text("borrador".into())
        );
        assert_eq!(
            fm.get("aliases").unwrap().value,
            PropValue::List(vec!["uno".into(), "dos".into()])
        );
        assert!(matches!(
            fm.get("anidado").unwrap().value,
            PropValue::Complex(_)
        ));
        assert_eq!(
            fm.get("vacío").unwrap().value,
            PropValue::Text(String::new())
        );
        assert!(matches!(
            fm.get("cuerpo").unwrap().value,
            PropValue::Complex(_)
        ));
        assert_eq!(fm.tags(), ["rust", "egui", "ui", "gui"]);
        assert_eq!(&NOTE[fm.range.end..], "# Texto\n");
        let aliases = &NOTE[fm.get("aliases").unwrap().span.clone()];
        assert_eq!(
            aliases, "aliases:\n  - uno\n  - 'dos'\n",
            "sin la línea en blanco"
        );
    }

    #[test]
    fn no_frontmatter() {
        assert!(parse("# Hola\n---\n").is_none());
        assert!(parse("---\nsin cierre\n").is_none());
        assert!(parse("").is_none());
        let fm = parse("---\n---\nx").unwrap();
        assert!(fm.properties.is_empty());
        assert_eq!(fm.range, 0..8);
    }

    #[test]
    fn tags_as_text() {
        let fm = parse("---\ntags: rust, egui #ideas\n---\n").unwrap();
        assert_eq!(
            fm.tags(),
            ["rust", "egui"],
            "` #` empieza un comentario YAML"
        );
    }

    #[test]
    fn edits_preserve_the_rest() {
        let edit = set_property(
            NOTE,
            Some("status"),
            "status",
            &PropValue::Text("hecho".into()),
        )
        .unwrap();
        let text = apply_edits(NOTE, &[edit]);
        assert!(text.contains("status: hecho\n# comentario de línea\n"));
        assert_eq!(
            text.len(),
            NOTE.len() - "borrador # comentario".len() + "hecho".len()
        );

        let edit = set_property(
            &text,
            None,
            "proyecto",
            &PropValue::List(vec!["a: b".into(), "c".into()]),
        )
        .unwrap();
        let text = apply_edits(&text, &[edit]);
        let fm = parse(&text).unwrap();
        assert_eq!(
            fm.get("proyecto").unwrap().value,
            PropValue::List(vec!["a: b".into(), "c".into()]),
            "ida y vuelta con comillas"
        );
        assert!(text.ends_with("  - c\n---\n# Texto\n"));

        let edit = set_property(
            &text,
            Some("title"),
            "titulo",
            &PropValue::Text("Nuevo \"x\"".into()),
        )
        .unwrap();
        let text = apply_edits(&text, &[edit]);
        let fm = parse(&text).unwrap();
        assert!(fm.get("title").is_none());
        assert_eq!(
            fm.get("titulo").unwrap().value,
            PropValue::Text("Nuevo \"x\"".into())
        );
        assert_eq!(fm.properties[0].key, "titulo", "conserva la posición");

        let text = apply_edits(&text, &[remove_property(&text, "aliases").unwrap()]);
        assert!(parse(&text).unwrap().get("aliases").is_none());
        assert!(text.contains("\n\nanidado:"), "la línea en blanco se queda");
    }

    #[test]
    fn edit_errors_and_creation() {
        let dup = set_property(NOTE, None, "status", &PropValue::Text("x".into()));
        assert_eq!(dup, Err(PropertyError::Duplicate("status".into())));
        let complex = set_property(
            NOTE,
            Some("anidado"),
            "anidado",
            &PropValue::Text("x".into()),
        );
        assert!(matches!(complex, Err(PropertyError::NotEditable(_))));
        assert!(matches!(
            set_property(NOTE, None, "a: b", &PropValue::Text("x".into())),
            Err(PropertyError::InvalidKey(_))
        ));
        let edit =
            set_property("# Hola\n", None, "status", &PropValue::Text("nuevo".into())).unwrap();
        let text = apply_edits("# Hola\n", &[edit]);
        assert_eq!(text, "---\nstatus: nuevo\n---\n# Hola\n");
        assert_eq!(
            parse(&text).unwrap().get("status").unwrap().value,
            PropValue::Text("nuevo".into())
        );
    }

    #[test]
    fn user_input() {
        assert_eq!(
            PropValue::from_input(" a , b,, c ", true),
            PropValue::List(vec!["a".into(), "b".into(), "c".into()])
        );
        assert_eq!(
            PropValue::from_input(" a , b ", false),
            PropValue::Text("a , b".into())
        );
    }
}
