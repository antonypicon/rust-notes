//! Almacenamiento del texto: un [`Rope`] con posiciones en caracteres.
//!
//! Todas las posiciones públicas del editor son índices de *carácter*
//! (escalares Unicode), como los de `ropey` y los cursores de egui. Solo `\n`
//! separa líneas (ropey se compila sin `unicode_lines`), igual que el
//! maquetador de egui; los `\r` se normalizan al insertar.

use std::borrow::Cow;
use std::ops::Range;

use ropey::{Rope, RopeSlice};

/// Sustitución de líneas que produce una edición, para que las cachés por
/// línea (alturas, estados de resaltado) se actualicen sin recalcularlo todo:
/// las líneas `[line, line + removed)` pasan a ser `inserted` líneas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineSplice {
    pub line: usize,
    pub removed: usize,
    pub inserted: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Buffer {
    rope: Rope,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(&normalize_newlines(text)),
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Número de líneas. Un texto que termina en `\n` tiene una última línea
    /// vacía (donde puede estar el cursor).
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn char_to_line(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.len_chars()))
    }

    pub fn line_to_char(&self, line: usize) -> usize {
        self.rope.line_to_char(line.min(self.len_lines()))
    }

    /// Línea sin el `\n` final.
    pub fn line(&self, line: usize) -> RopeSlice<'_> {
        let slice = self.rope.line(line);
        let len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            slice.slice(..len - 1)
        } else {
            slice
        }
    }

    /// Texto de una línea sin `\n`, prestado si está en un único fragmento.
    pub fn line_text(&self, line: usize) -> Cow<'_, str> {
        slice_text(self.line(line))
    }

    /// Rango de caracteres de una línea, sin el `\n`.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.line_to_char(line);
        start..start + self.line(line).len_chars()
    }

    pub fn char(&self, pos: usize) -> Option<char> {
        (pos < self.len_chars()).then(|| self.rope.char(pos))
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let range = self.clamp(range);
        self.rope.slice(range).to_string()
    }

    pub fn clamp(&self, range: Range<usize>) -> Range<usize> {
        let len = self.len_chars();
        let end = range.end.min(len);
        range.start.min(end)..end
    }

    /// Sustituye `range` por `text` (ya normalizado). Devuelve el texto
    /// eliminado y la sustitución de líneas resultante.
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> (String, LineSplice) {
        let range = self.clamp(range);
        let first = self.rope.char_to_line(range.start);
        let last = self.rope.char_to_line(range.end);
        let removed = self.rope.slice(range.clone()).to_string();
        if !range.is_empty() {
            self.rope.remove(range.clone());
        }
        if !text.is_empty() {
            self.rope.insert(range.start, text);
        }
        let inserted_end = range.start + text.chars().count();
        let new_last = self.rope.char_to_line(inserted_end);
        let splice = LineSplice {
            line: first,
            removed: last - first + 1,
            inserted: new_last - first + 1,
        };
        (removed, splice)
    }
}

/// Texto de un fragmento del rope, prestado si es contiguo en memoria.
pub fn slice_text(slice: RopeSlice<'_>) -> Cow<'_, str> {
    match slice.as_str() {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Owned(slice.to_string()),
    }
}

/// `\r\n` y `\r` sueltos pasan a `\n`. El formato original del archivo lo
/// conserva `TextFormat` al guardar.
pub fn normalize_newlines(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_exclude_newline() {
        let b = Buffer::new("uno\ndos\n");
        assert_eq!(b.len_lines(), 3);
        assert_eq!(b.line_text(0), "uno");
        assert_eq!(b.line_text(2), "");
        assert_eq!(b.line_range(1), 4..7);
    }

    #[test]
    fn replace_reports_line_splice() {
        let mut b = Buffer::new("a\nb\nc");
        let (removed, splice) = b.replace(2..3, "x\ny\nz");
        assert_eq!(removed, "b");
        assert_eq!(b.rope().to_string(), "a\nx\ny\nz\nc");
        assert_eq!(
            splice,
            LineSplice {
                line: 1,
                removed: 1,
                inserted: 3
            }
        );
        let (removed, splice) = b.replace(1..5, "");
        assert_eq!(removed, "\nx\ny");
        assert_eq!(splice.removed, 3);
        assert_eq!(splice.inserted, 1);
        assert_eq!(b.rope().to_string(), "a\nz\nc");
    }

    #[test]
    fn carriage_returns_are_normalized() {
        assert_eq!(Buffer::new("a\r\nb\rc").rope().to_string(), "a\nb\nc");
        assert_eq!(Buffer::new("a\r\nb").len_lines(), 2);
    }
}
