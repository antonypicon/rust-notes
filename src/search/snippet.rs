//! Fragmentos de resultados: la línea de la nota que mejor coincide con la
//! consulta, recortada y con las coincidencias marcadas.
//!
//! Se calculan con el mismo análisis de texto que el índice
//! ([`super::index::analyzer`]), así que «cancion» resalta «Canción» y un
//! prefijo («egu») resalta la palabra completa («egui»).

use std::collections::HashSet;
use std::ops::Range;

use tantivy::tokenizer::TextAnalyzer;

use super::index::tokens;
use super::query::Query;
use crate::core::frontmatter;

/// Longitud máxima del fragmento, en caracteres.
pub const SNIPPET_CHARS: usize = 160;
/// Las notas enormes solo se examinan hasta aquí.
const SCAN_LIMIT: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// Línea de la nota (desde 0).
    pub line: usize,
    pub text: String,
    /// Rangos en bytes de `text` que coinciden.
    pub highlights: Vec<Range<usize>>,
}

/// Palabra buscada, normalizada; `true` si basta con que sea prefijo.
pub type Term = (String, bool);

pub fn terms(analyzer: &mut TextAnalyzer, query: &Query) -> Vec<Term> {
    let mut out = Vec::new();
    for (text, prefix) in query.highlight_terms() {
        let words = tokens(analyzer, text);
        let last = words.len().saturating_sub(1);
        out.extend(
            words
                .into_iter()
                .enumerate()
                .map(|(i, w)| (w, prefix && i == last)),
        );
    }
    out
}

/// Fragmento para `body`: la línea con más palabras distintas de `terms`
/// (la primera, si empatan) o, sin coincidencias, la primera línea con
/// texto después del front matter.
pub fn make(analyzer: &mut TextAnalyzer, body: &str, terms: &[Term]) -> Option<Snippet> {
    let start = frontmatter::parse(body).map_or(0, |fm| fm.range.end);
    let first_line = body[..start].matches('\n').count();
    let mut scanned = 0;
    let mut best: Option<(usize, usize, &str, Vec<Range<usize>>)> = None;
    let mut fallback = None;
    for (i, line) in body[start..].split('\n').enumerate() {
        let n = first_line + i;
        if fallback.is_none() && !line.trim().is_empty() {
            fallback = Some((n, line));
        }
        if terms.is_empty() {
            break;
        }
        let (distinct, ranges) = matches(analyzer, line, terms);
        if distinct > best.as_ref().map_or(0, |b| b.0) {
            let complete = distinct == terms.len();
            best = Some((distinct, n, line, ranges));
            if complete {
                break;
            }
        }
        scanned += line.len() + 1;
        if scanned > SCAN_LIMIT {
            break;
        }
    }
    match best {
        Some((_, line, text, ranges)) => Some(trim(line, text, ranges)),
        None => fallback.map(|(line, text)| trim(line, text, Vec::new())),
    }
}

/// Palabras distintas encontradas en `line` y sus posiciones.
fn matches(analyzer: &mut TextAnalyzer, line: &str, terms: &[Term]) -> (usize, Vec<Range<usize>>) {
    let mut found = HashSet::new();
    let mut ranges = Vec::new();
    let mut stream = analyzer.token_stream(line);
    while let Some(token) = stream.next() {
        let hit = terms.iter().position(|(term, prefix)| {
            token.text == *term || (*prefix && token.text.starts_with(term.as_str()))
        });
        if let Some(t) = hit {
            found.insert(t);
            ranges.push(token.offset_from..token.offset_to);
        }
    }
    (found.len(), ranges)
}

/// Recorta la línea a [`SNIPPET_CHARS`] alrededor de la primera coincidencia.
fn trim(line: usize, text: &str, ranges: Vec<Range<usize>>) -> Snippet {
    let text = text.trim_end();
    let lead = text.len() - text.trim_start().len();
    let anchor = ranges.first().map_or(lead, |r| r.start).max(lead);
    // Unos 40 caracteres de contexto antes de la coincidencia.
    let mut from = anchor;
    for (i, _) in text[lead..anchor].char_indices().rev().take(40) {
        from = lead + i;
    }
    let to = text[from..]
        .char_indices()
        .nth(SNIPPET_CHARS)
        .map_or(text.len(), |(i, _)| from + i);
    let prefix = if from > lead { "…" } else { "" };
    let suffix = if to < text.len() { "…" } else { "" };
    let shift = prefix.len() as isize - from as isize;
    let highlights = ranges
        .into_iter()
        .filter(|r| r.start >= from && r.end <= to)
        .map(|r| (r.start as isize + shift) as usize..(r.end as isize + shift) as usize)
        .collect();
    Snippet {
        line,
        text: format!("{prefix}{}{suffix}", &text[from..to]),
        highlights,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::index::analyzer;
    use crate::search::query::parse;

    fn snippet(body: &str, query: &str) -> Option<Snippet> {
        let mut a = analyzer();
        let terms = terms(&mut a, &parse(query, 0));
        make(&mut a, body, &terms)
    }

    fn marked(s: &Snippet) -> String {
        let mut out = String::new();
        let mut at = 0;
        for r in &s.highlights {
            out.push_str(&s.text[at..r.start]);
            out.push('[');
            out.push_str(&s.text[r.clone()]);
            out.push(']');
            at = r.end;
        }
        out.push_str(&s.text[at..]);
        out
    }

    #[test]
    fn best_line_folds_accents_and_prefixes() {
        let body = "---\ntitle: Canción\n---\n# Título\nuna cancion\nLa Canción de egui y más\n";
        let s = snippet(body, "cancion egu").unwrap();
        assert_eq!(s.line, 5);
        assert_eq!(marked(&s), "La [Canción] de [egui] y más");
        // Sin coincidencias en el texto (p. ej. solo en el título): primera
        // línea tras el front matter.
        let s = snippet(body, "inexistente").unwrap();
        assert_eq!((s.line, s.text.as_str()), (3, "# Título"));
        assert_eq!(snippet("", "x"), None);
        assert_eq!(snippet("\n\n", "x"), None);
    }

    #[test]
    fn long_lines_are_cut_around_the_match() {
        let body = format!("{}aguja{}", "paja ".repeat(100), " heno".repeat(100));
        let s = snippet(&body, "aguja ").unwrap();
        assert!(s.text.starts_with('…') && s.text.ends_with('…'));
        assert!(s.text.chars().count() <= SNIPPET_CHARS + 2);
        assert_eq!(&s.text[s.highlights[0].clone()], "aguja");
        let short = snippet("  hola aguja", "aguja ").unwrap();
        assert_eq!(marked(&short), "hola [aguja]");
    }
}
