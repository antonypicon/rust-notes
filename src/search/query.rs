//! Lenguaje de consulta de la búsqueda global.
//!
//! ```text
//! palabras sueltas      todas deben aparecer (título, nombre o contenido)
//! "frase exacta"        palabras seguidas
//! -palabra              excluye las notas que la contienen
//! title:x  path:x       solo en el título / en la ruta
//! tag:x  #x             etiqueta (incluye las anidadas: tag:a encuentra a/b)
//! created:F modified:F  fechas: 2024, 2024-03, 2024-03-15, hoy, ayer, 7d, 2w
//!                       con >, >=, <, <= o un intervalo 2024-01..2024-03
//! ```
//!
//! El análisis es puro: produce una [`Query`] que `search::index` traduce a
//! tantivy. La última palabra, si no va seguida de un espacio, se busca
//! también como prefijo para que los resultados aparezcan mientras se escribe.

use std::ops::Bound;

use crate::core::date::{self, DAY, Span};
use crate::core::tags::{clean_tag, tag_key};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    /// Título, nombre de archivo y contenido.
    Any,
    Title,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateField {
    Created,
    Modified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClauseKind {
    Text {
        field: TextField,
        text: String,
        /// Entre comillas: las palabras deben ir seguidas.
        phrase: bool,
        /// La última palabra puede estar incompleta.
        prefix: bool,
    },
    /// Clave de etiqueta (minúsculas, sin `#`).
    Tag(String),
    /// Intervalo en segundos Unix (UTC).
    Date {
        field: DateField,
        start: Bound<i64>,
        end: Bound<i64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    pub negated: bool,
    pub kind: ClauseKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub clauses: Vec<Clause>,
    /// Partes que no se entendieron (se ignoran y se muestran al usuario).
    pub errors: Vec<String>,
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    /// Hay texto que puntuar (si no, los resultados se ordenan por fecha).
    pub fn has_positive_text(&self) -> bool {
        self.clauses
            .iter()
            .any(|c| !c.negated && matches!(c.kind, ClauseKind::Text { .. }))
    }

    /// Textos positivos, para resaltar coincidencias en los fragmentos.
    pub fn highlight_terms(&self) -> impl Iterator<Item = (&str, bool)> {
        self.clauses.iter().filter_map(|c| match &c.kind {
            ClauseKind::Text {
                field: TextField::Any,
                text,
                prefix,
                ..
            } if !c.negated => Some((text.as_str(), *prefix)),
            _ => None,
        })
    }
}

/// Analiza `input`; `now` (segundos Unix) resuelve fechas relativas.
pub fn parse(input: &str, now: i64) -> Query {
    let mut query = Query::default();
    let tokens = tokenize(input);
    let last = tokens.len().checked_sub(1);
    let open_end = !input.ends_with(char::is_whitespace);
    for (i, token) in tokens.into_iter().enumerate() {
        let prefix = open_end && Some(i) == last && !token.quoted;
        match clause(&token, prefix, now) {
            Ok(Some(kind)) => query.clauses.push(Clause {
                negated: token.negated,
                kind,
            }),
            Ok(None) => {}
            Err(message) => query.errors.push(message),
        }
    }
    query
}

#[derive(Debug, PartialEq)]
struct Token {
    negated: bool,
    /// `campo:` si lo hay.
    field: Option<String>,
    value: String,
    quoted: bool,
}

/// Divide por espacios respetando comillas (`title:"dos palabras"`).
fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else {
            return tokens;
        };
        let negated = first == '-' && {
            chars.next();
            true
        };
        let mut raw = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            if c == '"' {
                chars.next();
                quoted = true;
                // Hasta la comilla de cierre (o el final, si falta).
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    raw.push(c);
                }
                continue;
            }
            if c.is_whitespace() {
                break;
            }
            raw.push(c);
            chars.next();
        }
        let (field, value) = match raw.split_once(':') {
            Some((f, v)) if !f.is_empty() && f.chars().all(char::is_alphabetic) => {
                (Some(f.to_lowercase()), v.to_owned())
            }
            _ => (None, raw),
        };
        if negated && field.is_none() && value.is_empty() {
            continue; // un guion suelto
        }
        tokens.push(Token {
            negated,
            field,
            value,
            quoted,
        });
    }
}

fn clause(token: &Token, prefix: bool, now: i64) -> Result<Option<ClauseKind>, String> {
    let text = |field| {
        let text = token.value.trim().to_owned();
        Ok((!text.is_empty()).then_some(ClauseKind::Text {
            field,
            phrase: token.quoted && text.split_whitespace().nth(1).is_some(),
            text,
            prefix,
        }))
    };
    match token.field.as_deref() {
        // `#2024` no es una etiqueta (no tiene letras): se busca como texto.
        None if !token.quoted
            && token.value.starts_with('#')
            && clean_tag(&token.value[1..]).is_some() =>
        {
            tag(&token.value[1..])
        }
        None => text(TextField::Any),
        Some("title" | "titulo" | "título") => text(TextField::Title),
        Some("path" | "ruta" | "file" | "archivo") => text(TextField::Path),
        Some("tag" | "etiqueta") => tag(token.value.trim_start_matches('#')),
        Some(name @ ("created" | "creada" | "modified" | "modificada")) => {
            let field = if name.starts_with('c') {
                DateField::Created
            } else {
                DateField::Modified
            };
            match date_range(&token.value, now) {
                Some((start, end)) => Ok(Some(ClauseKind::Date { field, start, end })),
                None if token.value.is_empty() => Ok(None),
                None => Err(format!("fecha no válida: {name}:{}", token.value)),
            }
        }
        // Campo desconocido (p. ej. «http:…»): se busca tal cual.
        Some(_) => {
            let text = format!("{}:{}", token.field.as_deref().unwrap_or(""), token.value);
            Ok(Some(ClauseKind::Text {
                field: TextField::Any,
                text,
                phrase: false,
                prefix,
            }))
        }
    }
}

fn tag(raw: &str) -> Result<Option<ClauseKind>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    match clean_tag(raw) {
        Some(tag) => Ok(Some(ClauseKind::Tag(tag_key(tag)))),
        None => Err(format!("etiqueta no válida: {raw}")),
    }
}

/// `2024`, `>=2024-03`, `<hoy`, `7d`, `2024-01..2024-03`.
fn date_range(value: &str, now: i64) -> Option<(Bound<i64>, Bound<i64>)> {
    use Bound::{Excluded, Included, Unbounded};
    if let Some((from, to)) = value.split_once("..") {
        let start = if from.is_empty() {
            Unbounded
        } else {
            Included(date_value(from, now)?.0.start)
        };
        let end = if to.is_empty() {
            Unbounded
        } else {
            Excluded(date_value(to, now)?.0.end)
        };
        return Some((start, end));
    }
    let (op, rest) = ["<=", ">=", "<", ">", "="]
        .iter()
        .find_map(|op| value.strip_prefix(op).map(|r| (*op, r)))
        .unwrap_or(("", value));
    let (span, relative) = date_value(rest, now)?;
    Some(match op {
        ">" => (Included(span.end), Unbounded),
        ">=" => (Included(span.start), Unbounded),
        "<" => (Unbounded, Excluded(span.start)),
        "<=" => (Unbounded, Excluded(span.end)),
        // «7d» sin operador: los últimos 7 días.
        "" if relative => (Included(span.start), Unbounded),
        _ => (Included(span.start), Excluded(span.end)),
    })
}

/// Fecha absoluta o relativa; el booleano indica si era relativa (`7d`).
fn date_value(value: &str, now: i64) -> Option<(Span, bool)> {
    let today = now.div_euclid(DAY);
    match value.to_lowercase().as_str() {
        "hoy" | "today" => Some((Span::day(today), false)),
        "ayer" | "yesterday" => Some((Span::day(today - 1), false)),
        v => {
            if let Some(n) = v.strip_suffix('d').and_then(|n| n.parse::<i64>().ok()) {
                return Some((Span::day(today - n), true));
            }
            if let Some(n) = v.strip_suffix('w').and_then(|n| n.parse::<i64>().ok()) {
                return Some((Span::day(today - 7 * n), true));
            }
            date::parse_span(v).map(|s| (s, false))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Bound::{Excluded, Included, Unbounded};

    /// 2024-03-15 12:00 UTC.
    const NOW: i64 = 1_710_504_000;
    const MAR15: i64 = 1_710_460_800;

    fn text(field: TextField, text: &str, phrase: bool, prefix: bool) -> ClauseKind {
        ClauseKind::Text {
            field,
            text: text.into(),
            phrase,
            prefix,
        }
    }

    fn kinds(input: &str) -> Vec<(bool, ClauseKind)> {
        parse(input, NOW)
            .clauses
            .into_iter()
            .map(|c| (c.negated, c.kind))
            .collect()
    }

    #[test]
    fn words_phrases_negation_and_prefix() {
        assert_eq!(
            kinds(r#"rust "dos palabras" -borrador egu"#),
            [
                (false, text(TextField::Any, "rust", false, false)),
                (false, text(TextField::Any, "dos palabras", true, false)),
                (true, text(TextField::Any, "borrador", false, false)),
                (false, text(TextField::Any, "egu", false, true)),
            ]
        );
        // Con espacio final la última palabra ya está completa.
        assert_eq!(
            kinds("egui "),
            [(false, text(TextField::Any, "egui", false, false))]
        );
        assert!(kinds("  -  ").is_empty());
        assert!(parse("", NOW).is_empty());
    }

    #[test]
    fn fields_and_tags() {
        assert_eq!(
            kinds(r#"title:"Plan de" path:Proyectos/ #Rust tag:#ideas/activas -tag:x"#),
            [
                (false, text(TextField::Title, "Plan de", true, false)),
                (false, text(TextField::Path, "Proyectos/", false, false)),
                (false, ClauseKind::Tag("rust".into())),
                (false, ClauseKind::Tag("ideas/activas".into())),
                (true, ClauseKind::Tag("x".into())),
            ]
        );
        // Campos desconocidos y almohadillas sin etiqueta: texto normal.
        assert_eq!(
            kinds("https://x.org #2024"),
            [
                (false, text(TextField::Any, "https://x.org", false, false)),
                (false, text(TextField::Any, "#2024", false, true)),
            ]
        );
    }

    #[test]
    fn dates() {
        let date = |input: &str| match kinds(input).pop() {
            Some((_, ClauseKind::Date { start, end, .. })) => (start, end),
            other => panic!("{input}: {other:?}"),
        };
        assert_eq!(
            date("modified:2024-03-15"),
            (Included(MAR15), Excluded(MAR15 + DAY))
        );
        assert_eq!(
            date("created:>2024-03-15"),
            (Included(MAR15 + DAY), Unbounded)
        );
        assert_eq!(date("created:>=2024-03-15"), (Included(MAR15), Unbounded));
        assert_eq!(date("created:<2024-03-15"), (Unbounded, Excluded(MAR15)));
        assert_eq!(
            date("created:<=2024-03-15"),
            (Unbounded, Excluded(MAR15 + DAY))
        );
        assert_eq!(
            date("modified:hoy"),
            (Included(MAR15), Excluded(MAR15 + DAY))
        );
        assert_eq!(date("modified:7d"), (Included(MAR15 - 7 * DAY), Unbounded));
        assert_eq!(date("modified:<1w"), (Unbounded, Excluded(MAR15 - 7 * DAY)));
        assert_eq!(
            date("created:2024-01..2024-02"),
            (Included(1_704_067_200), Excluded(MAR15 - 14 * DAY))
        );
        assert_eq!(date("created:..2024"), (Unbounded, Excluded(1_735_689_600)));

        let q = parse("rust modified:mañana created:", NOW);
        assert_eq!(q.clauses.len(), 1);
        assert_eq!(q.errors, ["fecha no válida: modified:mañana"]);
    }

    #[test]
    fn highlight_terms_are_positive_text() {
        let q = parse("uno title:dos -tres #t cua", NOW);
        let terms: Vec<_> = q.highlight_terms().collect();
        assert_eq!(terms, [("uno", false), ("cua", true)]);
        assert!(q.has_positive_text());
        assert!(!parse("#t -x", NOW).has_positive_text());
    }
}
