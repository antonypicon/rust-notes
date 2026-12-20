//! Utilidades de texto: líneas y ediciones por rangos de bytes.

use std::ops::Range;

/// Inicio (en bytes) de cada línea de un texto con saltos `\n`.
#[derive(Debug, Clone)]
pub struct LineIndex(Vec<usize>);

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self(starts)
    }

    /// Línea (desde 0) que contiene el byte `byte`.
    pub fn line_of(&self, byte: usize) -> usize {
        self.0.partition_point(|&s| s <= byte).saturating_sub(1)
    }
}

/// Sustitución de un rango de bytes del texto original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

impl TextEdit {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }
}

/// Aplica ediciones ordenadas y sin solapamiento.
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for edit in edits {
        debug_assert!(edit.range.start >= at, "ediciones desordenadas");
        out.push_str(&text[at..edit.range.start]);
        out.push_str(&edit.text);
        at = edit.range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Convierte ediciones en bytes a rangos de caracteres (lo que usa el editor).
pub fn to_char_ranges(text: &str, edits: &[TextEdit]) -> Vec<(Range<usize>, String)> {
    let mut chars = 0;
    let mut byte = 0;
    let mut char_at = |target: usize| {
        chars += text[byte..target].chars().count();
        byte = target;
        chars
    };
    edits
        .iter()
        .map(|e| {
            let start = char_at(e.range.start);
            let end = char_at(e.range.end);
            (start..end, e.text.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        let idx = LineIndex::new("ab\ncd\n\ne");
        assert_eq!(idx.line_of(0), 0);
        assert_eq!(idx.line_of(2), 0, "el salto pertenece a su línea");
        assert_eq!(idx.line_of(3), 1);
        assert_eq!(idx.line_of(6), 2);
        assert_eq!(idx.line_of(7), 3);
        assert_eq!(idx.line_of(100), 3);
    }

    #[test]
    fn edits() {
        let text = "año [[x]] y";
        let edits = [TextEdit::new(7..8, "yy"), TextEdit::new(11..12, "z")];
        assert_eq!(apply_edits(text, &edits), "año [[yy]] z");
        assert_eq!(
            to_char_ranges(text, &edits),
            vec![(6..7, "yy".to_owned()), (10..11, "z".to_owned())]
        );
    }
}
